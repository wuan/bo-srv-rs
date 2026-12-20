//! Builds the [`Graph`] from the project: one extractor per source.
//!
//! | extractor | source | nodes | edges |
//! | --- | --- | --- | --- |
//! | OpenSpec | `openspec/specs/`, active-change delta specs | Capability, Requirement, Scenario | `HAS_REQUIREMENT`, `HAS_SCENARIO` |
//! | OpenSpec | `openspec/changes/` and its archive | Change (status `active` or `archived`) | `MODIFIES`, `REMOVES` |
//! | Design | each change's `design.md` | Decision | `HAS_DECISION` |
//! | Verifies | `#[verifies]` in the scanned sources | Test | `VERIFIES` |
//! | Authored | `kg/concepts/` | Concept, plus every resolving target (Item, Binary, File, Doc) | `CAPABILITY`, the link fields |

use std::fs;
use std::path::{Path, PathBuf};

use spec_model::{parse_spec_sections, slugify, Kind, SpecIndex};

use crate::concepts::{Concept, Value};
use crate::decisions;
use crate::graph::{Edge, EdgeKind, Extractor, Graph, Node, NodeKind, Provenance};
use crate::links::Link;
use crate::resolve::{self, Location, Resolver};
use crate::scip;

/// Builds the graph. `concepts` are the parsed concept files; `resolver`
/// must know their IDs. When `target/kg/index.scip` exists under the root,
/// its `REFERENCES` edges are added too.
pub fn build(resolver: &Resolver, links: &[Link], concepts: &[Concept]) -> Graph {
    let mut graph = Graph::default();
    specs(&mut graph, resolver.root(), resolver.specs());
    changes(&mut graph, resolver);
    tests(&mut graph, resolver.root(), links);
    for concept in concepts {
        concept_node(&mut graph, concept);
    }
    for concept in concepts {
        concept_edges(&mut graph, resolver, concept);
    }
    scip_edges(&mut graph, resolver);
    graph
}

/// Adds `REFERENCES` edges from `target/kg/index.scip` when it exists,
/// creating `Item` nodes for targets that have none yet.
fn scip_edges(graph: &mut Graph, resolver: &Resolver) {
    let root = resolver.root();
    let index_path = root.join("target/kg/index.scip");
    if !index_path.is_file() {
        return;
    }
    let Ok(references) = scip::load(&index_path, root) else {
        return;
    };
    for reference in references {
        // Ensure the target node exists.
        if !graph.contains(&reference.to_id) {
            if let Some(location) = resolver.locate(&reference.to_id) {
                graph.add_node(Node {
                    id: reference.to_id.clone(),
                    kind: NodeKind::Item,
                    title: None,
                    location: Some(location),
                    status: None,
                });
            }
        }
        // Ensure the source node exists.
        if !graph.contains(&reference.from_id) {
            if let Some(location) = resolver.locate(&reference.from_id) {
                graph.add_node(Node {
                    id: reference.from_id.clone(),
                    kind: NodeKind::Item,
                    title: None,
                    location: Some(location),
                    status: None,
                });
            }
        }
        let kind = if reference.is_call {
            EdgeKind::Calls
        } else {
            EdgeKind::References
        };
        graph.add_edge(Edge {
            from: reference.from_id,
            kind,
            to: reference.to_id,
            provenance: Provenance {
                extractor: Extractor::Scip,
                location: reference.location,
            },
        });
    }
}

fn at(file: &Path, line: usize) -> Location {
    Location {
        file: file.to_path_buf(),
        line,
    }
}

fn provenance(extractor: Extractor, file: &Path, line: usize) -> Provenance {
    Provenance {
        extractor,
        location: at(file, line),
    }
}

/// Capabilities, requirements and scenarios. When an ID is defined both in a
/// main spec and in an active change, the node takes the change's title and
/// location (as [`SpecIndex::resolve`] does); structure edges are added once.
fn specs(graph: &mut Graph, root: &Path, specs: &SpecIndex) {
    for entry in specs.entries() {
        let capability = format!("cap:{}", entry.capability);
        if !graph.contains(&capability) {
            let main = root
                .join("openspec/specs")
                .join(&entry.capability)
                .join("spec.md");
            graph.add_node(Node {
                id: capability.clone(),
                kind: NodeKind::Capability,
                title: None,
                location: main.is_file().then(|| at(&main, 0)),
                status: None,
            });
        }
        let id = format!("spec:{}", entry.id);
        if graph.contains(&id) {
            continue;
        }
        let resolved = specs.resolve(&entry.id).unwrap_or(entry);
        let kind = match entry.kind {
            Kind::Requirement => NodeKind::Requirement,
            Kind::Scenario => NodeKind::Scenario,
        };
        graph.add_node(Node {
            id: id.clone(),
            kind,
            title: Some(resolved.title.clone()),
            location: Some(at(&resolved.source, resolved.line)),
            status: None,
        });
        let (from, edge_kind) = match entry.kind {
            Kind::Requirement => (capability, EdgeKind::HasRequirement),
            Kind::Scenario if !entry.requirement.is_empty() => (
                format!("spec:{}/{}", entry.capability, slugify(&entry.requirement)),
                EdgeKind::HasScenario,
            ),
            Kind::Scenario => continue,
        };
        graph.add_edge(Edge {
            from,
            kind: edge_kind,
            to: id,
            provenance: provenance(Extractor::OpenSpec, &entry.source, entry.line),
        });
    }
}

/// Active and archived changes, the entries their delta specs touch, and
/// their decisions. An active change shadows an archived one of the same
/// name.
fn changes(graph: &mut Graph, resolver: &Resolver) {
    let changes = resolver.root().join("openspec/changes");
    let active = subdirs(&changes).into_iter().map(|d| (d, "active"));
    let archived = subdirs(&changes.join("archive"))
        .into_iter()
        .map(|d| (d, "archived"));
    for (dir, status) in active.chain(archived) {
        let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if name == "archive" {
            continue;
        }
        let id = format!("chg:{name}");
        let proposal = dir.join("proposal.md");
        let location = if proposal.is_file() {
            at(&proposal, 0)
        } else {
            at(&dir, 0)
        };
        if !graph.add_node(Node {
            id: id.clone(),
            kind: NodeKind::Change,
            title: None,
            location: Some(location),
            status: Some(status),
        }) {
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
            let touched = kept
                .iter()
                .map(|e| (e, EdgeKind::Modifies))
                .chain(removed.iter().map(|e| (e, EdgeKind::Removes)));
            for (entry, kind) in touched {
                graph.add_edge(Edge {
                    from: id.clone(),
                    kind,
                    to: format!("spec:{}", entry.id),
                    provenance: provenance(Extractor::OpenSpec, &spec, entry.line),
                });
            }
        }

        let design = dir.join("design.md");
        let Ok(text) = fs::read_to_string(&design) else {
            continue;
        };
        for decision in decisions::parse_design(&text) {
            let decision_id = format!("dec:{name}/{}", decision.slug);
            graph.add_node(Node {
                id: decision_id.clone(),
                kind: NodeKind::Decision,
                title: Some(decision.title.clone()),
                location: Some(at(&design, decision.line)),
                status: None,
            });
            graph.add_edge(Edge {
                from: id.clone(),
                kind: EdgeKind::HasDecision,
                to: decision_id,
                provenance: provenance(Extractor::Design, &design, decision.line),
            });
        }
    }
}

/// One node per function with `#[verifies]`, ID `test:<file>::<function>`
/// (the file relative to the root, the function with its module path inside
/// the file).
fn tests(graph: &mut Graph, root: &Path, links: &[Link]) {
    for link in links {
        let file = link.file.strip_prefix(root).unwrap_or(&link.file);
        let id = format!("test:{}::{}", file.display(), link.function);
        graph.add_node(Node {
            id: id.clone(),
            kind: NodeKind::Test,
            title: Some(link.function.clone()),
            location: Some(at(&link.file, link.line)),
            status: None,
        });
        for target in &link.ids {
            graph.add_edge(Edge {
                from: id.clone(),
                kind: EdgeKind::Verifies,
                to: format!("spec:{target}"),
                provenance: provenance(Extractor::Verifies, &link.file, link.line),
            });
        }
    }
}

fn concept_node(graph: &mut Graph, concept: &Concept) {
    graph.add_node(Node {
        id: concept.expected_id(),
        kind: NodeKind::Concept,
        title: concept.scalar("title").map(str::to_string),
        location: Some(at(&concept.file, 1)),
        status: None,
    });
}

/// The authored links of one concept, in file order. Targets that resolve
/// but have no node yet (code items, binaries, files, docs) get one; broken
/// references stay dangling. Fields outside the format are skipped.
fn concept_edges(graph: &mut Graph, resolver: &Resolver, concept: &Concept) {
    let id = concept.expected_id();
    for field in &concept.fields {
        let (kind, targets): (EdgeKind, Vec<(String, usize)>) =
            match (&field.value, field.key.as_str()) {
                (Value::Scalar(name), "capability") => (
                    EdgeKind::Capability,
                    vec![(format!("cap:{name}"), field.line)],
                ),
                (Value::List(items), key) => match EdgeKind::of_field(key) {
                    Some(kind) => (
                        kind,
                        items.iter().map(|i| (i.text.clone(), i.line)).collect(),
                    ),
                    None => continue,
                },
                _ => continue,
            };
        for (target, line) in targets {
            if !graph.contains(&target) {
                if let (Some(node_kind), Some(location)) =
                    (target_kind(&target), resolver.locate(&target))
                {
                    graph.add_node(Node {
                        id: target.clone(),
                        kind: node_kind,
                        title: None,
                        location: Some(location),
                        status: None,
                    });
                }
            }
            graph.add_edge(Edge {
                from: id.clone(),
                kind,
                to: target,
                provenance: provenance(Extractor::Authored, &concept.file, line),
            });
        }
    }
}

/// The node kind of a reference that only authored links introduce. Spec
/// entries, concepts, changes and decisions have nodes from their own
/// extractors, so a missing one is a broken reference.
fn target_kind(reference: &str) -> Option<NodeKind> {
    Some(match resolve::kind(reference)? {
        "fn" | "type" | "const" => NodeKind::Item,
        "bin" => NodeKind::Binary,
        "file" => NodeKind::File,
        "doc" => NodeKind::Doc,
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
