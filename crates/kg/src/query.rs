//! Read-only queries over the [`Graph`]: `kg node`, `kg trace`, `kg gaps`
//! and `kg search`. Each returns a structured result with a compact text
//! rendering (IDs plus `file:line`, so an agent can jump straight to a read)
//! and a JSON one.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::{json, Value};

use crate::graph::{
    edge_json, node_json, render_location, Edge, EdgeKind, Extractor, Graph, Node, NodeKind,
};
use crate::resolve::Location;

fn location(node: Option<&Node>, root: &Path) -> String {
    node.and_then(|n| n.location.as_ref())
        .map_or_else(|| "-".to_string(), |l| render_location(l, root))
}

/// `no node `id``, plus up to five search hits as suggestions.
fn not_found(graph: &Graph, id: &str) -> String {
    let hits = search(graph, id, &[], 5);
    if hits.nodes.is_empty() {
        format!("no node `{id}` (try `kg search`)")
    } else {
        let ids: Vec<&str> = hits.nodes.iter().map(|n| n.id.as_str()).collect();
        format!("no node `{id}`; did you mean: {}", ids.join(", "))
    }
}

// ---------------------------------------------------------------- kg node

/// A node with its direct edges.
#[derive(Debug)]
pub struct NodeView<'g> {
    pub node: &'g Node,
    pub outgoing: Vec<&'g Edge>,
    pub incoming: Vec<&'g Edge>,
}

pub fn node<'g>(graph: &'g Graph, id: &str) -> Result<NodeView<'g>, String> {
    let node = graph.node(id).ok_or_else(|| not_found(graph, id))?;
    Ok(NodeView {
        node,
        outgoing: graph.outgoing(id).collect(),
        incoming: graph.incoming(id).collect(),
    })
}

fn header(node: &Node, root: &Path) -> String {
    let mut line = format!("{}  {}", node.id, node.kind);
    if let Some(status) = node.status {
        let _ = write!(line, " ({status})");
    }
    if let Some(location) = &node.location {
        let _ = write!(line, "  {}", render_location(location, root));
    }
    if let Some(title) = &node.title {
        let _ = write!(line, "\n  {title}");
    }
    line
}

pub fn render_node(view: &NodeView, graph: &Graph, root: &Path) -> String {
    let mut out = header(view.node, root);
    out.push('\n');
    let sections = [
        ("Outgoing", &view.outgoing, true),
        ("Incoming", &view.incoming, false),
    ];
    for (title, edges, outgoing) in sections {
        let _ = writeln!(out, "\n{title} ({})", edges.len());
        let other = |e: &Edge| {
            if outgoing {
                e.to.clone()
            } else {
                e.from.clone()
            }
        };
        let kind_width = edges.iter().map(|e| e.kind.name().len()).max().unwrap_or(0);
        let id_width = edges
            .iter()
            .map(|e| other(e).len())
            .max()
            .unwrap_or(0)
            .min(64);
        for edge in edges.iter() {
            let id = other(edge);
            let at = match graph.node(&id) {
                Some(node) => location(Some(node), root),
                None => "(no node)".to_string(),
            };
            let _ = writeln!(
                out,
                "  {:kind_width$}  {id:id_width$}  {at}  [{} {}]",
                edge.kind.name(),
                edge.provenance.extractor.name(),
                render_location(&edge.provenance.location, root),
            );
        }
    }
    out
}

pub fn node_view_json(view: &NodeView, root: &Path) -> Value {
    let edges =
        |edges: &[&Edge]| -> Vec<Value> { edges.iter().map(|e| edge_json(e, root)).collect() };
    json!({
        "node": node_json(view.node, root),
        "outgoing": edges(&view.outgoing),
        "incoming": edges(&view.incoming),
    })
}

// ---------------------------------------------------------------- kg trace

/// The chain from requirements to scenarios to tests, with the changes that
/// touched them and the concepts (and their code) that specify them.
#[derive(Debug)]
pub struct Trace<'g> {
    pub start: &'g Node,
    pub requirements: Vec<RequirementTrace<'g>>,
    /// Every concept named by a requirement, once, with its code links.
    pub concepts: Vec<ConceptTrace<'g>>,
}

#[derive(Debug)]
pub struct RequirementTrace<'g> {
    pub requirement: &'g Node,
    /// Tests verifying the requirement itself.
    pub tests: Vec<&'g Node>,
    /// The scenarios in scope, each with its tests.
    pub scenarios: Vec<(&'g Node, Vec<&'g Node>)>,
    /// Changes whose delta specs touch the requirement or its scenarios.
    pub changes: Vec<(&'g Node, EdgeKind)>,
    /// `(concept ID, how it reaches the requirement)`.
    pub concepts: Vec<(String, EdgeKind)>,
}

#[derive(Debug)]
pub struct ConceptTrace<'g> {
    pub concept: &'g Node,
    /// `DEFINED_BY` / `PRODUCED_BY` / `CONSUMED_BY` edges, with the target
    /// node if it exists.
    pub code: Vec<(&'g Edge, Option<&'g Node>)>,
}

/// Which scenarios of a requirement are in scope: all, or a subset.
#[derive(Debug, Clone)]
enum Scope {
    All,
    Only(BTreeSet<String>),
}

/// Traces `id`: a capability (all its requirements), a requirement, a
/// scenario (its requirement, only that scenario), a test (what it
/// verifies), a concept (what specifies it), or anything a concept links to
/// (code item, binary, file, doc, change), through those concepts.
pub fn trace<'g>(graph: &'g Graph, id: &str) -> Result<Trace<'g>, String> {
    let start = graph.node(id).ok_or_else(|| not_found(graph, id))?;
    let mut scopes: Vec<(String, Scope)> = Vec::new();
    match start.kind {
        NodeKind::Capability => {
            for edge in graph.outgoing_of(id, EdgeKind::HasRequirement) {
                add_scope(&mut scopes, &edge.to, Scope::All);
            }
        }
        NodeKind::Requirement => add_scope(&mut scopes, id, Scope::All),
        NodeKind::Scenario => scope_spec(graph, &mut scopes, id),
        NodeKind::Test => {
            for edge in graph.outgoing_of(id, EdgeKind::Verifies) {
                scope_spec(graph, &mut scopes, &edge.to);
            }
        }
        NodeKind::Concept => scope_concept(graph, &mut scopes, id),
        NodeKind::Decision => {
            return Err(format!(
                "`{id}` is a Decision; trace starts at a capability, requirement, scenario, test, concept or something a concept links to (try `kg node {id}`)"
            ))
        }
        // Code, binaries, files, docs and changes: through the concepts that
        // link to them.
        _ => {
            let concepts: Vec<&str> = graph
                .incoming(id)
                .filter(|e| !e.kind.is_dismissal())
                .filter(|e| graph.node(&e.from).is_some_and(|n| n.kind == NodeKind::Concept))
                .map(|e| e.from.as_str())
                .collect();
            if concepts.is_empty() {
                return Err(format!(
                    "no concept links `{id}`, so it reaches no requirement (try `kg node {id}`)"
                ));
            }
            for concept in concepts {
                scope_concept(graph, &mut scopes, concept);
            }
        }
    }

    let mut concept_ids: Vec<String> = Vec::new();
    let requirements: Vec<RequirementTrace> = scopes
        .iter()
        .filter_map(|(req, scope)| {
            let trace = requirement_trace(graph, req, scope)?;
            for (concept, _) in &trace.concepts {
                if !concept_ids.contains(concept) {
                    concept_ids.push(concept.clone());
                }
            }
            Some(trace)
        })
        .collect();
    let concepts = concept_ids
        .iter()
        .filter_map(|id| graph.node(id))
        .map(|concept| ConceptTrace {
            concept,
            code: graph
                .outgoing(&concept.id)
                .filter(|e| {
                    matches!(
                        e.kind,
                        EdgeKind::DefinedBy | EdgeKind::ProducedBy | EdgeKind::ConsumedBy
                    )
                })
                .map(|e| (e, graph.node(&e.to)))
                .collect(),
        })
        .collect();
    Ok(Trace {
        start,
        requirements,
        concepts,
    })
}

/// The requirements a concept reaches: its `specified_by` requirements (with
/// all their scenarios) and scenarios (with only those), and all
/// requirements of its `capability`.
fn scope_concept(graph: &Graph, scopes: &mut Vec<(String, Scope)>, concept: &str) {
    for edge in graph.outgoing(concept) {
        match edge.kind {
            EdgeKind::SpecifiedBy => match graph.node(&edge.to).map(|n| n.kind) {
                Some(NodeKind::Requirement) => add_scope(scopes, &edge.to, Scope::All),
                _ => scope_spec(graph, scopes, &edge.to),
            },
            EdgeKind::Capability => {
                for req in graph.outgoing_of(&edge.to, EdgeKind::HasRequirement) {
                    add_scope(scopes, &req.to, Scope::All);
                }
            }
            _ => {}
        }
    }
}

/// Adds `requirement` with `scope`, merging with an existing entry (`All`
/// wins, subsets are united).
fn add_scope(scopes: &mut Vec<(String, Scope)>, requirement: &str, scope: Scope) {
    match scopes.iter_mut().find(|(r, _)| r == requirement) {
        None => scopes.push((requirement.to_string(), scope)),
        Some((_, existing)) => {
            let merged = match (&*existing, scope) {
                (Scope::Only(a), Scope::Only(b)) => Scope::Only(a.union(&b).cloned().collect()),
                _ => Scope::All,
            };
            *existing = merged;
        }
    }
}

/// Scopes a spec ID that a test verifies: a
/// scenario brings in its requirement with only that scenario; a
/// requirement brings in itself with its own tests but no scenarios. That
/// keeps a test's trace focused on what it verifies.
fn scope_spec(graph: &Graph, scopes: &mut Vec<(String, Scope)>, id: &str) {
    match graph.node(id).map(|n| n.kind) {
        Some(NodeKind::Requirement) => add_scope(scopes, id, Scope::Only(BTreeSet::new())),
        Some(NodeKind::Scenario) => {
            if let Some(parent) = graph.incoming_of(id, EdgeKind::HasScenario).next() {
                add_scope(
                    scopes,
                    &parent.from,
                    Scope::Only(BTreeSet::from([id.to_string()])),
                );
            }
        }
        _ => {}
    }
}

fn requirement_trace<'g>(
    graph: &'g Graph,
    id: &str,
    scope: &Scope,
) -> Option<RequirementTrace<'g>> {
    let requirement = graph.node(id).filter(|n| n.kind == NodeKind::Requirement)?;
    let tests_of = |spec: &str| -> Vec<&'g Node> {
        let mut tests: Vec<&Node> = Vec::new();
        for edge in graph.incoming_of(spec, EdgeKind::Verifies) {
            if let Some(test) = graph.node(&edge.from) {
                if !tests.iter().any(|t| t.id == test.id) {
                    tests.push(test);
                }
            }
        }
        tests
    };
    let all_scenarios: Vec<&Node> = graph
        .outgoing_of(id, EdgeKind::HasScenario)
        .filter_map(|e| graph.node(&e.to))
        .collect();
    let scenarios: Vec<(&Node, Vec<&Node>)> = all_scenarios
        .iter()
        .filter(|s| match scope {
            Scope::All => true,
            Scope::Only(ids) => ids.contains(&s.id),
        })
        .map(|s| (*s, tests_of(&s.id)))
        .collect();

    // Changes touching the requirement or a shown scenario, by change ID.
    let mut changes: Vec<(&Node, EdgeKind)> = Vec::new();
    let touched = std::iter::once(id).chain(scenarios.iter().map(|(s, _)| s.id.as_str()));
    for spec in touched {
        for edge in graph.incoming(spec) {
            if !matches!(edge.kind, EdgeKind::Modifies | EdgeKind::Removes) {
                continue;
            }
            if let Some(change) = graph.node(&edge.from) {
                if !changes.iter().any(|(c, _)| c.id == change.id) {
                    changes.push((change, edge.kind));
                }
            }
        }
    }
    changes.sort_by(|a, b| a.0.id.cmp(&b.0.id));

    // Concepts specifying the requirement or any of its scenarios, or
    // covering its capability.
    let mut concepts: Vec<(String, EdgeKind)> = Vec::new();
    let mut add = |concept: &str, kind: EdgeKind| {
        if !concepts.iter().any(|(c, _)| c == concept) {
            concepts.push((concept.to_string(), kind));
        }
    };
    let specs = std::iter::once(id).chain(all_scenarios.iter().map(|s| s.id.as_str()));
    for spec in specs {
        for edge in graph.incoming_of(spec, EdgeKind::SpecifiedBy) {
            add(&edge.from, EdgeKind::SpecifiedBy);
        }
    }
    for capability in graph.incoming_of(id, EdgeKind::HasRequirement) {
        for edge in graph.incoming_of(&capability.from, EdgeKind::Capability) {
            add(&edge.from, EdgeKind::Capability);
        }
    }

    Some(RequirementTrace {
        requirement,
        tests: tests_of(id),
        scenarios,
        changes,
        concepts,
    })
}

pub fn render_trace(trace: &Trace, root: &Path) -> String {
    let at = |node: &Node| location(Some(node), root);
    let mut out = format!("trace {} ({})\n", trace.start.id, trace.start.kind);
    if trace.requirements.is_empty() {
        out.push_str(
            "\nNo requirements: nothing specifies it (no `specified_by` or `capability` link).\n",
        );
    }
    for req in &trace.requirements {
        let _ = writeln!(out, "\n{}  {}", req.requirement.id, at(req.requirement));
        for test in &req.tests {
            let _ = writeln!(out, "  test      {}  {}", test.id, at(test));
        }
        for (scenario, tests) in &req.scenarios {
            let _ = writeln!(out, "  scenario  {}  {}", scenario.id, at(scenario));
            if tests.is_empty() {
                out.push_str("    (no test)\n");
            }
            for test in tests {
                let _ = writeln!(out, "    test  {}  {}", test.id, at(test));
            }
        }
        for (change, kind) in &req.changes {
            let status = change.status.map(|s| format!(", {s}")).unwrap_or_default();
            let _ = writeln!(out, "  change    {}  ({}{status})", change.id, kind.name());
        }
        for (concept, kind) in &req.concepts {
            let _ = writeln!(out, "  concept   {concept}  (via {})", kind.name());
        }
    }
    if !trace.concepts.is_empty() {
        out.push_str("\nCode (via concepts)\n");
        for concept in &trace.concepts {
            let _ = writeln!(out, "  {}  {}", concept.concept.id, at(concept.concept));
            if concept.code.is_empty() {
                out.push_str("    (no code links)\n");
            }
            for (edge, node) in &concept.code {
                let _ = writeln!(
                    out,
                    "    {:11}  {}  {}",
                    edge.kind.name(),
                    edge.to,
                    location(*node, root)
                );
            }
        }
    }
    out
}

pub fn trace_json(trace: &Trace, root: &Path) -> Value {
    let nodes =
        |nodes: &[&Node]| -> Vec<Value> { nodes.iter().map(|n| node_json(n, root)).collect() };
    let requirements: Vec<Value> = trace
        .requirements
        .iter()
        .map(|req| {
            json!({
                "requirement": node_json(req.requirement, root),
                "tests": nodes(&req.tests),
                "scenarios": req.scenarios.iter().map(|(s, tests)| json!({
                    "scenario": node_json(s, root),
                    "tests": nodes(tests),
                })).collect::<Vec<_>>(),
                "changes": req.changes.iter().map(|(c, kind)| {
                    let mut value = node_json(c, root);
                    value["edge"] = json!(kind.name());
                    value
                }).collect::<Vec<_>>(),
                "concepts": req.concepts.iter().map(|(c, kind)| json!({
                    "id": c, "edge": kind.name(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let concepts: Vec<Value> = trace
        .concepts
        .iter()
        .map(|c| {
            json!({
                "concept": node_json(c.concept, root),
                "code": c.code.iter().map(|(edge, node)| match node {
                    Some(node) => {
                        let mut value = node_json(node, root);
                        value["edge"] = json!(edge.kind.name());
                        value
                    }
                    None => json!({ "id": edge.to, "edge": edge.kind.name() }),
                }).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "start": node_json(trace.start, root),
        "requirements": requirements,
        "concepts": concepts,
    })
}

// ---------------------------------------------------------------- kg gaps

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GapKind {
    /// A scenario no `#[verifies]` test links.
    Untested,
    /// An authored or `#[verifies]` reference whose target has no node.
    Dangling,
    /// A doc section that may belong in a concept's `documented_in`
    /// (a heuristic, see [`crate::doc_sections`]).
    UnlistedDoc,
}

impl GapKind {
    pub const ALL: [GapKind; 3] = [GapKind::Untested, GapKind::Dangling, GapKind::UnlistedDoc];

    pub fn name(self) -> &'static str {
        match self {
            GapKind::Untested => "untested",
            GapKind::Dangling => "dangling",
            GapKind::UnlistedDoc => "unlisted-doc",
        }
    }

    pub fn parse(name: &str) -> Option<GapKind> {
        GapKind::ALL.into_iter().find(|k| k.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    pub kind: GapKind,
    /// The untested scenario, or the dangling target.
    pub id: String,
    pub location: Option<Location>,
    pub message: String,
}

/// Gaps of the given kinds (all when `kinds` is empty): untested, dangling,
/// then unlisted doc sections, whose Markdown files are read from `root`.
///
/// Scenarios that an active change removes (directly or with their
/// requirement) need no test. Delta edges of changes are not checked for
/// dangling targets: archived changes legitimately name requirements that
/// were renamed or removed since.
pub fn gaps(graph: &Graph, root: &Path, kinds: &[GapKind]) -> Vec<Gap> {
    let wanted = |kind| kinds.is_empty() || kinds.contains(&kind);
    let mut gaps = Vec::new();
    if wanted(GapKind::Untested) {
        let removed_by_active_change = |id: &str| {
            graph.incoming_of(id, EdgeKind::Removes).any(|e| {
                graph
                    .node(&e.from)
                    .is_some_and(|c| c.status == Some("active"))
            })
        };
        for scenario in graph.nodes_of(NodeKind::Scenario) {
            if graph
                .incoming_of(&scenario.id, EdgeKind::Verifies)
                .next()
                .is_some()
            {
                continue;
            }
            let requirement = graph
                .incoming_of(&scenario.id, EdgeKind::HasScenario)
                .next()
                .map(|e| e.from.as_str());
            if removed_by_active_change(&scenario.id)
                || requirement.is_some_and(removed_by_active_change)
            {
                continue;
            }
            let slug = scenario.id.strip_prefix("spec:").unwrap_or(&scenario.id);
            gaps.push(Gap {
                kind: GapKind::Untested,
                id: scenario.id.clone(),
                location: scenario.location.clone(),
                message: format!(
                    "no test; add #[verifies(\"{slug}\")] to the test that verifies it"
                ),
            });
        }
    }
    if wanted(GapKind::Dangling) {
        for edge in graph.edges() {
            if !matches!(
                edge.provenance.extractor,
                Extractor::Authored | Extractor::Verifies
            ) || graph.contains(&edge.to)
            {
                continue;
            }
            gaps.push(Gap {
                kind: GapKind::Dangling,
                id: edge.to.clone(),
                location: Some(edge.provenance.location.clone()),
                message: format!("`{}` {} a missing node", edge.from, edge.kind.name()),
            });
        }
    }
    if wanted(GapKind::UnlistedDoc) {
        let files = crate::doc_sections::cited_files(graph, root);
        for suggestion in crate::doc_sections::suggest(graph, &files) {
            let shared: Vec<String> = suggestion.shared.iter().map(|t| format!("`{t}`")).collect();
            gaps.push(Gap {
                kind: GapKind::UnlistedDoc,
                id: suggestion.reference,
                location: Some(Location {
                    file: root.join(&suggestion.file),
                    line: suggestion.line,
                }),
                message: format!(
                    "maybe documents `{}`: shares {} with its documented_in sections",
                    suggestion.concept,
                    shared.join(", ")
                ),
            });
        }
    }
    gaps
}

pub fn render_gaps(gaps: &[Gap], root: &Path) -> String {
    let mut out = String::new();
    for gap in gaps {
        let at = gap
            .location
            .as_ref()
            .map_or_else(|| "-".to_string(), |l| render_location(l, root));
        let _ = writeln!(
            out,
            "{at}: {}: {}: {}",
            gap.kind.name(),
            gap.id,
            gap.message
        );
    }
    let count = |kind| gaps.iter().filter(|g| g.kind == kind).count();
    let _ = writeln!(
        out,
        "kg gaps: {} untested scenarios, {} dangling references, {} doc sections concepts may be missing",
        count(GapKind::Untested),
        count(GapKind::Dangling),
        count(GapKind::UnlistedDoc)
    );
    out
}

pub fn gaps_json(gaps: &[Gap], root: &Path) -> Value {
    Value::Array(
        gaps.iter()
            .map(|gap| {
                let mut value = json!({
                    "kind": gap.kind.name(),
                    "id": gap.id,
                    "message": gap.message,
                });
                if let Some(location) = &gap.location {
                    value["file"] = json!(crate::graph::relative_file(location, root));
                    if location.line > 0 {
                        value["line"] = json!(location.line);
                    }
                }
                value
            })
            .collect(),
    )
}

// ---------------------------------------------------------------- kg search

#[derive(Debug)]
pub struct SearchResult<'g> {
    /// The best matches, at most the limit.
    pub nodes: Vec<&'g Node>,
    /// All matches.
    pub total: usize,
}

/// Nodes whose ID or title contains every whitespace-separated term of
/// `text` (ignoring case), restricted to `kinds` unless empty. Exact IDs
/// rank first, then IDs without their prefix, then ID matches, then title
/// matches; ties keep graph order. An empty `text` matches every node of
/// the kinds.
pub fn search<'g>(
    graph: &'g Graph,
    text: &str,
    kinds: &[NodeKind],
    limit: usize,
) -> SearchResult<'g> {
    let needle = text.trim().to_lowercase();
    let terms: Vec<&str> = needle.split_whitespace().collect();
    let mut hits: Vec<(u8, &Node)> = graph
        .nodes()
        .iter()
        .filter(|n| kinds.is_empty() || kinds.contains(&n.kind))
        .filter_map(|node| {
            let id = node.id.to_lowercase();
            let bare = id.split_once(':').map_or(id.as_str(), |(_, rest)| rest);
            let title = node.title.as_deref().unwrap_or("").to_lowercase();
            let rank = if id == needle {
                0
            } else if bare == needle {
                1
            } else if terms.iter().all(|t| id.contains(t)) {
                2
            } else if terms.iter().all(|t| id.contains(t) || title.contains(t)) {
                3
            } else {
                return None;
            };
            Some((rank, node))
        })
        .collect();
    hits.sort_by_key(|(rank, _)| *rank);
    let total = hits.len();
    SearchResult {
        nodes: hits.into_iter().take(limit).map(|(_, n)| n).collect(),
        total,
    }
}

pub fn render_search(result: &SearchResult, root: &Path) -> String {
    let mut out = String::new();
    let width = result
        .nodes
        .iter()
        .map(|n| n.id.len())
        .max()
        .unwrap_or(0)
        .min(64);
    for node in &result.nodes {
        let title = node
            .title
            .as_deref()
            .map(|t| format!("  {t}"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "{:width$}  {:11}  {}{title}",
            node.id,
            node.kind.name(),
            location(Some(node), root),
        );
    }
    match result.total {
        0 => out.push_str("no nodes match\n"),
        total if total > result.nodes.len() => {
            let _ = writeln!(
                out,
                "… {} more of {total}; narrow the search, add --kind or raise --limit",
                total - result.nodes.len()
            );
        }
        _ => {}
    }
    out
}

pub fn search_json(result: &SearchResult, root: &Path) -> Value {
    json!({
        "total": result.total,
        "nodes": result.nodes.iter().map(|n| node_json(n, root)).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Provenance;
    use std::path::PathBuf;

    fn add_node(graph: &mut Graph, id: &str, kind: NodeKind, status: Option<&'static str>) {
        graph.add_node(Node {
            id: id.into(),
            kind,
            title: None,
            location: None,
            status,
        });
    }

    fn add_edge(graph: &mut Graph, from: &str, kind: EdgeKind, to: &str, extractor: Extractor) {
        graph.add_edge(Edge {
            from: from.into(),
            kind,
            to: to.into(),
            provenance: Provenance {
                extractor,
                location: Location {
                    file: PathBuf::from("x"),
                    line: 1,
                },
            },
        });
    }

    /// Requirements `a` (scenarios `a1`, `a2`) and `b` (scenario `b1`);
    /// only `a1` is tested. An active change removes `b`, an archived one
    /// names a requirement that no longer exists.
    fn graph() -> Graph {
        use EdgeKind::*;
        use NodeKind::*;
        let mut g = Graph::default();
        add_node(&mut g, "spec:c/a", Requirement, None);
        add_node(&mut g, "spec:c/a1", Scenario, None);
        add_node(&mut g, "spec:c/a2", Scenario, None);
        add_node(&mut g, "spec:c/b", Requirement, None);
        add_node(&mut g, "spec:c/b1", Scenario, None);
        add_node(&mut g, "test:t.rs::t", Test, None);
        add_node(&mut g, "chg:active", Change, Some("active"));
        add_node(&mut g, "chg:old", Change, Some("archived"));
        add_edge(
            &mut g,
            "spec:c/a",
            HasScenario,
            "spec:c/a1",
            Extractor::OpenSpec,
        );
        add_edge(
            &mut g,
            "spec:c/a",
            HasScenario,
            "spec:c/a2",
            Extractor::OpenSpec,
        );
        add_edge(
            &mut g,
            "spec:c/b",
            HasScenario,
            "spec:c/b1",
            Extractor::OpenSpec,
        );
        add_edge(
            &mut g,
            "test:t.rs::t",
            Verifies,
            "spec:c/a1",
            Extractor::Verifies,
        );
        add_edge(
            &mut g,
            "test:t.rs::t",
            Verifies,
            "spec:c/gone",
            Extractor::Verifies,
        );
        add_edge(
            &mut g,
            "chg:active",
            Removes,
            "spec:c/b",
            Extractor::OpenSpec,
        );
        add_edge(
            &mut g,
            "chg:old",
            Modifies,
            "spec:c/renamed",
            Extractor::OpenSpec,
        );
        g
    }

    fn found(gaps: &[Gap]) -> Vec<(GapKind, &str)> {
        gaps.iter().map(|g| (g.kind, g.id.as_str())).collect()
    }

    #[test]
    fn untested_skips_scenarios_an_active_change_removes() {
        let graph = graph();
        assert_eq!(
            found(&gaps(&graph, Path::new("."), &[GapKind::Untested])),
            [(GapKind::Untested, "spec:c/a2")]
        );
        assert_eq!(
            gaps(&graph, Path::new("."), &[GapKind::Untested])[0].message,
            "no test; add #[verifies(\"c/a2\")] to the test that verifies it"
        );

        // An archived change removing it does not count.
        let mut graph = graph;
        add_edge(
            &mut graph,
            "chg:old",
            EdgeKind::Removes,
            "spec:c/a2",
            Extractor::OpenSpec,
        );
        assert_eq!(
            found(&gaps(&graph, Path::new("."), &[GapKind::Untested])).len(),
            1
        );
        // An active one does, also for the scenario alone.
        add_edge(
            &mut graph,
            "chg:active",
            EdgeKind::Removes,
            "spec:c/a2",
            Extractor::OpenSpec,
        );
        assert!(gaps(&graph, Path::new("."), &[GapKind::Untested]).is_empty());
    }

    #[test]
    fn dangling_ignores_change_deltas() {
        let graph = graph();
        assert_eq!(
            found(&gaps(&graph, Path::new("."), &[GapKind::Dangling])),
            [(GapKind::Dangling, "spec:c/gone")]
        );
        assert_eq!(
            found(&gaps(&graph, Path::new("."), &[])),
            [
                (GapKind::Untested, "spec:c/a2"),
                (GapKind::Dangling, "spec:c/gone")
            ]
        );
    }

    #[test]
    fn gap_kinds_parse() {
        assert_eq!(GapKind::parse("untested"), Some(GapKind::Untested));
        assert_eq!(GapKind::parse("dangling"), Some(GapKind::Dangling));
        assert_eq!(GapKind::parse("unlisted-doc"), Some(GapKind::UnlistedDoc));
        assert_eq!(GapKind::parse("other"), None);
    }

    #[test]
    fn test_trace_shows_only_what_it_verifies() {
        let mut graph = graph();
        add_edge(
            &mut graph,
            "test:t.rs::t",
            EdgeKind::Verifies,
            "spec:c/b",
            Extractor::Verifies,
        );
        let trace = trace(&graph, "test:t.rs::t").unwrap();
        let shape: Vec<(&str, Vec<&str>, usize)> = trace
            .requirements
            .iter()
            .map(|r| {
                (
                    r.requirement.id.as_str(),
                    r.scenarios.iter().map(|(s, _)| s.id.as_str()).collect(),
                    r.tests.len(),
                )
            })
            .collect();
        // `a` through scenario `a1` only; `b` directly, without scenarios;
        // the dangling `spec:c/gone` is skipped.
        assert_eq!(
            shape,
            [("spec:c/a", vec!["spec:c/a1"], 0), ("spec:c/b", vec![], 1)]
        );
        // A requirement as the start shows all its scenarios.
        let trace = super::trace(&graph, "spec:c/a").unwrap();
        assert_eq!(trace.requirements[0].scenarios.len(), 2);
    }
}
