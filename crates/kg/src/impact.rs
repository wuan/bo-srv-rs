//! `kg impact`: everything a change to a concept touches.
//!
//! Starting from a concept node of the [`Graph`], the impact combines its
//! authored links with links derived from the project:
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
use std::path::{Path, PathBuf};

use crate::graph::{Edge, EdgeKind, Graph, Node, NodeKind};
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
    /// Whether a SCIP index was loaded (controls the "Not included" footer).
    pub scip_loaded: bool,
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
pub fn impact(graph: &Graph, id: &str, depth: usize) -> Result<Impact, String> {
    impact_with_scip(graph, id, depth, false)
}

/// Like [`impact`], with `scip_loaded` indicating whether a SCIP index was
/// loaded (so incoming `REFERENCES` edges are meaningful).
pub fn impact_with_scip(
    graph: &Graph,
    id: &str,
    depth: usize,
    scip_loaded: bool,
) -> Result<Impact, String> {
    let concept = find(graph, id)?;
    let mut builder = Builder {
        root: id.to_string(),
        graph,
        entries: Vec::new(),
        seen: BTreeSet::new(),
        scip_loaded,
    };
    let mut visited = BTreeSet::from([id.to_string()]);
    builder.concept(id, None, depth, &mut visited);
    Ok(Impact {
        concept: id.to_string(),
        title: concept.title.clone(),
        file: concept
            .location
            .as_ref()
            .map(|l| l.file.clone())
            .unwrap_or_default(),
        entries: builder.entries,
        scip_loaded,
    })
}

/// The concepts that list `target` (a reference, or a project path) or a
/// reference located in the same file.
pub fn concepts_referencing(graph: &Graph, resolver: &Resolver, target: &str) -> Vec<String> {
    let target_file = if crate::resolve::kind(target).is_some() {
        resolver.locate(target).map(|l| l.file)
    } else {
        Some(resolver.root().join(target))
    };
    graph
        .nodes_of(NodeKind::Concept)
        .filter(|concept| {
            graph
                .outgoing(&concept.id)
                .filter(|edge| edge.kind != EdgeKind::Capability && !edge.kind.is_dismissal())
                .any(|edge| {
                    edge.to == target
                        || target_file.as_ref().is_some_and(|file| {
                            graph
                                .node(&edge.to)
                                .and_then(|n| n.location.as_ref())
                                .is_some_and(|l| &l.file == file)
                        })
                })
        })
        .map(|concept| concept.id.clone())
        .collect()
}

fn find<'g>(graph: &'g Graph, id: &str) -> Result<&'g Node, String> {
    graph
        .node(id)
        .filter(|n| n.kind == NodeKind::Concept)
        .ok_or_else(|| {
            let known: Vec<&str> = graph
                .nodes_of(NodeKind::Concept)
                .map(|n| n.id.as_str())
                .collect();
            format!("no concept `{id}`; known: {}", known.join(", "))
        })
}

struct Builder<'g> {
    /// The concept whose impact is computed.
    root: String,
    graph: &'g Graph,
    entries: Vec<Entry>,
    /// `(section, reference)` already listed, so derived entries do not
    /// repeat authored ones.
    seen: BTreeSet<(Section, String)>,
    /// Whether a SCIP index was loaded.
    scip_loaded: bool,
}

impl Builder<'_> {
    fn push(&mut self, section: Section, reference: String, origin: Origin, via: &Option<String>) {
        let location = self.graph.node(&reference).and_then(|n| n.location.clone());
        self.push_at(section, reference, location, origin, via);
    }

    fn push_at(
        &mut self,
        section: Section,
        reference: String,
        location: Option<Location>,
        origin: Origin,
        via: &Option<String>,
    ) {
        if !self.seen.insert((section, reference.clone())) {
            return;
        }
        self.entries.push(Entry {
            section,
            reference,
            location,
            origin,
            via: via.clone(),
        });
    }

    fn concept(
        &mut self,
        id: &str,
        via: Option<String>,
        depth: usize,
        visited: &mut BTreeSet<String>,
    ) {
        let graph = self.graph;

        // Authored links.
        let mut related = Vec::new();
        for edge in graph.outgoing(id) {
            let (Some(section), Some(field)) = (section_of(edge.kind), edge.kind.field()) else {
                continue;
            };
            let section = if edge.to.starts_with("chg:") {
                Section::Changes
            } else {
                section
            };
            if section == Section::Related {
                if edge.to == self.root {
                    continue; // a related concept pointing back at the target
                }
                related.push(edge.to.clone());
            }
            self.push(
                section,
                edge.to.clone(),
                Origin::Authored(field.to_string()),
                &via,
            );
        }

        // Requirements: authored, plus all of the capability.
        let mut spec_ids: BTreeSet<String> = graph
            .outgoing_of(id, EdgeKind::SpecifiedBy)
            .filter_map(|edge| edge.to.strip_prefix("spec:"))
            .map(str::to_string)
            .collect();
        for capability in graph.outgoing_of(id, EdgeKind::Capability) {
            let name = capability.to.strip_prefix("cap:").unwrap_or(&capability.to);
            for requirement in graph.outgoing_of(&capability.to, EdgeKind::HasRequirement) {
                if let Some(spec) = requirement.to.strip_prefix("spec:") {
                    spec_ids.insert(spec.to_string());
                }
                self.push(
                    Section::Specs,
                    requirement.to.clone(),
                    Origin::Derived(format!("capability `{name}`")),
                    &via,
                );
            }
        }
        for spec in spec_ids.clone() {
            let requirement = format!("spec:{spec}");
            if !graph
                .node(&requirement)
                .is_some_and(|n| n.kind == NodeKind::Requirement)
            {
                continue;
            }
            for scenario in graph.outgoing_of(&requirement, EdgeKind::HasScenario) {
                if let Some(id) = scenario.to.strip_prefix("spec:") {
                    spec_ids.insert(id.to_string());
                }
                self.push(
                    Section::Specs,
                    scenario.to.clone(),
                    Origin::Derived(format!("scenario of `{requirement}`")),
                    &via,
                );
            }
        }
        let touches = |edge: &Edge| {
            edge.to
                .strip_prefix("spec:")
                .is_some_and(|id| spec_ids.contains(id))
        };

        // Tests linking any of them.
        for test in graph.nodes_of(NodeKind::Test) {
            let matched: Vec<&Edge> = graph
                .outgoing_of(&test.id, EdgeKind::Verifies)
                .filter(|e| touches(e))
                .collect();
            if let Some(first) = matched.first() {
                let more = if matched.len() > 1 {
                    format!(" (+{} more)", matched.len() - 1)
                } else {
                    String::new()
                };
                let first = first.to.strip_prefix("spec:").unwrap_or(&first.to);
                self.push_at(
                    Section::Tests,
                    format!("test {}", test.title.as_deref().unwrap_or(&test.id)),
                    test.location.clone(),
                    Origin::Derived(format!("#[verifies(\"{first}\")]{more}")),
                    &via,
                );
            }
        }

        // Changes whose delta specs touch them, and their decisions.
        let mut changes: Vec<&Node> = graph.nodes_of(NodeKind::Change).collect();
        changes.sort_by(|a, b| a.id.cmp(&b.id));
        for change in changes {
            let Some(hit) = graph
                .outgoing(&change.id)
                .filter(|e| matches!(e.kind, EdgeKind::Modifies | EdgeKind::Removes))
                .find(|e| touches(e))
            else {
                continue;
            };
            self.push(
                Section::Changes,
                change.id.clone(),
                Origin::Derived(format!("delta spec touches `{}`", hit.to)),
                &via,
            );
            for decision in graph.outgoing_of(&change.id, EdgeKind::HasDecision) {
                self.push(
                    Section::Decisions,
                    decision.to.clone(),
                    Origin::Derived(format!("decision of `{}`", change.id)),
                    &via,
                );
            }
        }

        // Incoming SCIP edges (REFERENCES and CALLS): for every code item
        // reached so far, add its consumers found via the code graph.
        if self.scip_loaded {
            let code_refs: Vec<String> = self
                .entries
                .iter()
                .filter(|e| e.section == Section::Code)
                .map(|e| e.reference.clone())
                .collect();
            for item in code_refs {
                for edge in graph.incoming(&item) {
                    if !matches!(edge.kind, EdgeKind::References | EdgeKind::Calls) {
                        continue;
                    }
                    let label = if edge.kind == EdgeKind::Calls {
                        "via CALLS"
                    } else {
                        "via REFERENCES"
                    };
                    self.push(
                        Section::Code,
                        edge.from.clone(),
                        Origin::Derived(label.to_string()),
                        &via,
                    );
                }
            }
        }

        // Related concepts.
        if depth == 0 {
            return;
        }
        for next in related {
            if !visited.insert(next.clone()) {
                continue;
            }
            if graph
                .node(&next)
                .is_some_and(|n| n.kind == NodeKind::Concept)
            {
                let next_via = Some(
                    via.clone()
                        .map_or(next.clone(), |v| format!("{v} > {next}")),
                );
                self.concept(&next, next_via, depth - 1, visited);
            }
        }
    }
}

/// The section of an authored edge (`chg:` targets of `decided_in` go to
/// changes); `None` for derived edges and `capability`.
fn section_of(kind: EdgeKind) -> Option<Section> {
    Some(match kind {
        EdgeKind::SpecifiedBy => Section::Specs,
        EdgeKind::DefinedBy | EdgeKind::ProducedBy | EdgeKind::ConsumedBy => Section::Code,
        EdgeKind::DocumentedIn => Section::Docs,
        EdgeKind::FixturesIn => Section::Fixtures,
        EdgeKind::DecidedIn => Section::Decisions,
        EdgeKind::Related => Section::Related,
        _ => return None,
    })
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
    if !impact.scip_loaded {
        let _ = writeln!(
            out,
            "\nNot included: callers and other users of the code items above; use a code graph for those."
        );
    }
    out
}

/// The impact as JSON, with paths relative to `root`: the concept, every
/// entry (`section`, `reference`, `file`/`line` when located, `authored`
/// field or `derived` explanation, `via`), and the files to look at.
pub fn impact_json(impact: &Impact, root: &Path) -> serde_json::Value {
    use serde_json::json;
    let entries: Vec<serde_json::Value> = impact
        .entries
        .iter()
        .map(|entry| {
            let mut value = json!({
                "section": format!("{:?}", entry.section).to_lowercase(),
                "reference": entry.reference,
            });
            if let Some(location) = &entry.location {
                value["file"] = json!(crate::graph::relative_file(location, root));
                if location.line > 0 {
                    value["line"] = json!(location.line);
                }
            }
            match &entry.origin {
                Origin::Authored(field) => value["authored"] = json!(field),
                Origin::Derived(how) => value["derived"] = json!(how),
            }
            if let Some(via) = &entry.via {
                value["via"] = json!(via);
            }
            value
        })
        .collect();
    let files: Vec<String> = impact
        .files(root)
        .iter()
        .map(|f| f.display().to_string())
        .collect();
    let mut value = json!({
        "concept": impact.concept,
        "file": impact.file.strip_prefix(root).unwrap_or(&impact.file).display().to_string(),
        "entries": entries,
        "files": files,
    });
    if let Some(title) = &impact.title {
        value["title"] = json!(title);
    }
    value
}
