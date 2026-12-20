//! The project knowledge graph: typed nodes and edges with provenance (schema
//! in `doc/planning/knowledge-graph.md`, §3.2 and §3.3).
//!
//! The graph is an in-memory index, built from the project in one pass by
//! [`crate::build`]. Node IDs are the reference syntax of `kg/README.md`
//! (`spec:…`, `con:…`, `fn:…`), plus `cap:<capability>` and
//! `test:<file>::<function>`.
//!
//! Edges may point at an ID that has no node: an authored reference that does
//! not resolve (reported by `kg lint`), a `#[verifies]` ID that names no
//! entry, or a requirement an archived change touched that no longer exists.
//! Nodes and edges keep extraction order, so traversals are deterministic.

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use serde_json::{json, Value};

use crate::resolve::Location;

/// Version of the JSON written by [`Graph::to_json`].
pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NodeKind {
    Capability,
    Requirement,
    Scenario,
    Change,
    Decision,
    Concept,
    Test,
    /// A Rust function, type or constant (`fn:`, `type:`, `const:`).
    Item,
    Binary,
    File,
    Doc,
}

impl NodeKind {
    pub const ALL: [NodeKind; 11] = [
        NodeKind::Capability,
        NodeKind::Requirement,
        NodeKind::Scenario,
        NodeKind::Change,
        NodeKind::Decision,
        NodeKind::Concept,
        NodeKind::Test,
        NodeKind::Item,
        NodeKind::Binary,
        NodeKind::File,
        NodeKind::Doc,
    ];

    /// The kind named `name`, ignoring case (`scenario`, `Scenario`).
    pub fn parse(name: &str) -> Option<NodeKind> {
        NodeKind::ALL
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(name))
    }

    pub fn name(self) -> &'static str {
        match self {
            NodeKind::Capability => "Capability",
            NodeKind::Requirement => "Requirement",
            NodeKind::Scenario => "Scenario",
            NodeKind::Change => "Change",
            NodeKind::Decision => "Decision",
            NodeKind::Concept => "Concept",
            NodeKind::Test => "Test",
            NodeKind::Item => "Item",
            NodeKind::Binary => "Binary",
            NodeKind::File => "File",
            NodeKind::Doc => "Doc",
        }
    }
}

impl fmt::Display for NodeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EdgeKind {
    /// Capability → Requirement.
    HasRequirement,
    /// Requirement → Scenario.
    HasScenario,
    /// Change → Requirement/Scenario its delta specs add or modify.
    Modifies,
    /// Change → Requirement/Scenario its delta specs remove.
    Removes,
    /// Change → Decision in its `design.md`.
    HasDecision,
    /// Test → Requirement/Scenario (`#[verifies]`).
    Verifies,
    /// Concept → Capability (`capability:`).
    Capability,
    // Authored concept links, one per list field of `kg/README.md`.
    SpecifiedBy,
    DefinedBy,
    ProducedBy,
    ConsumedBy,
    DocumentedIn,
    /// A doc section reviewed and found not to document the concept, so
    /// `kg gaps unlisted-doc` stops suggesting it. A dismissal, not a link:
    /// see [`EdgeKind::is_dismissal`].
    NotDocumentedIn,
    FixturesIn,
    DecidedIn,
    Related,
    /// Item → Item, from a SCIP index occurrence (extractor scip).
    References,
    /// Item → Item, from a SCIP occurrence that is a call site (extractor scip).
    Calls,
}

impl EdgeKind {
    pub fn name(self) -> &'static str {
        match self {
            EdgeKind::HasRequirement => "HAS_REQUIREMENT",
            EdgeKind::HasScenario => "HAS_SCENARIO",
            EdgeKind::Modifies => "MODIFIES",
            EdgeKind::Removes => "REMOVES",
            EdgeKind::HasDecision => "HAS_DECISION",
            EdgeKind::Verifies => "VERIFIES",
            EdgeKind::Capability => "CAPABILITY",
            EdgeKind::SpecifiedBy => "SPECIFIED_BY",
            EdgeKind::DefinedBy => "DEFINED_BY",
            EdgeKind::ProducedBy => "PRODUCED_BY",
            EdgeKind::ConsumedBy => "CONSUMED_BY",
            EdgeKind::DocumentedIn => "DOCUMENTED_IN",
            EdgeKind::NotDocumentedIn => "NOT_DOCUMENTED_IN",
            EdgeKind::FixturesIn => "FIXTURES_IN",
            EdgeKind::DecidedIn => "DECIDED_IN",
            EdgeKind::Related => "RELATED",
            EdgeKind::References => "REFERENCES",
            EdgeKind::Calls => "CALLS",
        }
    }

    /// The edge kind of a concept list field (`specified_by`, …).
    pub fn of_field(field: &str) -> Option<EdgeKind> {
        Some(match field {
            "specified_by" => EdgeKind::SpecifiedBy,
            "defined_by" => EdgeKind::DefinedBy,
            "produced_by" => EdgeKind::ProducedBy,
            "consumed_by" => EdgeKind::ConsumedBy,
            "documented_in" => EdgeKind::DocumentedIn,
            "not_documented_in" => EdgeKind::NotDocumentedIn,
            "fixtures_in" => EdgeKind::FixturesIn,
            "decided_in" => EdgeKind::DecidedIn,
            "related" => EdgeKind::Related,
            _ => return None,
        })
    }

    /// The concept field an authored edge comes from (inverse of
    /// [`EdgeKind::of_field`]).
    pub fn field(self) -> Option<&'static str> {
        Some(match self {
            EdgeKind::SpecifiedBy => "specified_by",
            EdgeKind::DefinedBy => "defined_by",
            EdgeKind::ProducedBy => "produced_by",
            EdgeKind::ConsumedBy => "consumed_by",
            EdgeKind::DocumentedIn => "documented_in",
            EdgeKind::NotDocumentedIn => "not_documented_in",
            EdgeKind::FixturesIn => "fixtures_in",
            EdgeKind::DecidedIn => "decided_in",
            EdgeKind::Related => "related",
            EdgeKind::Capability => "capability",
            _ => return None,
        })
    }

    /// Whether the edge records that its target does *not* belong to the
    /// concept (`not_documented_in`). Queries that follow a concept's links
    /// (`kg impact`, `kg trace`, `stale-concept`) skip these edges; `kg lint`
    /// still resolves them and `kg node` shows them.
    pub fn is_dismissal(self) -> bool {
        self == EdgeKind::NotDocumentedIn
    }
}

impl fmt::Display for EdgeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Which extractor produced an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extractor {
    /// Heading structure of `openspec/specs/` and change delta specs.
    OpenSpec,
    /// Decisions in a change's `design.md`.
    Design,
    /// `#[verifies]` attributes in Rust sources.
    Verifies,
    /// Front matter of `kg/concepts/` (authored).
    Authored,
    /// rust-analyzer SCIP index (`target/kg/index.scip`).
    Scip,
}

impl Extractor {
    pub fn name(self) -> &'static str {
        match self {
            Extractor::OpenSpec => "openspec",
            Extractor::Design => "design",
            Extractor::Verifies => "verifies",
            Extractor::Authored => "authored",
            Extractor::Scip => "scip",
        }
    }
}

/// Where an edge was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    pub extractor: Extractor,
    pub location: Location,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub title: Option<String>,
    pub location: Option<Location>,
    /// `active` or `archived` for a Change; `None` otherwise.
    pub status: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub from: String,
    pub kind: EdgeKind,
    pub to: String,
    pub provenance: Provenance,
}

#[derive(Debug, Default)]
pub struct Graph {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    index: HashMap<String, usize>,
    /// Node ID → indices into `edges`, in insertion order.
    outgoing: HashMap<String, Vec<usize>>,
    /// Target ID → indices into `edges`, in insertion order.
    incoming: HashMap<String, Vec<usize>>,
}

impl Graph {
    /// Adds `node` unless a node with its ID exists; returns whether it was
    /// added (the first definition wins).
    pub fn add_node(&mut self, node: Node) -> bool {
        if self.index.contains_key(&node.id) {
            return false;
        }
        self.index.insert(node.id.clone(), self.nodes.len());
        self.nodes.push(node);
        true
    }

    pub fn add_edge(&mut self, edge: Edge) {
        let index = self.edges.len();
        self.outgoing
            .entry(edge.from.clone())
            .or_default()
            .push(index);
        self.incoming
            .entry(edge.to.clone())
            .or_default()
            .push(index);
        self.edges.push(edge);
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn edges(&self) -> &[Edge] {
        &self.edges
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.index.get(id).map(|&i| &self.nodes[i])
    }

    pub fn contains(&self, id: &str) -> bool {
        self.index.contains_key(id)
    }

    /// Nodes of `kind`, in insertion order.
    pub fn nodes_of(&self, kind: NodeKind) -> impl Iterator<Item = &Node> {
        self.nodes.iter().filter(move |n| n.kind == kind)
    }

    /// Edges leaving `id`, in insertion order.
    pub fn outgoing(&self, id: &str) -> impl Iterator<Item = &Edge> {
        self.outgoing
            .get(id)
            .into_iter()
            .flatten()
            .map(|&i| &self.edges[i])
    }

    /// Edges of `kind` leaving `id`, in insertion order.
    pub fn outgoing_of(&self, id: &str, kind: EdgeKind) -> impl Iterator<Item = &Edge> {
        self.outgoing(id).filter(move |e| e.kind == kind)
    }

    /// Edges pointing at `id` (which need not be a node), in insertion order.
    pub fn incoming(&self, id: &str) -> impl Iterator<Item = &Edge> {
        self.incoming
            .get(id)
            .into_iter()
            .flatten()
            .map(|&i| &self.edges[i])
    }

    /// Edges of `kind` pointing at `id`, in insertion order.
    pub fn incoming_of(&self, id: &str, kind: EdgeKind) -> impl Iterator<Item = &Edge> {
        self.incoming(id).filter(move |e| e.kind == kind)
    }

    /// The graph as JSON, with paths relative to `root`:
    ///
    /// ```json
    /// { "format": 1,
    ///   "nodes": [{ "id": "spec:…", "kind": "Scenario", "title": "…", "file": "…", "line": 9 }],
    ///   "edges": [{ "from": "…", "kind": "HAS_SCENARIO", "to": "…",
    ///               "extractor": "openspec", "file": "…", "line": 9 }] }
    /// ```
    ///
    /// See [`node_json`] and [`edge_json`] for the objects.
    pub fn to_json(&self, root: &Path) -> Value {
        let nodes: Vec<Value> = self.nodes.iter().map(|n| node_json(n, root)).collect();
        let edges: Vec<Value> = self.edges.iter().map(|e| edge_json(e, root)).collect();
        json!({ "format": FORMAT_VERSION, "nodes": nodes, "edges": edges })
    }

    /// `N nodes (k Kind, …), M edges (k KIND, …)`, kinds in schema order.
    pub fn summary(&self) -> String {
        let mut nodes: Vec<(NodeKind, usize)> = Vec::new();
        for node in &self.nodes {
            match nodes.iter_mut().find(|(k, _)| *k == node.kind) {
                Some((_, n)) => *n += 1,
                None => nodes.push((node.kind, 1)),
            }
        }
        nodes.sort();
        let mut edges: Vec<(EdgeKind, usize)> = Vec::new();
        for edge in &self.edges {
            match edges.iter_mut().find(|(k, _)| *k == edge.kind) {
                Some((_, n)) => *n += 1,
                None => edges.push((edge.kind, 1)),
            }
        }
        edges.sort();
        let list = |items: Vec<String>| items.join(", ");
        format!(
            "{} nodes ({}), {} edges ({})",
            self.nodes.len(),
            list(nodes.iter().map(|(k, n)| format!("{n} {k}")).collect()),
            self.edges.len(),
            list(edges.iter().map(|(k, n)| format!("{n} {k}")).collect()),
        )
    }
}

/// `location.file` relative to `root`.
pub fn relative_file(location: &Location, root: &Path) -> String {
    location
        .file
        .strip_prefix(root)
        .unwrap_or(&location.file)
        .display()
        .to_string()
}

/// `file:line` relative to `root`, or just `file` when the line is unknown.
pub fn render_location(location: &Location, root: &Path) -> String {
    let file = relative_file(location, root);
    if location.line > 0 {
        format!("{file}:{}", location.line)
    } else {
        file
    }
}

/// A node as JSON: `id`, `kind`, and when known `title`, `status`, `file`
/// and `line` (`line` is omitted when only the file is known).
pub fn node_json(node: &Node, root: &Path) -> Value {
    let mut value = json!({ "id": node.id, "kind": node.kind.name() });
    if let Some(title) = &node.title {
        value["title"] = json!(title);
    }
    if let Some(status) = node.status {
        value["status"] = json!(status);
    }
    if let Some(location) = &node.location {
        value["file"] = json!(relative_file(location, root));
        if location.line > 0 {
            value["line"] = json!(location.line);
        }
    }
    value
}

/// An edge as JSON: `from`, `kind`, `to`, and its provenance (`extractor`,
/// `file`, `line`).
pub fn edge_json(edge: &Edge, root: &Path) -> Value {
    let location = &edge.provenance.location;
    let mut value = json!({
        "from": edge.from,
        "kind": edge.kind.name(),
        "to": edge.to,
        "extractor": edge.provenance.extractor.name(),
        "file": relative_file(location, root),
    });
    if location.line > 0 {
        value["line"] = json!(location.line);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn node(id: &str, kind: NodeKind) -> Node {
        Node {
            id: id.into(),
            kind,
            title: None,
            location: None,
            status: None,
        }
    }

    fn edge(from: &str, kind: EdgeKind, to: &str) -> Edge {
        Edge {
            from: from.into(),
            kind,
            to: to.into(),
            provenance: Provenance {
                extractor: Extractor::OpenSpec,
                location: Location {
                    file: PathBuf::from("/root/openspec/specs/demo/spec.md"),
                    line: 3,
                },
            },
        }
    }

    #[test]
    fn first_node_definition_wins() {
        let mut graph = Graph::default();
        assert!(graph.add_node(node("cap:demo", NodeKind::Capability)));
        assert!(!graph.add_node(node("cap:demo", NodeKind::Concept)));
        assert_eq!(graph.nodes().len(), 1);
        assert_eq!(graph.node("cap:demo").unwrap().kind, NodeKind::Capability);
        assert!(graph.node("cap:missing").is_none());
    }

    #[test]
    fn outgoing_edges_keep_insertion_order_and_may_dangle() {
        let mut graph = Graph::default();
        graph.add_node(node("cap:demo", NodeKind::Capability));
        graph.add_edge(edge("cap:demo", EdgeKind::HasRequirement, "spec:demo/b"));
        graph.add_edge(edge("cap:demo", EdgeKind::HasRequirement, "spec:demo/a"));
        graph.add_edge(edge("spec:demo/a", EdgeKind::HasScenario, "spec:demo/s"));
        let targets: Vec<&str> = graph
            .outgoing_of("cap:demo", EdgeKind::HasRequirement)
            .map(|e| e.to.as_str())
            .collect();
        assert_eq!(targets, ["spec:demo/b", "spec:demo/a"]);
        assert_eq!(
            graph.outgoing_of("cap:demo", EdgeKind::HasScenario).count(),
            0
        );
        assert!(!graph.contains("spec:demo/a"));
        assert_eq!(graph.outgoing("spec:demo/a").count(), 1);
        let sources: Vec<&str> = graph
            .incoming("spec:demo/a")
            .map(|e| e.from.as_str())
            .collect();
        assert_eq!(sources, ["cap:demo"]);
        assert_eq!(
            graph
                .incoming_of("spec:demo/s", EdgeKind::HasScenario)
                .count(),
            1
        );
        assert_eq!(graph.incoming("cap:demo").count(), 0);
    }

    #[test]
    fn kinds_parse_ignoring_case() {
        assert_eq!(NodeKind::parse("scenario"), Some(NodeKind::Scenario));
        assert_eq!(NodeKind::parse("Item"), Some(NodeKind::Item));
        assert_eq!(NodeKind::parse("module"), None);
        for kind in NodeKind::ALL {
            assert_eq!(NodeKind::parse(kind.name()), Some(kind));
        }
    }

    #[test]
    fn field_names_round_trip() {
        for field in [
            "specified_by",
            "defined_by",
            "produced_by",
            "consumed_by",
            "documented_in",
            "not_documented_in",
            "fixtures_in",
            "decided_in",
            "related",
        ] {
            assert_eq!(
                EdgeKind::of_field(field).and_then(EdgeKind::field),
                Some(field)
            );
        }
        assert_eq!(EdgeKind::of_field("title"), None);
        assert_eq!(EdgeKind::Verifies.field(), None);
        assert!(EdgeKind::NotDocumentedIn.is_dismissal());
        assert!(!EdgeKind::DocumentedIn.is_dismissal());
    }

    #[test]
    fn json_uses_relative_paths_and_omits_unknowns() {
        let mut graph = Graph::default();
        graph.add_node(Node {
            id: "spec:demo/a".into(),
            kind: NodeKind::Requirement,
            title: Some("A".into()),
            location: Some(Location {
                file: PathBuf::from("/root/openspec/specs/demo/spec.md"),
                line: 3,
            }),
            status: None,
        });
        graph.add_node(node("bin:tool", NodeKind::Binary));
        graph.add_edge(edge("cap:demo", EdgeKind::HasRequirement, "spec:demo/a"));
        assert_eq!(
            graph.to_json(Path::new("/root")),
            json!({
                "format": 1,
                "nodes": [
                    { "id": "spec:demo/a", "kind": "Requirement", "title": "A",
                      "file": "openspec/specs/demo/spec.md", "line": 3 },
                    { "id": "bin:tool", "kind": "Binary" },
                ],
                "edges": [
                    { "from": "cap:demo", "kind": "HAS_REQUIREMENT", "to": "spec:demo/a",
                      "extractor": "openspec", "file": "openspec/specs/demo/spec.md", "line": 3 },
                ],
            })
        );
        assert_eq!(
            graph.summary(),
            "2 nodes (1 Requirement, 1 Binary), 1 edges (1 HAS_REQUIREMENT)"
        );
    }
}
