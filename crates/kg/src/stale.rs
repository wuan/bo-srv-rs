//! `kg lint --base <rev>`: concepts that may have gone stale.
//!
//! A concept lists what changes with it. When a branch changes what one of
//! its links points at but not the concept file, the concept may no longer
//! hold. That is reported as a note, never as an error: most edits leave the
//! concept true, and only a reader can tell. The note names the changed files
//! and the links that point into them, so checking it takes one read of the
//! concept.
//!
//! A link counts as changed when the diff touches the lines it points at
//! ([`span`]): a Rust item with its doc comment and attributes, a Markdown
//! section (doc anchor, requirement, scenario), or a decision's paragraph.
//! Links to a whole file (`file:`, `bin:`, `cap:`, a doc without anchor) and
//! targets whose extent cannot be found count on any change to their file.
//!
//! "Changed" means changed in the working tree or in a commit since the
//! merge-base of `<rev>` and `HEAD`, so the check works the same before a
//! commit, on a branch, and in CI on a pull request.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::process::Command;

use crate::graph::{relative_file, EdgeKind, Graph, Node, NodeKind};
use crate::lint::{Finding, Severity};

/// Changed lines per file (relative to the root), numbered as in the working
/// tree.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Changes {
    files: BTreeMap<String, Lines>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Lines {
    /// The whole file counts as changed (binary, mode change, or unknown).
    All,
    /// Inclusive, 1-based line ranges.
    Ranges(Vec<(usize, usize)>),
}

impl Changes {
    /// Every line of each of `files` changed.
    pub fn whole_files<S: Into<String>>(files: impl IntoIterator<Item = S>) -> Self {
        Changes {
            files: files.into_iter().map(|f| (f.into(), Lines::All)).collect(),
        }
    }

    /// The changes in the output of `git diff -U0`. A pure deletion after
    /// line `n` counts as a change of line `n` (line 1 at the top).
    /// Deleted files are left out: nothing can link into them any more.
    pub fn parse_diff(diff: &str) -> Self {
        let mut files = BTreeMap::new();
        let mut current: Option<String> = None;
        for line in diff.lines() {
            if let Some(header) = line.strip_prefix("diff --git ") {
                // Replaced by the exact `+++ b/` path when the diff has hunks.
                current = header.rsplit_once(" b/").map(|(_, path)| path.to_string());
                if let Some(path) = &current {
                    files.insert(path.clone(), Lines::All);
                }
            } else if line == "+++ /dev/null" {
                if let Some(path) = current.take() {
                    files.remove(&path);
                }
            } else if let Some(path) = line.strip_prefix("+++ b/") {
                if let Some(old) = current.replace(path.to_string()) {
                    files.remove(&old);
                }
                files.insert(path.to_string(), Lines::All);
            } else if let (Some(path), Some(range)) = (&current, hunk_range(line)) {
                match files.entry(path.clone()).or_insert(Lines::All) {
                    lines @ Lines::All => *lines = Lines::Ranges(vec![range]),
                    Lines::Ranges(ranges) => ranges.push(range),
                }
            }
        }
        Changes { files }
    }

    /// Whether `file` changed at all.
    pub fn contains_file(&self, file: &str) -> bool {
        self.files.contains_key(file)
    }

    /// Whether a change touches lines `first..=last` of `file`.
    pub fn touches(&self, file: &str, first: usize, last: usize) -> bool {
        match self.files.get(file) {
            None => false,
            Some(Lines::All) => true,
            Some(Lines::Ranges(ranges)) => ranges.iter().any(|&(a, b)| a <= last && first <= b),
        }
    }
}

/// The new-side lines of a `@@ -a,b +c,d @@` hunk header.
fn hunk_range(line: &str) -> Option<(usize, usize)> {
    let rest = line.strip_prefix("@@ -")?;
    let new = rest.split_whitespace().nth(1)?.strip_prefix('+')?;
    let (start, count) = match new.split_once(',') {
        Some((start, count)) => (start.parse::<usize>().ok()?, count.parse::<usize>().ok()?),
        None => (new.parse::<usize>().ok()?, 1),
    };
    Some(if count == 0 {
        (start.max(1), start.max(1))
    } else {
        (start, start + count - 1)
    })
}

/// What changed between the merge-base of `base` and `HEAD`, and the working
/// tree.
pub fn changes(root: &Path, base: &str) -> Result<Changes, String> {
    let merge_base = git(root, &["merge-base", base, "HEAD"])?;
    let merge_base = merge_base.trim();
    let diff = git(
        root,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--relative",
            merge_base,
            "--",
        ],
    )?;
    Ok(Changes::parse_diff(&diff))
}

/// The lines `node` points at, `None` for its whole file: a Rust item with
/// its doc comment and attributes, or the Markdown section or paragraph at
/// its line. `text` is the content of the node's file.
pub fn span(node: &Node, text: &str) -> Option<(usize, usize)> {
    let location = node.location.as_ref()?;
    if location.line == 0 {
        return None;
    }
    let extension = location.file.extension().and_then(|e| e.to_str());
    match (node.kind, extension) {
        (NodeKind::Item, Some("rs")) => rust_item_span(text, location.line),
        (
            NodeKind::Doc | NodeKind::Requirement | NodeKind::Scenario | NodeKind::Decision,
            Some("md"),
        ) => markdown_span(text, location.line),
        _ => None,
    }
}

/// The item declared at `line`: back over the doc comment and attributes
/// above it, forward to the first line at which the declaration parses as
/// a complete item. `None` when it never does.
fn rust_item_span(text: &str, line: usize) -> Option<(usize, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let declaration = line.checked_sub(1).filter(|&i| i < lines.len())?;
    let mut first = declaration;
    while first > 0 {
        let above = lines[first - 1].trim_start();
        if above.starts_with("//") || above.starts_with("#[") {
            first -= 1;
        } else {
            break;
        }
    }
    let mut source = String::new();
    for (index, current) in lines.iter().enumerate().skip(declaration) {
        source.push_str(current);
        source.push('\n');
        let end = current.trim_end();
        if (end.ends_with('}') || end.ends_with(';')) && parses_as_item(&source) {
            return Some((first + 1, index + 1));
        }
    }
    None
}

fn parses_as_item(source: &str) -> bool {
    syn::parse_str::<syn::Item>(source).is_ok()
        || syn::parse_str::<syn::ImplItem>(source).is_ok()
        || syn::parse_str::<syn::TraitItem>(source).is_ok()
}

/// A heading at `line` spans to the next heading of the same or a higher
/// level; any other line spans its paragraph, or its list item.
fn markdown_span(text: &str, line: usize) -> Option<(usize, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let start = line.checked_sub(1).filter(|&i| i < lines.len())?;
    let level = heading_level(lines[start]);
    let item = is_list_item(lines[start]);
    let mut in_fence = false;
    let mut end = start;
    for (index, current) in lines.iter().enumerate().skip(start + 1) {
        if current.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        let ends = if in_fence {
            false
        } else if level > 0 {
            (1..=level).contains(&heading_level(current))
        } else {
            current.trim().is_empty()
                || heading_level(current) > 0
                || (item && is_list_item(current))
        };
        if ends {
            break;
        }
        end = index;
    }
    Some((start + 1, end + 1))
}

/// 1 to 6 for an ATX heading, else 0.
fn heading_level(line: &str) -> usize {
    let level = line.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&level) && line[level..].starts_with(' ') {
        level
    } else {
        0
    }
}

fn is_list_item(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("- ") || line.starts_with("* ")
}

fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// How many links per file a note names before it says `+n more`.
const LINKS_PER_FILE: usize = 3;

/// One `stale-concept` note per concept with a link whose target `changed`
/// touches ([`span`]), unless the concept file changed too. `related` links
/// are not followed: a related concept has its own note. Dismissals
/// (`not_documented_in`) are not links at all.
pub fn stale_concepts(graph: &Graph, root: &Path, changed: &Changes, base: &str) -> Vec<Finding> {
    let mut texts: HashMap<String, Option<String>> = HashMap::new();
    let mut findings = Vec::new();
    for concept in graph.nodes_of(NodeKind::Concept) {
        let Some(location) = &concept.location else {
            continue;
        };
        if changed.contains_file(&relative_file(location, root)) {
            continue;
        }
        // Changed file -> links into it, in edge order.
        let mut hits: Vec<(String, Vec<String>)> = Vec::new();
        for edge in graph.outgoing(&concept.id) {
            if edge.kind == EdgeKind::Related || edge.kind.is_dismissal() {
                continue;
            }
            let Some(node) = graph.node(&edge.to) else {
                continue;
            };
            let Some(target) = &node.location else {
                continue;
            };
            let file = relative_file(target, root);
            if !changed.contains_file(&file) {
                continue;
            }
            let text = texts
                .entry(file.clone())
                .or_insert_with(|| std::fs::read_to_string(&target.file).ok());
            let touched = match text.as_deref().and_then(|text| span(node, text)) {
                Some((first, last)) => changed.touches(&file, first, last),
                None => true,
            };
            if !touched {
                continue;
            }
            let link = format!("{} {}", edge.kind.name(), edge.to);
            match hits.iter_mut().find(|(f, _)| *f == file) {
                Some((_, links)) => {
                    if !links.contains(&link) {
                        links.push(link);
                    }
                }
                None => hits.push((file, vec![link])),
            }
        }
        if hits.is_empty() {
            continue;
        }
        let files: Vec<String> = hits
            .iter()
            .map(|(file, links)| {
                let mut shown: Vec<&str> = links
                    .iter()
                    .take(LINKS_PER_FILE)
                    .map(String::as_str)
                    .collect();
                let more = links.len().saturating_sub(LINKS_PER_FILE);
                let more = format!("+{more} more");
                if links.len() > LINKS_PER_FILE {
                    shown.push(&more);
                }
                format!("{file} ({})", shown.join(", "))
            })
            .collect();
        findings.push(Finding {
            severity: Severity::Note,
            code: "stale-concept",
            file: location.file.clone(),
            line: location.line,
            message: format!(
                "`{}` was not updated, but files it links changed since `{base}`: {}; \
                 check that the concept still holds and update it if not",
                concept.id,
                files.join("; ")
            ),
        });
    }
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/project")
    }

    fn graph() -> Graph {
        crate::run_build(&crate::BuildOptions {
            root: fixture(),
            scan: vec!["src".into()],
        })
        .unwrap()
    }

    /// `(concept file name, message)` of each note, for whole changed files.
    fn notes(changed: &[&str]) -> Vec<(String, String)> {
        notes_for(&Changes::whole_files(changed.iter().copied()))
    }

    fn notes_for(changed: &Changes) -> Vec<(String, String)> {
        stale_concepts(&graph(), &fixture(), changed, "main")
            .into_iter()
            .map(|f| {
                assert_eq!(
                    (f.severity, f.code, f.line),
                    (Severity::Note, "stale-concept", 1)
                );
                let name = f.file.file_name().unwrap().to_string_lossy().into_owned();
                (name, f.message)
            })
            .collect()
    }

    #[test]
    fn a_changed_linked_file_flags_the_concept() {
        let found = notes(&["src/things.rs"]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "demo.md");
        assert_eq!(
            found[0].1,
            "`con:demo` was not updated, but files it links changed since `main`: \
             src/things.rs (DEFINED_BY fn:things::build, PRODUCED_BY type:things::Thing, \
             FIXTURES_IN file:src/things.rs); check that the concept still holds and update \
             it if not"
        );
    }

    #[test]
    fn updating_the_concept_clears_the_note() {
        assert!(notes(&["src/things.rs", "kg/concepts/demo.md"]).is_empty());
    }

    #[test]
    fn unrelated_files_and_related_concepts_do_not_count() {
        assert!(notes(&["src/lib.rs", "Cargo.toml"]).is_empty());
        // `con:other` is related to `con:demo`, but its own file changing
        // says nothing about `con:demo`.
        assert!(notes(&["kg/concepts/other.md"]).is_empty());
    }

    #[test]
    fn dismissed_sections_do_not_count() {
        // `con:other` dismisses `doc:README.md#get_things`; only the concepts
        // that link README.md are flagged.
        let names: Vec<String> = notes(&["README.md"]).into_iter().map(|n| n.0).collect();
        assert_eq!(names, ["broken.md", "demo.md"]);
    }

    #[test]
    fn every_changed_file_is_listed_once() {
        let found = notes(&[
            "src/stats/mod.rs",
            "README.md",
            "openspec/specs/demo/spec.md",
        ]);
        let names: Vec<&str> = found.iter().map(|(f, _)| f.as_str()).collect();
        // `con:broken` links `doc:README.md` too.
        assert_eq!(names, ["broken.md", "demo.md", "other.md"]);
        // Files in link order, each once with all its links.
        assert!(
            found[1].1.contains(
                "since `main`: openspec/specs/demo/spec.md (CAPABILITY cap:demo, \
                 SPECIFIED_BY spec:demo/things-merge); README.md (DOCUMENTED_IN \
                 doc:README.md#file-format); check"
            ),
            "{}",
            found[1].1
        );
        assert!(
            found[2]
                .1
                .contains("src/stats/mod.rs (CONSUMED_BY file:src/stats/mod.rs)"),
            "{}",
            found[2].1
        );
    }

    #[test]
    fn long_link_lists_are_cut() {
        use crate::graph::{Edge, Extractor, Node, Provenance};
        use crate::resolve::Location;
        let root = Path::new("/root");
        let at = |file: &str| Location {
            file: root.join(file),
            line: 1,
        };
        let mut graph = Graph::default();
        let mut node = |id: &str, kind, file: &str| {
            graph.add_node(Node {
                id: id.into(),
                kind,
                title: None,
                location: Some(at(file)),
                status: None,
            });
        };
        node("con:c", NodeKind::Concept, "kg/concepts/c.md");
        for i in 0..5 {
            node(&format!("fn:m::f{i}"), NodeKind::Item, "src/m.rs");
        }
        for i in 0..5 {
            graph.add_edge(Edge {
                from: "con:c".into(),
                kind: EdgeKind::ConsumedBy,
                to: format!("fn:m::f{i}"),
                provenance: Provenance {
                    extractor: Extractor::Authored,
                    location: at("kg/concepts/c.md"),
                },
            });
        }
        let found = stale_concepts(&graph, root, &Changes::whole_files(["src/m.rs"]), "main");
        assert!(
            found[0].message.contains(
                "src/m.rs (CONSUMED_BY fn:m::f0, CONSUMED_BY fn:m::f1, CONSUMED_BY fn:m::f2, +2 more)"
            ),
            "{}",
            found[0].message
        );
    }

    /// A diff of `src/things.rs` at `lines`.
    fn things_diff(lines: &str) -> Changes {
        Changes::parse_diff(&format!(
            "diff --git a/src/things.rs b/src/things.rs\n\
             --- a/src/things.rs\n\
             +++ b/src/things.rs\n\
             @@ -1 +{lines} @@\n"
        ))
    }

    #[test]
    fn only_touched_items_count() {
        // `fn build` is line 15; `inner::nested` (18) is linked by nothing
        // but the whole-file `fixtures_in` link.
        let found = notes_for(&things_diff("18"));
        assert_eq!(found.len(), 1);
        assert!(
            found[0]
                .1
                .contains("src/things.rs (FIXTURES_IN file:src/things.rs); check"),
            "{}",
            found[0].1
        );
        let found = notes_for(&things_diff("15"));
        assert!(
            found[0].1.contains(
                "src/things.rs (DEFINED_BY fn:things::build, FIXTURES_IN file:src/things.rs)"
            ),
            "{}",
            found[0].1
        );
        // `impl Thing` is not `struct Thing` (line 1).
        let found = notes_for(&things_diff("4"));
        assert!(!found[0].1.contains("type:things::Thing"), "{}", found[0].1);
    }

    #[test]
    fn only_touched_sections_count() {
        let readme = fs::read_to_string(fixture().join("README.md")).unwrap();
        let line = readme
            .lines()
            .position(|l| l.starts_with('#') && l.contains("File format"))
            .unwrap()
            + 1;
        let diff = |at: usize| {
            Changes::parse_diff(&format!(
                "diff --git a/README.md b/README.md\n+++ b/README.md\n@@ -1,0 +{at},1 @@\n"
            ))
        };
        let names = |changed: &Changes| -> Vec<String> {
            notes_for(changed).into_iter().map(|(f, _)| f).collect()
        };
        // In the section: `con:demo`; `con:broken` links the whole README.
        assert_eq!(names(&diff(line)), ["broken.md", "demo.md"]);
        // Above the heading only the whole-file link counts.
        if line > 1 {
            assert_eq!(names(&diff(line - 1)), ["broken.md"]);
        }
    }

    #[test]
    fn parse_diff_reads_hunks_renames_and_deletions() {
        let changes = Changes::parse_diff(
            "diff --git a/a.rs b/a.rs\n\
             index 1..2 100644\n\
             --- a/a.rs\n\
             +++ b/a.rs\n\
             @@ -3,2 +3,4 @@ fn x() {\n\
             +x\n\
             @@ -20,3 +22,0 @@\n\
             diff --git a/old.md b/new.md\n\
             similarity index 90%\n\
             rename from old.md\n\
             rename to new.md\n\
             --- a/old.md\n\
             +++ b/new.md\n\
             @@ -1 +1 @@\n\
             diff --git a/gone.rs b/gone.rs\n\
             --- a/gone.rs\n\
             +++ /dev/null\n\
             @@ -1,5 +0,0 @@\n\
             diff --git a/logo.png b/logo.png\n\
             Binary files a/logo.png and b/logo.png differ\n",
        );
        assert!(changes.touches("a.rs", 1, 3));
        assert!(changes.touches("a.rs", 6, 6));
        assert!(!changes.touches("a.rs", 7, 21));
        // A deletion after line 22.
        assert!(changes.touches("a.rs", 22, 22));
        assert!(!changes.touches("a.rs", 23, 30));
        assert!(changes.touches("new.md", 1, 1) && !changes.contains_file("old.md"));
        assert!(!changes.contains_file("gone.rs"));
        assert!(changes.touches("logo.png", 1000, 1000));
    }

    #[test]
    fn rust_spans_cover_docs_attributes_and_body() {
        let text = "use x;\n\
                    \n\
                    /// Docs.\n\
                    #[inline]\n\
                    pub fn f() {\n\
                    \x20   let s = \"}\";\n\
                    }\n\
                    \n\
                    impl T {\n\
                    \x20   pub fn g(&self) -> u32 {\n\
                    \x20       1\n\
                    \x20   }\n\
                    }\n\
                    pub const C: u32 = 1;\n";
        assert_eq!(rust_item_span(text, 5), Some((3, 7)));
        assert_eq!(rust_item_span(text, 10), Some((10, 12)));
        assert_eq!(rust_item_span(text, 14), Some((14, 14)));
        assert_eq!(rust_item_span("fn broken( {\n", 1), None);
    }

    #[test]
    fn markdown_spans_follow_headings_paragraphs_and_list_items() {
        let text = "# Top\n\
                    \n\
                    ## A\n\
                    text\n\
                    ```\n\
                    # not a heading\n\
                    ```\n\
                    ### A.1\n\
                    more\n\
                    ## B\n\
                    **Lead.** one\n\
                    two\n\
                    \n\
                    - item one\n\
                    \x20 continued\n\
                    - item two\n";
        assert_eq!(markdown_span(text, 3), Some((3, 9)));
        assert_eq!(markdown_span(text, 8), Some((8, 9)));
        assert_eq!(markdown_span(text, 1), Some((1, 16)));
        assert_eq!(markdown_span(text, 11), Some((11, 12)));
        assert_eq!(markdown_span(text, 14), Some((14, 15)));
        assert_eq!(markdown_span(text, 99), None);
    }

    fn run_git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=kg", "-c", "user.email=kg@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(status.status.success(), "git {args:?}: {status:?}");
    }

    #[test]
    fn changed_files_covers_commits_and_the_working_tree() {
        let dir = std::env::temp_dir().join(format!(
            "kg-stale-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        run_git(&dir, &["init", "-q", "-b", "main"]);
        for file in ["a.txt", "b.txt", "c.txt"] {
            fs::write(dir.join(file), "1\n").unwrap();
        }
        run_git(&dir, &["add", "."]);
        run_git(&dir, &["commit", "-q", "-m", "base"]);
        run_git(&dir, &["checkout", "-q", "-b", "topic"]);
        fs::write(dir.join("a.txt"), "2\n").unwrap();
        run_git(&dir, &["commit", "-q", "-am", "change a"]);
        // Uncommitted change, and a later commit on main that is not ours.
        fs::write(dir.join("b.txt"), "2\n").unwrap();
        run_git(&dir, &["stash", "-q"]);
        run_git(&dir, &["checkout", "-q", "main"]);
        fs::write(dir.join("c.txt"), "2\n").unwrap();
        run_git(&dir, &["commit", "-q", "-am", "change c on main"]);
        run_git(&dir, &["checkout", "-q", "topic"]);
        run_git(&dir, &["stash", "pop", "-q"]);

        let changed = changes(&dir, "main").unwrap();
        assert!(changed.contains_file("a.txt") && changed.contains_file("b.txt"));
        assert!(!changed.contains_file("c.txt"));
        assert!(changed.touches("a.txt", 1, 1));
        let err = changes(&dir, "no-such-branch").unwrap_err();
        assert!(
            err.starts_with("`git merge-base no-such-branch HEAD` failed"),
            "{err}"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
