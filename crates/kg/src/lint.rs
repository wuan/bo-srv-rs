//! `kg lint`: consistency checks between OpenSpec specs and `#[verifies]`
//! links, and of the authored `kg/concepts/` files.
//!
//! | code | severity | meaning |
//! | --- | --- | --- |
//! | `unknown-link` | error | a link names no existing requirement or scenario |
//! | `invalid-link` | error | a `#[verifies]` attribute could not be read |
//! | `unparsed-file` | warning | a source file could not be parsed, its links are unchecked |
//! | `duplicate-link` | warning | one function links the same ID twice |
//! | `removed-link` | warning | a link targets an entry an active change removes |
//! | `unlinked-scenario` | warning | a scenario has no linking test |
//! | `invalid-concept` | error | a concept file's front matter is malformed, or its `id`/`type` is wrong |
//! | `broken-ref` | error | a reference in a concept file does not resolve |
//! | `unknown-field` | warning | a concept file uses a field outside the format |
//! | `unexpected-ref-kind` | warning | a reference kind does not fit its field (e.g. `doc:` under `specified_by`) |
//! | `duplicate-ref` | warning | a field lists the same reference twice |
//! | `stale-concept` | note | with `--base`: lines a concept links changed, the concept did not (see [`crate::stale`]) |
//!
//! Notes never fail the lint, not even with `--deny-warnings`.
//!
//! `unknown-link` overlaps with the compile-time check of `#[verifies]`, but
//! also covers code the current build does not compile (feature-gated test
//! suites such as `db-integration`, other targets).

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use spec_model::{Kind, SpecIndex};

use crate::concepts::{Concept, ParseError, Value};
use crate::links::{Link, Scan};
use crate::resolve::{self, Resolution, Resolver};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    /// A hint for a reader; never fails the lint.
    Note,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub code: &'static str,
    pub file: PathBuf,
    /// 1-based; 0 when unknown.
    pub line: usize,
    pub message: String,
}

impl Finding {
    /// A GitHub Actions workflow command (`::error`, `::warning` or
    /// `::notice`) that shows the finding as an annotation on the file, with
    /// `path` relative to `root`.
    pub fn github_annotation(&self, root: &Path) -> String {
        let command = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "notice",
        };
        let file = self.file.strip_prefix(root).unwrap_or(&self.file);
        let file = file.display().to_string();
        let file = file.strip_prefix("./").unwrap_or(&file);
        let line = if self.line > 0 {
            format!(",line={}", self.line)
        } else {
            String::new()
        };
        let escape = |text: &str| {
            text.replace('%', "%25")
                .replace('\r', "%0D")
                .replace('\n', "%0A")
        };
        format!(
            "::{command} file={file}{line},title=kg {}::{}",
            self.code,
            escape(&self.message)
        )
    }

    /// `path:line: severity[code]: message`, with `path` relative to `root`.
    pub fn render(&self, root: &Path) -> String {
        let file = self.file.strip_prefix(root).unwrap_or(&self.file).display();
        let location = if self.line > 0 {
            format!("{file}:{}", self.line)
        } else {
            file.to_string()
        };
        format!(
            "{location}: {}[{}]: {}",
            self.severity, self.code, self.message
        )
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub findings: Vec<Finding>,
    /// Scenarios that should be linked (excluding removed ones).
    pub scenarios: usize,
    pub linked_scenarios: usize,
    pub linking_functions: usize,
    pub links: usize,
    pub files: usize,
    /// Concept files in `kg/concepts/`, including unparsable ones.
    pub concepts: usize,
    /// References in concept files.
    pub references: usize,
}

impl Report {
    pub fn count(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == severity)
            .count()
    }

    pub fn summary(&self) -> String {
        let notes = match self.count(Severity::Note) {
            0 => String::new(),
            1 => ", 1 note".to_string(),
            n => format!(", {n} notes"),
        };
        format!(
            "kg lint: {}/{} scenarios linked; {} links in {} functions across {} files; \
             {} references in {} concepts; {} errors, {} warnings{notes}",
            self.linked_scenarios,
            self.scenarios,
            self.links,
            self.linking_functions,
            self.files,
            self.references,
            self.concepts,
            self.count(Severity::Error),
            self.count(Severity::Warning),
        )
    }

    /// Errors first, then by file and line.
    pub fn sort(&mut self) {
        self.findings
            .sort_by(|a, b| (a.severity, &a.file, a.line).cmp(&(b.severity, &b.file, b.line)));
    }
}

pub fn lint(index: &SpecIndex, scan: &Scan) -> Report {
    let mut report = Report {
        linking_functions: scan.links.len(),
        links: scan.links.iter().map(|l| l.ids.len()).sum(),
        files: scan.files,
        ..Report::default()
    };
    for problem in &scan.problems {
        let (severity, code) = if problem.message.starts_with("cannot parse file") {
            (Severity::Warning, "unparsed-file")
        } else {
            (Severity::Error, "invalid-link")
        };
        report.findings.push(Finding {
            severity,
            code,
            file: problem.file.clone(),
            line: problem.line,
            message: problem.message.clone(),
        });
    }

    let mut linked: BTreeSet<&str> = BTreeSet::new();
    for link in &scan.links {
        check_link(index, link, &mut linked, &mut report.findings);
    }

    // Main spec and active-change deltas can both define a scenario; report it
    // once, at its first definition.
    let mut seen = BTreeSet::new();
    for scenario in index.entries().iter().filter(|e| e.kind == Kind::Scenario) {
        if !seen.insert(scenario.id.as_str()) || index.removed_by(scenario).is_some() {
            continue;
        }
        report.scenarios += 1;
        if linked.contains(scenario.id.as_str()) {
            report.linked_scenarios += 1;
        } else {
            report.findings.push(Finding {
                severity: Severity::Warning,
                code: "unlinked-scenario",
                file: scenario.source.clone(),
                line: scenario.line,
                message: format!(
                    "scenario `{}` is not linked from any test; add #[verifies(\"{}\")] to the test that verifies it",
                    scenario.title, scenario.id
                ),
            });
        }
    }

    report.sort();
    report
}

/// Scalar fields of a concept file.
const SCALAR_FIELDS: &[&str] = &["id", "type", "title", "capability"];

/// List fields and the reference kinds that fit each.
const LIST_FIELDS: &[(&str, &[&str])] = &[
    ("specified_by", &["spec"]),
    ("defined_by", &["fn", "type", "const", "file"]),
    ("produced_by", &["fn", "type", "const", "bin", "file"]),
    ("consumed_by", &["fn", "type", "const", "bin", "file"]),
    ("documented_in", &["doc"]),
    ("not_documented_in", &["doc"]),
    ("fixtures_in", &["file"]),
    ("decided_in", &["dec", "chg"]),
    ("related", &["con"]),
];

/// Checks the concept files and adds the findings and counts to `report`.
/// Call [`Report::sort`] afterwards.
pub fn lint_concepts(
    report: &mut Report,
    resolver: &Resolver,
    concepts: &[Concept],
    errors: &[ParseError],
) {
    report.concepts += concepts.len() + errors.len();
    for error in errors {
        report.findings.push(Finding {
            severity: Severity::Error,
            code: "invalid-concept",
            file: error.file.clone(),
            line: error.line,
            message: error.message.clone(),
        });
    }
    for concept in concepts {
        lint_concept(report, resolver, concept);
    }
}

fn lint_concept(report: &mut Report, resolver: &Resolver, concept: &Concept) {
    let mut references = 0;
    let mut finding = |severity, code, line, message| {
        report.findings.push(Finding {
            severity,
            code,
            file: concept.file.clone(),
            line,
            message,
        })
    };
    let expected = concept.expected_id();
    match concept.field("id") {
        None => finding(
            Severity::Error,
            "invalid-concept",
            1,
            format!("missing `id: {expected}`"),
        ),
        Some(field) if concept.scalar("id") != Some(expected.as_str()) => finding(
            Severity::Error,
            "invalid-concept",
            field.line,
            format!("`id` must be `{expected}` (the file name)"),
        ),
        Some(_) => {}
    }
    if let (Some(field), Some(kind)) = (concept.field("type"), concept.scalar("type")) {
        if kind != "Concept" {
            finding(
                Severity::Error,
                "invalid-concept",
                field.line,
                format!("`type` must be `Concept`, not `{kind}`"),
            );
        }
    }

    for field in &concept.fields {
        let key = field.key.as_str();
        let list_kinds = LIST_FIELDS
            .iter()
            .find(|(name, _)| *name == key)
            .map(|f| f.1);
        match (&field.value, list_kinds) {
            (Value::Scalar(value), None) if SCALAR_FIELDS.contains(&key) => {
                if key == "capability" && !resolver.is_capability(value) {
                    finding(
                        Severity::Error,
                        "broken-ref",
                        field.line,
                        format!(
                            "`capability`: no OpenSpec capability `{value}` in openspec/specs/"
                        ),
                    );
                }
            }
            (Value::List(_), None) if SCALAR_FIELDS.contains(&key) => finding(
                Severity::Error,
                "invalid-concept",
                field.line,
                format!("`{key}` must be a single value"),
            ),
            (Value::Scalar(_), Some(_)) => finding(
                Severity::Error,
                "invalid-concept",
                field.line,
                format!("`{key}` must be a list (one `- item` line per reference)"),
            ),
            (Value::List(items), Some(kinds)) => {
                let mut seen = BTreeSet::new();
                for item in items {
                    let reference = item.text.as_str();
                    report_reference(&mut finding, &mut seen, key, kinds, item.line, reference);
                    references += 1;
                    match resolver.resolve(reference) {
                        Resolution::Resolved => {}
                        Resolution::Broken(reason) => finding(
                            Severity::Error,
                            "broken-ref",
                            item.line,
                            format!("`{key}`: `{reference}`: {reason}"),
                        ),
                    }
                }
            }
            (_, None) => finding(
                Severity::Warning,
                "unknown-field",
                field.line,
                format!(
                    "unknown field `{key}`; known fields: {}",
                    SCALAR_FIELDS
                        .iter()
                        .copied()
                        .chain(LIST_FIELDS.iter().map(|f| f.0))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            ),
        }
    }

    // A section is either documented or dismissed, not both.
    let items = |key| match concept.field(key).map(|f| &f.value) {
        Some(Value::List(items)) => items.as_slice(),
        _ => &[],
    };
    for item in items("not_documented_in") {
        if items("documented_in").iter().any(|i| i.text == item.text) {
            finding(
                Severity::Warning,
                "conflicting-ref",
                item.line,
                format!(
                    "`{}` is in both `documented_in` and `not_documented_in`; keep one",
                    item.text
                ),
            );
        }
    }
    report.references += references;
}

/// Duplicate and kind-mismatch checks for one list item.
fn report_reference<'r>(
    finding: &mut impl FnMut(Severity, &'static str, usize, String),
    seen: &mut BTreeSet<&'r str>,
    key: &str,
    kinds: &[&str],
    line: usize,
    reference: &'r str,
) {
    if !seen.insert(reference) {
        finding(
            Severity::Warning,
            "duplicate-ref",
            line,
            format!("`{key}` lists `{reference}` more than once"),
        );
    }
    if let Some(kind) = resolve::kind(reference) {
        if !kinds.contains(&kind) {
            finding(
                Severity::Warning,
                "unexpected-ref-kind",
                line,
                format!(
                    "`{key}` expects {} references, not `{kind}:`",
                    kinds
                        .iter()
                        .map(|k| format!("`{k}:`"))
                        .collect::<Vec<_>>()
                        .join(" or ")
                ),
            );
        }
    }
}

fn check_link<'a>(
    index: &'a SpecIndex,
    link: &Link,
    linked: &mut BTreeSet<&'a str>,
    findings: &mut Vec<Finding>,
) {
    let mut finding = |severity, code, message| {
        findings.push(Finding {
            severity,
            code,
            file: link.file.clone(),
            line: link.line,
            message,
        })
    };
    let mut ids_seen = BTreeSet::new();
    for id in &link.ids {
        if !ids_seen.insert(id.as_str()) {
            finding(
                Severity::Warning,
                "duplicate-link",
                format!("`{}` links `{id}` more than once", link.function),
            );
            continue;
        }
        match index.resolve(id) {
            Err(err) => finding(
                Severity::Error,
                "unknown-link",
                format!("`{}`: {err}", link.function),
            ),
            Ok(entry) => {
                linked.insert(entry.id.as_str());
                if let Some(removal) = index.removed_by(entry) {
                    finding(
                        Severity::Warning,
                        "removed-link",
                        format!(
                            "`{}` links `{id}`, which active change `{}` removes",
                            link.function,
                            change_name(&removal.source)
                        ),
                    );
                }
            }
        }
    }
}

/// `openspec/changes/<name>/specs/<capability>/spec.md` -> `<name>`.
fn change_name(delta_spec: &Path) -> String {
    delta_spec
        .ancestors()
        .nth(3)
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| delta_spec.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::scan_source;

    const SPEC: &str = "### Requirement: Things merge

#### Scenario: Two things become one

#### Scenario: Disjoint things stay apart

### Requirement: Legacy

#### Scenario: Legacy works
";

    fn index(extra: Option<(&str, &str)>) -> SpecIndex {
        let mut index = SpecIndex::default();
        index.add_source("demo", Path::new("openspec/specs/demo/spec.md"), SPEC);
        if let Some((path, text)) = extra {
            index.add_source("demo", Path::new(path), text);
        }
        index
    }

    fn scan(source: &str) -> Scan {
        let (links, problems) = scan_source(Path::new("src/lib.rs"), source).unwrap();
        Scan {
            links,
            problems,
            files: 1,
        }
    }

    fn codes(report: &Report) -> Vec<(&'static str, usize)> {
        report.findings.iter().map(|f| (f.code, f.line)).collect()
    }

    #[test]
    fn fully_linked_specs_are_clean() {
        let source = r#"
#[verifies("demo/two-things-become-one", "demo/disjoint-things-stay-apart")]
fn a() {}
#[verifies("demo/legacy-works", "demo/legacy")]
fn b() {}
"#;
        let report = lint(&index(None), &scan(source));
        assert!(report.findings.is_empty(), "{:?}", report.findings);
        assert_eq!(report.scenarios, 3);
        assert_eq!(report.linked_scenarios, 3);
        assert_eq!(report.links, 4);
        assert_eq!(report.linking_functions, 2);
    }

    #[test]
    fn reports_unknown_duplicate_and_unlinked() {
        let source = r#"
#[verifies("demo/two-things-become-on", "demo/legacy-works", "demo/legacy-works")]
fn a() {}
"#;
        let report = lint(&index(None), &scan(source));
        assert_eq!(
            codes(&report),
            vec![
                ("unknown-link", 3),
                // Warnings sorted by file: the spec lines of the two scenarios
                // nothing links to, then the source line of the duplicate.
                ("unlinked-scenario", 3),
                ("unlinked-scenario", 5),
                ("duplicate-link", 3),
            ]
        );
        let unknown = &report.findings[0];
        assert!(unknown
            .message
            .contains("did you mean `demo/two-things-become-one`?"));
        assert_eq!(report.count(Severity::Error), 1);
        assert_eq!(
            unknown.render(Path::new("")),
            "src/lib.rs:3: error[unknown-link]: `a`: no requirement or scenario with spec id \
             `demo/two-things-become-on`; did you mean `demo/two-things-become-one`?"
        );
    }

    #[test]
    fn removed_scenarios_need_no_test_and_links_to_them_are_flagged() {
        let removal = (
            "openspec/changes/drop-legacy/specs/demo/spec.md",
            "## REMOVED Requirements\n\n### Requirement: Legacy\n",
        );
        let source = r#"
#[verifies("demo/two-things-become-one", "demo/disjoint-things-stay-apart", "demo/legacy-works")]
fn a() {}
"#;
        let report = lint(&index(Some(removal)), &scan(source));
        assert_eq!(codes(&report), vec![("removed-link", 3)]);
        assert!(report.findings[0]
            .message
            .contains("active change `drop-legacy` removes"));
        assert_eq!(report.scenarios, 2);
    }

    #[test]
    fn invalid_attributes_are_errors() {
        let report = lint(&index(None), &scan("#[verifies(1)]\nfn a() {}\n"));
        assert_eq!(report.findings[0].code, "invalid-link");
        assert_eq!(report.findings[0].severity, Severity::Error);
    }

    #[test]
    fn summary_line() {
        let report = lint(
            &index(None),
            &scan("#[verifies(\"demo/legacy-works\")]\nfn a() {}\n"),
        );
        assert_eq!(
            report.summary(),
            "kg lint: 1/3 scenarios linked; 1 links in 1 functions across 1 files; \
             0 references in 0 concepts; 0 errors, 2 warnings"
        );
    }
}
