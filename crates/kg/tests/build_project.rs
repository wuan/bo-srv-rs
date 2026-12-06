//! `kg build` end to end on `tests/fixtures/project`.

use std::path::{Path, PathBuf};

use kg::graph::{EdgeKind, Extractor, Graph, NodeKind};
use kg::BuildOptions;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/project")
}

fn graph() -> Graph {
    kg::run_build(&BuildOptions {
        root: fixture(),
        scan: vec!["src".into()],
    })
    .unwrap()
}

/// `(kind, to)` of the edges leaving `id`.
fn outgoing(graph: &Graph, id: &str) -> Vec<(EdgeKind, String)> {
    graph.outgoing(id).map(|e| (e.kind, e.to.clone())).collect()
}

fn kind(graph: &Graph, id: &str) -> Option<NodeKind> {
    graph.node(id).map(|n| n.kind)
}

#[test]
fn extracts_spec_structure() {
    let graph = graph();
    assert_eq!(kind(&graph, "cap:demo"), Some(NodeKind::Capability));
    assert_eq!(
        outgoing(&graph, "cap:demo"),
        [(EdgeKind::HasRequirement, "spec:demo/things-merge".into())]
    );
    assert_eq!(
        outgoing(&graph, "spec:demo/things-merge"),
        [(
            EdgeKind::HasScenario,
            "spec:demo/two-things-become-one".into()
        )]
    );
    let scenario = graph.node("spec:demo/two-things-become-one").unwrap();
    assert_eq!(scenario.kind, NodeKind::Scenario);
    assert_eq!(scenario.title.as_deref(), Some("Two things become one"));
    assert_eq!(scenario.location.as_ref().unwrap().line, 9);
}

#[test]
fn extracts_changes_with_delta_edges_and_decisions() {
    let graph = graph();
    assert_eq!(kind(&graph, "chg:active-change"), Some(NodeKind::Change));
    assert!(outgoing(&graph, "chg:active-change").is_empty());
    assert_eq!(
        outgoing(&graph, "chg:2026-01-01-add-things"),
        [
            (EdgeKind::Modifies, "spec:demo/things-merge".into()),
            (
                EdgeKind::HasDecision,
                "dec:2026-01-01-add-things/no-undo-support".into()
            ),
            (
                EdgeKind::HasDecision,
                "dec:2026-01-01-add-things/things-merge-eagerly".into()
            ),
        ]
    );
    let decision = graph
        .node("dec:2026-01-01-add-things/things-merge-eagerly")
        .unwrap();
    assert_eq!(decision.title.as_deref(), Some("Things merge eagerly"));
    assert_eq!(decision.location.as_ref().unwrap().line, 11);
}

#[test]
fn extracts_tests_from_verifies_attributes() {
    let graph = graph();
    let id = "test:src/things.rs::tests::merges";
    let test = graph.node(id).unwrap();
    assert_eq!(test.kind, NodeKind::Test);
    assert_eq!(test.location.as_ref().unwrap().line, 27);
    let edges: Vec<_> = graph.outgoing(id).collect();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].kind, EdgeKind::Verifies);
    assert_eq!(edges[0].to, "spec:demo/two-things-become-one");
    assert_eq!(edges[0].provenance.extractor, Extractor::Verifies);
}

#[test]
fn extracts_authored_concept_links_with_their_targets() {
    let graph = graph();
    assert_eq!(
        graph.node("con:demo").unwrap().title.as_deref(),
        Some("Demo")
    );
    assert_eq!(
        outgoing(&graph, "con:demo"),
        [
            (EdgeKind::Capability, "cap:demo".into()),
            (EdgeKind::SpecifiedBy, "spec:demo/things-merge".into()),
            (EdgeKind::DefinedBy, "fn:things::build".into()),
            (EdgeKind::ProducedBy, "type:things::Thing".into()),
            (EdgeKind::ProducedBy, "bin:demo-tool".into()),
            (EdgeKind::DocumentedIn, "doc:README.md#file-format".into()),
            (EdgeKind::FixturesIn, "file:src/things.rs".into()),
            (
                EdgeKind::DecidedIn,
                "dec:2026-01-01-add-things/things-merge-eagerly".into()
            ),
            (EdgeKind::Related, "con:other".into()),
        ]
    );
    for (id, expected) in [
        ("fn:things::build", NodeKind::Item),
        ("type:things::Thing", NodeKind::Item),
        ("bin:demo-tool", NodeKind::Binary),
        ("doc:README.md#file-format", NodeKind::Doc),
        ("file:src/things.rs", NodeKind::File),
    ] {
        assert_eq!(kind(&graph, id), Some(expected), "{id}");
    }
    let edge = graph.outgoing("con:demo").nth(1).unwrap();
    assert_eq!(edge.provenance.extractor, Extractor::Authored);
    assert_eq!(edge.provenance.location.line, 7); // the `- spec:…` item
}

#[test]
fn broken_references_stay_dangling_and_unparsable_concepts_are_left_out() {
    let graph = graph();
    // `broken.md` declares `con:wrong-name`; its node uses the file name.
    let edges = outgoing(&graph, "con:broken");
    for dangling in [
        "cap:nowhere",
        "spec:demo/things-merg",
        "fn:things::missing",
        "doc:README.md#missing",
    ] {
        assert!(edges.iter().any(|(_, to)| to == dangling), "{dangling}");
        assert!(!graph.contains(dangling), "{dangling}");
    }
    // Fields outside the format (`links_to`) and scalar `related` are skipped.
    assert!(edges.iter().all(|(kind, _)| *kind != EdgeKind::Related));
    assert!(!graph.contains("con:unparsable"));
}

#[test]
fn json_export_is_project_relative() {
    let graph = graph();
    let json = graph.to_json(&fixture());
    assert_eq!(json["format"], 1);
    let node = json["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "test:src/things.rs::tests::merges")
        .unwrap();
    assert_eq!(node["file"], "src/things.rs");
    assert_eq!(node["line"], 27);
    assert_eq!(json["edges"].as_array().unwrap().len(), graph.edges().len());
}
