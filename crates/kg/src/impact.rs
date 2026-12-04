//! `kg impact`: everything a change to a concept touches.
//!
//! Starting from a concept file, the impact combines its authored links with
//! links derived from the project:
//!
//! - the scenarios of every linked requirement (and, with `capability:`, all
//!   requirements of that capability),
//! - the tests linking those requirements or scenarios via `#[verifies]`,
//! - every OpenSpec change (active or archived) whose delta specs touch them,
//!   and that change's `design.md` decisions,
//! - the impact of `related` concepts, one level deep by default.
//!
//! Callers and other users of the linked code items are not included: they
//! come from a code graph (see `doc/planning/knowledge-graph.md`, §7.1).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use spec_model::{parse_spec_sections, Kind};

use crate::concepts::{Concept, Value};
use crate::decisions;
use crate::links::Link;
use crate::resolve::{Location, Resolver};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Specs,
    Tests,
    Changes,
    Decisions,
    Code,
    Docs,
    Fixtures,
    Related,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Section::Specs => "Requirements and scenarios",
            Section::Tests => "Tests (#[verifies])",
            Section::Changes => "OpenSpec changes",
            Section::Decisions => "Decisions",
            Section::Code => "Code",
            Section::Docs => "Docs",
            Section::Fixtures => "Test fixtures",
            Section::Related => "Related concepts",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// Listed in the concept file under this field.
    Authored(String),
    /// Derived from the project; the text says how.
    Derived(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub section: Section,
    /// The reference (`spec:…`, `fn:…`), or `test <path>` for a test.
    pub reference: String,
    pub location: Option<Location>,
    pub origin: Origin,
    /// The related concept this entry was reached through, if any.
    pub via: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Impact {
    pub concept: String,
    pub title: Option<String>,
    pub file: PathBuf,
    pub entries: Vec<Entry>,
}

impl Impact {
    /// Project files a change to the concept may have to touch, relative to
    /// `root`: specs, tests, code, docs, fixtures and the concept files.
    /// Changes and decisions are history to read, not files to edit.
    pub fn files(&self, root: &Path) -> BTreeSet<PathBuf> {
        let editable = |section: Section| !matches!(section, Section::Changes | Section::Decisions);
        self.entries
            .iter()
            .filter(|e| editable(e.section))
            .filter_map(|e| e.location.as_ref().map(|l| l.file.as_path()))
            .chain(std::iter::once(self.file.as_path()))
            .filter_map(|file| file.strip_prefix(root).ok())
            .filter(|f| !f.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .collect()
    }
}

/// Computes the impact of concept `id`, following `related` concepts up to
/// `depth` levels.
pub fn impact(
    resolver: &Resolver,
    concepts: &[Concept],
    links: &[Link],
    id: &str,
    depth: usize,
) -> Result<Impact, String> {
    let concept = find(concepts, id)?;
    let mut builder = Builder {
        root: id.to_string(),
        resolver,
        concepts,
        links,
        entries: Vec::new(),
        seen: BTreeSet::new(),
    };
    let mut visited = BTreeSet::from([id.to_string()]);
    builder.concept(concept, None, depth, &mut visited);
    Ok(Impact {
        concept: id.to_string(),
        title: concept.scalar("title").map(str::to_string),
        file: concept.file.clone(),
        entries: builder.entries,
    })
}

/// The concepts that list `target` (a reference, or a project path) or a
/// reference located in the same file.
pub fn concepts_referencing(
    resolver: &Resolver,
    concepts: &[Concept],
    target: &str,
) -> Vec<String> {
    let target_file = if crate::resolve::kind(target).is_some() {
        resolver.locate(target).map(|l| l.file)
    } else {
        Some(resolver.root().join(target))
    };
    concepts
        .iter()
        .filter(|concept| {
            concept.fields.iter().any(|field| match &field.value {
                Value::List(items) => items.iter().any(|item| {
                    item.text == target
                        || target_file.as_ref().is_some_and(|file| {
                            resolver.locate(&item.text).is_some_and(|l| &l.file == file)
                        })
                }),
                Value::Scalar(_) => false,
            })
        })
        .map(Concept::expected_id)
        .collect()
}

fn find<'c>(concepts: &'c [Concept], id: &str) -> Result<&'c Concept, String> {
    concepts
        .iter()
        .find(|c| c.expected_id() == id)
        .ok_or_else(|| {
            let known: Vec<String> = concepts.iter().map(Concept::expected_id).collect();
            format!("no concept `{id}`; known: {}", known.join(", "))
        })
}

struct Builder<'r, 'a> {
    /// The concept whose impact is computed.
    root: String,
    resolver: &'r Resolver<'a>,
    concepts: &'r [Concept],
    links: &'r [Link],
    entries: Vec<Entry>,
    /// `(section, reference)` already listed, so derived entries do not
    /// repeat authored ones.
    seen: BTreeSet<(Section, String)>,
}

impl Builder<'_, '_> {
    fn push(&mut self, section: Section, reference: String, origin: Origin, via: &Option<String>) {
        if !self.seen.insert((section, reference.clone())) {
            return;
        }
        let location = self.resolver.locate(&reference);
        self.entries.push(Entry {
            section,
            reference,
            location,
            origin,
            via: via.clone(),
        });
    }

    fn push_at(
        &mut self,
        section: Section,
        reference: String,
        location: Location,
        origin: Origin,
        via: &Option<String>,
    ) {
        if !self.seen.insert((section, reference.clone())) {
            return;
        }
        self.entries.push(Entry {
            section,
            reference,
            location: Some(location),
            origin,
            via: via.clone(),
        });
    }

    fn concept(
        &mut self,
        concept: &Concept,
        via: Option<String>,
        depth: usize,
        visited: &mut BTreeSet<String>,
    ) {
        // Authored links.
        let mut related = Vec::new();
        for field in &concept.fields {
            let Value::List(items) = &field.value else {
                continue;
            };
            let Some(section) = section_of(&field.key) else {
                continue;
            };
            for item in items {
                let section = if item.text.starts_with("chg:") {
                    Section::Changes
                } else {
                    section
                };
                if section == Section::Related {
                    if item.text == self.root {
                        continue; // a related concept pointing back at the target
                    }
                    related.push(item.text.clone());
                }
                self.push(
                    section,
                    item.text.clone(),
                    Origin::Authored(field.key.clone()),
                    &via,
                );
            }
        }

        // Requirements: authored, plus all of the capability.
        let specs = self.resolver.specs();
        let mut spec_ids: BTreeSet<String> = match concept.field("specified_by").map(|f| &f.value) {
            Some(Value::List(items)) => items
                .iter()
                .filter_map(|item| item.text.strip_prefix("spec:"))
                .map(str::to_string)
                .collect(),
            _ => BTreeSet::new(),
        };
        if let Some(capability) = concept.scalar("capability") {
            for entry in specs
                .entries()
                .iter()
                .filter(|e| e.capability == capability && e.kind == Kind::Requirement)
            {
                spec_ids.insert(entry.id.clone());
                self.push(
                    Section::Specs,
                    format!("spec:{}", entry.id),
                    Origin::Derived(format!("capability `{capability}`")),
                    &via,
                );
            }
        }
        for id in spec_ids.clone() {
            let Ok(entry) = specs.resolve(&id) else {
                continue;
            };
            if entry.kind != Kind::Requirement {
                continue;
            }
            let (capability, title) = (entry.capability.clone(), entry.title.clone());
            let scenarios: Vec<String> = specs
                .entries()
                .iter()
                .filter(|e| {
                    e.kind == Kind::Scenario && e.capability == capability && e.requirement == title
                })
                .map(|e| e.id.clone())
                .collect();
            for scenario in scenarios {
                spec_ids.insert(scenario.clone());
                self.push(
                    Section::Specs,
                    format!("spec:{scenario}"),
                    Origin::Derived(format!("scenario of `spec:{id}`")),
                    &via,
                );
            }
        }

        // Tests linking any of them.
        let links = self.links;
        for link in links {
            let matched: Vec<&String> = link
                .ids
                .iter()
                .filter(|id| spec_ids.contains(*id))
                .collect();
            if let Some(first) = matched.first() {
                let more = if matched.len() > 1 {
                    format!(" (+{} more)", matched.len() - 1)
                } else {
                    String::new()
                };
                self.push_at(
                    Section::Tests,
                    format!("test {}", link.function),
                    Location {
                        file: link.file.clone(),
                        line: link.line,
                    },
                    Origin::Derived(format!("#[verifies(\"{first}\")]{more}")),
                    &via,
                );
            }
        }

        // Changes whose delta specs touch them, and their decisions.
        for (change, touched) in self.changes_touching(&spec_ids) {
            self.push(
                Section::Changes,
                format!("chg:{change}"),
                Origin::Derived(format!("delta spec touches `spec:{touched}`")),
                &via,
            );
            if let Some(dir) = self.resolver.change_dir(&change) {
                if let Ok(text) = fs::read_to_string(dir.join("design.md")) {
                    for decision in decisions::parse_design(&text) {
                        self.push(
                            Section::Decisions,
                            format!("dec:{change}/{}", decision.slug),
                            Origin::Derived(format!("decision of `chg:{change}`")),
                            &via,
                        );
                    }
                }
            }
        }

        // Related concepts.
        if depth == 0 {
            return;
        }
        for id in related {
            if !visited.insert(id.clone()) {
                continue;
            }
            if let Some(next) = self.concepts.iter().find(|c| c.expected_id() == id) {
                let next_via = Some(via.clone().map_or(id.clone(), |v| format!("{v} > {id}")));
                self.concept(next, next_via, depth - 1, visited);
            }
        }
    }

    /// `change name -> first touched spec ID` for every change whose delta
    /// specs (added, modified or removed) contain one of `spec_ids`.
    fn changes_touching(&self, spec_ids: &BTreeSet<String>) -> BTreeMap<String, String> {
        let mut touching = BTreeMap::new();
        let changes = self.resolver.root().join("openspec/changes");
        let mut dirs = subdirs(&changes);
        dirs.extend(subdirs(&changes.join("archive")));
        for dir in dirs {
            let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if name == "archive" {
                continue;
            }
            for capability_dir in subdirs(&dir.join("specs")) {
                let spec = capability_dir.join("spec.md");
                let Ok(text) = fs::read_to_string(&spec) else {
                    continue;
                };
                let capability = capability_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let (kept, removed) = parse_spec_sections(&capability, &spec, &text);
                if let Some(hit) = kept
                    .iter()
                    .chain(&removed)
                    .find(|e| spec_ids.contains(&e.id))
                {
                    touching
                        .entry(name.clone())
                        .or_insert_with(|| hit.id.clone());
                }
            }
        }
        touching
    }
}

/// The section of a list field (`chg:` items of `decided_in` go to changes).
fn section_of(field: &str) -> Option<Section> {
    Some(match field {
        "specified_by" => Section::Specs,
        "defined_by" | "produced_by" | "consumed_by" => Section::Code,
        "documented_in" => Section::Docs,
        "fixtures_in" => Section::Fixtures,
        "decided_in" => Section::Decisions,
        "related" => Section::Related,
        _ => return None,
    })
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    dirs.sort();
    dirs
}

/// Human-readable report: sections, then the files to look at.
pub fn render(impact: &Impact, root: &Path) -> String {
    let relative = |file: &Path| {
        file.strip_prefix(root)
            .unwrap_or(file)
            .display()
            .to_string()
    };
    let mut out = String::new();
    let title = impact
        .title
        .as_deref()
        .map(|t| format!(": {t}"))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "{}{title} ({})",
        impact.concept,
        relative(&impact.file)
    );

    let mut sections: BTreeMap<Section, Vec<&Entry>> = BTreeMap::new();
    for entry in &impact.entries {
        sections.entry(entry.section).or_default().push(entry);
    }
    for (section, entries) in sections {
        let _ = writeln!(out, "\n{} ({})", section.title(), entries.len());
        let width = entries
            .iter()
            .map(|e| e.reference.len())
            .max()
            .unwrap_or(0)
            .min(64);
        for entry in entries {
            let location = entry.location.as_ref().map_or_else(
                || "-".to_string(),
                |l| {
                    let file = relative(&l.file);
                    if l.line > 0 {
                        format!("{file}:{}", l.line)
                    } else {
                        file
                    }
                },
            );
            let mut notes = Vec::new();
            if let Origin::Derived(how) = &entry.origin {
                notes.push(format!("derived: {how}"));
            }
            if let Some(via) = &entry.via {
                notes.push(format!("via {via}"));
            }
            let notes = if notes.is_empty() {
                String::new()
            } else {
                format!("  ({})", notes.join("; "))
            };
            let _ = writeln!(out, "  {:width$}  {location}{notes}", entry.reference);
        }
    }

    let files = impact.files(root);
    let _ = writeln!(out, "\nFiles ({})", files.len());
    for file in files {
        let _ = writeln!(out, "  {}", file.display());
    }
    let _ = writeln!(
        out,
        "\nNot included: callers and other users of the code items above; use a code graph for those."
    );
    out
}
