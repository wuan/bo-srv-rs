//! OpenSpec spec model: turns `openspec/**/spec.md` files into linkable
//! requirement and scenario entries with stable IDs.
//!
//! IDs have the form `<capability>/<slug>`, where the slug is derived from a
//! `### Requirement:` or `#### Scenario:` heading (see [`slugify`]).  The
//! capability is the directory name below `specs/`.
//!
//! Sources, in load order:
//!
//! 1. main specs: `openspec/specs/<capability>/spec.md`
//! 2. delta specs of *active* changes:
//!    `openspec/changes/<change>/specs/<capability>/spec.md` (the `archive`
//!    directory is skipped).  Requirements below a `## REMOVED Requirements`
//!    section are ignored.
//!
//! This crate is shared by the `spec-link` `#[verifies]` attribute and future
//! tooling, so both always agree on what an ID means.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Environment variable that overrides the discovered `openspec` directory.
pub const OPENSPEC_DIR_ENV: &str = "SPEC_LINK_OPENSPEC_DIR";

/// Whether an entry is a requirement or a scenario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Requirement,
    Scenario,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::Requirement => "requirement",
            Kind::Scenario => "scenario",
        })
    }
}

/// One linkable requirement or scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// `<capability>/<slug>`.
    pub id: String,
    pub kind: Kind,
    pub capability: String,
    /// Title of the requirement (for a scenario: of its enclosing requirement).
    pub requirement: String,
    /// Heading text after `Requirement:` / `Scenario:`.
    pub title: String,
    /// Markdown body below the heading up to the next heading, trimmed.
    pub body: String,
    pub source: PathBuf,
    /// 1-based line of the heading in `source`.
    pub line: usize,
}

impl Entry {
    /// Markdown text describing the linked entry, used as rustdoc on the test.
    pub fn doc_text(&self) -> String {
        let mut text = match self.kind {
            Kind::Scenario => format!(
                "Verifies scenario **{}** (`{}`), requirement *{}*.",
                self.title, self.id, self.requirement
            ),
            Kind::Requirement => {
                format!("Verifies requirement **{}** (`{}`).", self.title, self.id)
            }
        };
        if !self.body.is_empty() {
            text.push_str("\n\n");
            text.push_str(&self.body);
        }
        text
    }
}

/// Why an ID could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    /// Not of the form `<capability>/<slug>`.
    Malformed {
        id: String,
    },
    UnknownCapability {
        id: String,
        known: Vec<String>,
    },
    NotFound {
        id: String,
        suggestions: Vec<String>,
    },
    /// A requirement and a scenario share the slug.
    Ambiguous {
        id: String,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::Malformed { id } => write!(
                f,
                "malformed spec id `{id}`: expected `<capability>/<requirement-or-scenario-slug>`"
            ),
            ResolveError::UnknownCapability { id, known } => {
                let capability = id.split('/').next().unwrap_or(id);
                write!(f, "unknown capability `{capability}` in spec id `{id}`")?;
                if !known.is_empty() {
                    write!(f, "; known capabilities: {}", backticked(known))?;
                }
                Ok(())
            }
            ResolveError::NotFound { id, suggestions } => {
                write!(f, "no requirement or scenario with spec id `{id}`")?;
                if !suggestions.is_empty() {
                    write!(f, "; did you mean {}?", backticked(suggestions))?;
                }
                Ok(())
            }
            ResolveError::Ambiguous { id } => write!(
                f,
                "spec id `{id}` matches both a requirement and a scenario; rename one of the headings"
            ),
        }
    }
}

impl std::error::Error for ResolveError {}

fn backticked(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("`{item}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// All requirements and scenarios of an `openspec` directory.
#[derive(Debug, Default, Clone)]
pub struct SpecIndex {
    entries: Vec<Entry>,
    removed: Vec<Entry>,
    files: Vec<PathBuf>,
}

impl SpecIndex {
    /// Loads main specs and active-change delta specs below `openspec_dir`.
    pub fn load(openspec_dir: &Path) -> io::Result<Self> {
        let mut index = SpecIndex::default();
        for path in spec_files(&openspec_dir.join("specs"))? {
            index.add_file(&path)?;
        }
        for change in sorted_subdirs(&openspec_dir.join("changes"))? {
            if change.file_name().is_some_and(|name| name == "archive") {
                continue;
            }
            for path in spec_files(&change.join("specs"))? {
                index.add_file(&path)?;
            }
        }
        Ok(index)
    }

    fn add_file(&mut self, path: &Path) -> io::Result<()> {
        let capability = path
            .parent()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let text = fs::read_to_string(path)?;
        self.add_source(&capability, path, &text);
        Ok(())
    }

    /// Parses one spec file's `text` as capability `capability`.
    pub fn add_source(&mut self, capability: &str, source: &Path, text: &str) {
        let (entries, removed) = parse_spec_sections(capability, source, text);
        self.entries.extend(entries);
        self.removed.extend(removed);
        self.files.push(source.to_path_buf());
    }

    /// Every spec file that was read, in load order.
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Requirements and scenarios listed under `## REMOVED Requirements` in an
    /// active change.  They are not part of [`SpecIndex::entries`]: until the
    /// change is archived, the main spec still defines them.
    pub fn removed(&self) -> &[Entry] {
        &self.removed
    }

    /// The active-change entry that removes `entry`, if any: either the entry
    /// itself or, for a scenario, its whole requirement is listed as removed.
    pub fn removed_by(&self, entry: &Entry) -> Option<&Entry> {
        let requirement_id = format!("{}/{}", entry.capability, slugify(&entry.requirement));
        self.removed.iter().find(|removed| {
            removed.id == entry.id
                || (removed.kind == Kind::Requirement && removed.id == requirement_id)
        })
    }

    /// Resolves `id`.  When the same ID is defined both in a main spec and in
    /// an active change, the change's entry wins: it describes the behaviour
    /// being implemented.
    pub fn resolve(&self, id: &str) -> Result<&Entry, ResolveError> {
        let Some((capability, slug)) = id.split_once('/') else {
            return Err(ResolveError::Malformed { id: id.into() });
        };
        if capability.is_empty() || slug.is_empty() || slug.contains('/') {
            return Err(ResolveError::Malformed { id: id.into() });
        }
        let matches: Vec<&Entry> = self.entries.iter().filter(|e| e.id == id).collect();
        match matches.as_slice() {
            [] => Err(self.not_found(id, capability)),
            [first, rest @ ..] if rest.iter().any(|e| e.kind != first.kind) => {
                Err(ResolveError::Ambiguous { id: id.into() })
            }
            [.., last] => Ok(last),
        }
    }

    fn not_found(&self, id: &str, capability: &str) -> ResolveError {
        if !self.entries.iter().any(|e| e.capability == capability) {
            let mut known: Vec<String> =
                self.entries.iter().map(|e| e.capability.clone()).collect();
            known.sort();
            known.dedup();
            return ResolveError::UnknownCapability {
                id: id.into(),
                known,
            };
        }
        let slug = &id[capability.len() + 1..];
        // Typos (small edit distance) and truncated/partial slugs (substring).
        let limit = (slug.len() / 3).max(2);
        let mut candidates: Vec<(usize, &str)> = self
            .entries
            .iter()
            .filter(|e| e.capability == capability)
            .filter_map(|e| {
                let candidate = &e.id[capability.len() + 1..];
                let distance = if candidate.contains(slug) {
                    0
                } else {
                    levenshtein(slug, candidate)
                };
                (distance <= limit).then_some((distance, e.id.as_str()))
            })
            .collect();
        candidates.sort();
        candidates.dedup_by(|a, b| a.1 == b.1);
        let suggestions = candidates
            .into_iter()
            .take(3)
            .map(|(_, candidate)| candidate.to_string())
            .collect();
        ResolveError::NotFound {
            id: id.into(),
            suggestions,
        }
    }
}

/// Finds the `openspec` directory: [`OPENSPEC_DIR_ENV`] if set, otherwise
/// the first `openspec` directory found walking up from `start`.
pub fn find_openspec_dir(start: &Path) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(OPENSPEC_DIR_ENV) {
        return Some(PathBuf::from(dir));
    }
    start
        .ancestors()
        .map(|dir| dir.join("openspec"))
        .find(|candidate| candidate.is_dir())
}

/// Heading text to ID slug: lowercase ASCII alphanumerics, everything else
/// collapsed into single `-`, no leading or trailing `-`.
pub fn slugify(text: &str) -> String {
    let mut slug = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    slug
}

/// Parses requirement and scenario headings of one spec file, skipping those
/// under a `## REMOVED Requirements` section.
pub fn parse_spec(capability: &str, source: &Path, text: &str) -> Vec<Entry> {
    parse_spec_sections(capability, source, text).0
}

/// Like [`parse_spec`], but also returns the removed entries (second).
pub fn parse_spec_sections(
    capability: &str,
    source: &Path,
    text: &str,
) -> (Vec<Entry>, Vec<Entry>) {
    let mut entries: Vec<Entry> = Vec::new();
    // Parallel to `entries`: whether the entry sits in a REMOVED section.
    let mut removed_flags: Vec<bool> = Vec::new();
    let mut body: Vec<&str> = Vec::new();
    let mut requirement = String::new();
    let mut removed = false;
    let mut in_fence = false;
    // Index into `entries` that the collected body belongs to.
    let mut open: Option<usize> = None;

    for (number, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        let heading = if in_fence { None } else { heading_level(line) };
        let Some((level, title)) = heading else {
            if open.is_some() {
                body.push(line);
            }
            continue;
        };
        close(&mut entries, &mut open, &mut body);
        match level {
            2 => removed = title.to_ascii_uppercase().starts_with("REMOVED"),
            3 => {
                if let Some(name) = title.strip_prefix("Requirement:") {
                    requirement = name.trim().to_string();
                    entries.push(entry(
                        capability,
                        source,
                        number,
                        Kind::Requirement,
                        &requirement,
                        &requirement,
                    ));
                    removed_flags.push(removed);
                    open = Some(entries.len() - 1);
                }
            }
            4 => {
                if let Some(name) = title.strip_prefix("Scenario:") {
                    entries.push(entry(
                        capability,
                        source,
                        number,
                        Kind::Scenario,
                        &requirement,
                        name.trim(),
                    ));
                    removed_flags.push(removed);
                    open = Some(entries.len() - 1);
                }
            }
            _ => {}
        }
    }
    close(&mut entries, &mut open, &mut body);
    let (removed, kept): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .zip(removed_flags)
        .partition(|(_, removed)| *removed);
    (
        kept.into_iter().map(|(entry, _)| entry).collect(),
        removed.into_iter().map(|(entry, _)| entry).collect(),
    )
}

/// Stores the collected `body` lines on the entry that is still open.
fn close(entries: &mut [Entry], open: &mut Option<usize>, body: &mut Vec<&str>) {
    if let Some(index) = open.take() {
        entries[index].body = body.join("\n").trim().to_string();
    }
    body.clear();
}

fn entry(
    capability: &str,
    source: &Path,
    index: usize,
    kind: Kind,
    requirement: &str,
    title: &str,
) -> Entry {
    Entry {
        id: format!("{capability}/{}", slugify(title)),
        kind,
        capability: capability.to_string(),
        requirement: requirement.to_string(),
        title: title.to_string(),
        body: String::new(),
        source: source.to_path_buf(),
        line: index + 1,
    }
}

/// `## Title` -> `Some((2, "Title"))`.
fn heading_level(line: &str) -> Option<(usize, &str)> {
    let level = line.chars().take_while(|&c| c == '#').count();
    let rest = &line[level..];
    if level == 0 || !rest.starts_with(' ') {
        return None;
    }
    Some((level, rest.trim()))
}

/// `<dir>/<capability>/spec.md` for every capability directory, sorted.
fn spec_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    Ok(sorted_subdirs(dir)?
        .into_iter()
        .map(|capability| capability.join("spec.md"))
        .filter(|path| path.is_file())
        .collect())
}

fn sorted_subdirs(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut dirs = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.is_dir() {
            dirs.push(path);
        }
    }
    dirs.sort();
    Ok(dirs)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let substitution = previous[j] + usize::from(ca != *cb);
            current.push(substitution.min(previous[j + 1] + 1).min(current[j] + 1));
        }
        previous = current;
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "# demo Specification

## Purpose
Demo.

## Requirements

### Requirement: Things merge

The system SHALL merge things.

#### Scenario: Two things become one

- **WHEN** two things overlap
- **THEN** one thing is produced

```markdown
#### Scenario: Not a heading inside a code fence
```

#### Scenario: Disjoint things stay apart

- **WHEN** two things are disjoint
- **THEN** both stay
";

    fn index(sources: &[(&str, &str)]) -> SpecIndex {
        let mut index = SpecIndex::default();
        for (capability, text) in sources {
            index.add_source(capability, Path::new("spec.md"), text);
        }
        index
    }

    #[test]
    fn slugify_lowercases_and_collapses_punctuation() {
        assert_eq!(slugify("Two things become one"), "two-things-become-one");
        assert_eq!(slugify("  `x`, y & (z)! "), "x-y-z");
        assert_eq!(slugify("Merged cluster shape"), "merged-cluster-shape");
    }

    #[test]
    fn parses_requirements_and_scenarios_with_bodies() {
        let entries = parse_spec("demo", Path::new("spec.md"), SPEC);
        let ids: Vec<_> = entries.iter().map(|e| (e.kind, e.id.as_str())).collect();
        assert_eq!(
            ids,
            vec![
                (Kind::Requirement, "demo/things-merge"),
                (Kind::Scenario, "demo/two-things-become-one"),
                (Kind::Scenario, "demo/disjoint-things-stay-apart"),
            ]
        );
        assert_eq!(entries[0].body, "The system SHALL merge things.");
        assert!(entries[1].body.starts_with("- **WHEN** two things overlap"));
        assert_eq!(entries[1].requirement, "Things merge");
        assert_eq!(entries[1].line, 12);
        assert!(entries[2].body.ends_with("- **THEN** both stay"));
    }

    #[test]
    fn skips_removed_requirements() {
        let delta = "## ADDED Requirements

### Requirement: New thing

#### Scenario: New thing works

## REMOVED Requirements

### Requirement: Old thing

#### Scenario: Old thing works
";
        let ids: Vec<_> = parse_spec("demo", Path::new("spec.md"), delta)
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(ids, vec!["demo/new-thing", "demo/new-thing-works"]);
    }

    #[test]
    fn tracks_entries_removed_by_an_active_change() {
        let removal = "## REMOVED Requirements

### Requirement: Things merge
";
        let changed = index(&[("demo", SPEC), ("demo", removal)]);
        // Still resolvable: the main spec defines it until the change is archived.
        let scenario = changed.resolve("demo/two-things-become-one").unwrap();
        let by = changed
            .removed_by(scenario)
            .expect("removed with its requirement");
        assert_eq!(by.id, "demo/things-merge");
        let requirement = changed.resolve("demo/things-merge").unwrap();
        assert!(changed.removed_by(requirement).is_some());
        assert_eq!(changed.removed().len(), 1);

        let untouched = index(&[("demo", SPEC)]);
        assert!(untouched.removed_by(scenario).is_none());
    }

    #[test]
    fn resolves_known_ids() {
        let index = index(&[("demo", SPEC)]);
        let entry = index.resolve("demo/two-things-become-one").unwrap();
        assert_eq!(entry.kind, Kind::Scenario);
        assert_eq!(
            index.resolve("demo/things-merge").unwrap().kind,
            Kind::Requirement
        );
    }

    #[test]
    fn later_sources_win_for_duplicate_ids() {
        let modified = "## MODIFIED Requirements

### Requirement: Things merge

The system SHALL merge things faster.
";
        let index = index(&[("demo", SPEC), ("demo", modified)]);
        let entry = index.resolve("demo/things-merge").unwrap();
        assert_eq!(entry.body, "The system SHALL merge things faster.");
    }

    #[test]
    fn rejects_malformed_ids() {
        let index = index(&[("demo", SPEC)]);
        for id in ["demo", "/x", "demo/", "demo/a/b"] {
            assert!(
                matches!(index.resolve(id), Err(ResolveError::Malformed { .. })),
                "{id}"
            );
        }
    }

    #[test]
    fn suggests_close_ids_when_not_found() {
        let index = index(&[("demo", SPEC)]);
        let err = index.resolve("demo/two-things-become-on").unwrap_err();
        assert_eq!(
            err,
            ResolveError::NotFound {
                id: "demo/two-things-become-on".into(),
                suggestions: vec!["demo/two-things-become-one".into()],
            }
        );
        assert_eq!(
            err.to_string(),
            "no requirement or scenario with spec id `demo/two-things-become-on`; \
             did you mean `demo/two-things-become-one`?"
        );
    }

    #[test]
    fn reports_unknown_capability_with_known_ones() {
        let index = index(&[("demo", SPEC), ("other", SPEC)]);
        let err = index.resolve("dmeo/two-things-become-one").unwrap_err();
        assert_eq!(
            err.to_string(),
            "unknown capability `dmeo` in spec id `dmeo/two-things-become-one`; \
             known capabilities: `demo`, `other`"
        );
    }

    #[test]
    fn reports_requirement_scenario_slug_clash() {
        let clash = "### Requirement: Same name

#### Scenario: Same name
";
        let index = index(&[("demo", clash)]);
        assert!(matches!(
            index.resolve("demo/same-name"),
            Err(ResolveError::Ambiguous { .. })
        ));
    }

    #[test]
    fn doc_text_names_the_scenario_and_quotes_its_body() {
        let index = index(&[("demo", SPEC)]);
        let doc = index
            .resolve("demo/two-things-become-one")
            .unwrap()
            .doc_text();
        assert_eq!(
            doc,
            "Verifies scenario **Two things become one** (`demo/two-things-become-one`), \
             requirement *Things merge*.\n\n\
             - **WHEN** two things overlap\n- **THEN** one thing is produced\n\n\
             ```markdown\n#### Scenario: Not a heading inside a code fence\n```"
        );
    }

    #[test]
    fn levenshtein_distance() {
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("", "abc"), 3);
        assert_eq!(levenshtein("same", "same"), 0);
    }
}
