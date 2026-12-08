//! `kg node`, `kg trace`, `kg gaps` and `kg search` end to end on
//! `tests/fixtures/project`.

use std::path::{Path, PathBuf};

use kg::graph::{EdgeKind, Graph, NodeKind};
use kg::query::{self, GapKind};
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

const TEST: &str = "test:src/things.rs::tests::merges";
const REQUIREMENT: &str = "spec:demo/things-merge";
const SCENARIO: &str = "spec:demo/two-things-become-one";

#[test]
fn node_shows_both_directions_with_provenance() {
    let graph = graph();
    let view = query::node(&graph, SCENARIO).unwrap();
    assert_eq!(view.node.kind, NodeKind::Scenario);
    assert!(view.outgoing.is_empty());
    let incoming: Vec<(EdgeKind, &str)> = view
        .incoming
        .iter()
        .map(|e| (e.kind, e.from.as_str()))
        .collect();
    assert_eq!(
        incoming,
        [
            (EdgeKind::HasScenario, REQUIREMENT),
            (EdgeKind::Verifies, TEST)
        ]
    );

    let text = query::render_node(&view, &graph, &fixture());
    assert!(
        text.starts_with(&format!(
            "{SCENARIO}  Scenario  openspec/specs/demo/spec.md:9\n  Two things become one\n"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "\n  VERIFIES      {TEST}  src/things.rs:27  [verifies src/things.rs:27]\n"
        )),
        "{text}"
    );

    let json = query::node_view_json(&view, &fixture());
    assert_eq!(json["node"]["id"], SCENARIO);
    assert_eq!(json["incoming"][1]["from"], TEST);
    assert_eq!(json["incoming"][1]["extractor"], "verifies");
}

#[test]
fn node_marks_dangling_targets_and_suggests_ids() {
    let graph = graph();
    let view = query::node(&graph, "con:broken").unwrap();
    let text = query::render_node(&view, &graph, &fixture());
    assert!(text.contains("fn:things::missing"), "{text}");
    assert!(text.contains("(no node)"), "{text}");

    let err = query::node(&graph, "demo").unwrap_err();
    assert!(err.starts_with("no node `demo`; did you mean: "), "{err}");
    assert!(err.contains("con:demo"), "{err}");
    assert_eq!(
        query::node(&graph, "zzz").unwrap_err(),
        "no node `zzz` (try `kg search`)"
    );
}

/// `(requirement, [(scenario, [tests])], [changes], [concepts])`.
type Chain = (String, Vec<(String, Vec<String>)>, Vec<String>, Vec<String>);

/// The [`Chain`]s of a trace.
fn shape(trace: &query::Trace) -> Vec<Chain> {
    trace
        .requirements
        .iter()
        .map(|r| {
            (
                r.requirement.id.clone(),
                r.scenarios
                    .iter()
                    .map(|(s, tests)| (s.id.clone(), tests.iter().map(|t| t.id.clone()).collect()))
                    .collect(),
                r.changes.iter().map(|(c, _)| c.id.clone()).collect(),
                r.concepts.iter().map(|(c, _)| c.clone()).collect(),
            )
        })
        .collect()
}

fn full_chain() -> Vec<Chain> {
    vec![(
        REQUIREMENT.into(),
        vec![(SCENARIO.into(), vec![TEST.into()])],
        vec!["chg:2026-01-01-add-things".into()],
        // `con:broken` names `spec:demo/things-merg`, which does not exist.
        vec!["con:demo".into()],
    )]
}

#[test]
fn trace_reaches_the_same_chain_from_every_start() {
    let graph = graph();
    for start in [
        "cap:demo",
        REQUIREMENT,
        SCENARIO,
        TEST,
        "con:demo",
        // Anything a concept links to goes through that concept.
        "fn:things::build",
        "bin:demo-tool",
    ] {
        let trace = query::trace(&graph, start).unwrap();
        assert_eq!(trace.start.id, start);
        assert_eq!(shape(&trace), full_chain(), "{start}");
    }
}

#[test]
fn trace_lists_concept_code_once() {
    let graph = graph();
    let trace = query::trace(&graph, "cap:demo").unwrap();
    let concepts: Vec<&str> = trace
        .concepts
        .iter()
        .map(|c| c.concept.id.as_str())
        .collect();
    assert_eq!(concepts, ["con:demo"]);
    let code: Vec<(EdgeKind, &str, bool)> = trace.concepts[0]
        .code
        .iter()
        .map(|(e, n)| (e.kind, e.to.as_str(), n.is_some()))
        .collect();
    assert_eq!(
        code,
        [
            (EdgeKind::DefinedBy, "fn:things::build", true),
            (EdgeKind::ProducedBy, "type:things::Thing", true),
            (EdgeKind::ProducedBy, "bin:demo-tool", true),
        ]
    );

    let text = query::render_trace(&trace, &fixture());
    assert!(text.starts_with("trace cap:demo (Capability)\n"), "{text}");
    assert!(
        text.contains(&format!("    test  {TEST}  src/things.rs:27\n")),
        "{text}"
    );
    assert!(
        text.contains("  change    chg:2026-01-01-add-things  (MODIFIES, archived)\n"),
        "{text}"
    );
    assert!(
        text.contains("  concept   con:demo  (via SPECIFIED_BY)\n"),
        "{text}"
    );
    assert!(text.contains("\nCode (via concepts)\n"), "{text}");

    let json = query::trace_json(&trace, &fixture());
    assert_eq!(
        json["requirements"][0]["scenarios"][0]["tests"][0]["id"],
        TEST
    );
    assert_eq!(json["requirements"][0]["changes"][0]["status"], "archived");
    assert_eq!(json["concepts"][0]["code"][0]["edge"], "DEFINED_BY");
}

#[test]
fn trace_rejects_nodes_without_a_path_to_requirements() {
    let graph = graph();
    // Only `con:other` links it, and `con:other` specifies nothing.
    let trace = query::trace(&graph, "file:src/stats/mod.rs").unwrap();
    assert!(trace.requirements.is_empty());
    assert!(query::render_trace(&trace, &fixture()).contains("No requirements"));

    let err = query::trace(&graph, "dec:2026-01-01-add-things/no-undo-support").unwrap_err();
    assert!(err.contains("is a Decision"), "{err}");
    let err = query::trace(&graph, "chg:active-change").unwrap_err();
    assert!(
        err.starts_with("no concept links `chg:active-change`"),
        "{err}"
    );
}

#[test]
fn dismissed_sections_are_shown_but_not_followed() {
    let graph = graph();
    // `con:other` dismisses the section: `kg node` shows that ...
    let view = query::node(&graph, "doc:README.md#get_things").unwrap();
    let incoming: Vec<(EdgeKind, &str)> = view
        .incoming
        .iter()
        .map(|e| (e.kind, e.from.as_str()))
        .collect();
    assert_eq!(incoming, [(EdgeKind::NotDocumentedIn, "con:other")]);
    // ... but `kg trace` does not follow it.
    let err = query::trace(&graph, "doc:README.md#get_things").unwrap_err();
    assert!(
        err.starts_with("no concept links `doc:README.md#get_things`"),
        "{err}"
    );
}

#[test]
fn gaps_list_the_dangling_references_of_the_broken_concept() {
    let graph = graph();
    let gaps = query::gaps(&graph, &fixture(), &[]);
    let found: Vec<(GapKind, &str, usize)> = gaps
        .iter()
        .map(|g| (g.kind, g.id.as_str(), g.location.as_ref().unwrap().line))
        .collect();
    assert_eq!(
        found,
        [
            (GapKind::Dangling, "cap:nowhere", 4),
            (GapKind::Dangling, "spec:demo/things-merg", 6),
            (GapKind::Dangling, "fn:things::missing", 10),
            (GapKind::Dangling, "doc:README.md#missing", 12),
            (GapKind::Dangling, "doc:README.md#missing", 16),
        ]
    );
    assert!(query::gaps(&graph, &fixture(), &[GapKind::Untested]).is_empty());

    let text = query::render_gaps(&gaps, &fixture());
    assert!(
        text.starts_with(
            "kg/concepts/broken.md:4: dangling: cap:nowhere: `con:broken` CAPABILITY a missing node\n"
        ),
        "{text}"
    );
    assert!(text.ends_with("kg gaps: 0 untested scenarios, 5 dangling references, 0 doc sections concepts may be missing\n"));
    assert_eq!(
        query::gaps_json(&gaps, &fixture())[0]["file"],
        "kg/concepts/broken.md"
    );
}

#[test]
fn search_ranks_exact_ids_first_and_filters_kinds() {
    let graph = graph();
    let ids = |text: &str, kinds: &[NodeKind], limit| -> (Vec<String>, usize) {
        let result = query::search(&graph, text, kinds, limit);
        (
            result.nodes.iter().map(|n| n.id.clone()).collect(),
            result.total,
        )
    };
    // Bare ID before other ID matches.
    // Bare IDs (`cap:demo`, `con:demo`) before other ID matches; ties keep
    // graph order.
    let (found, total) = ids("demo", &[], 3);
    assert_eq!(found, ["cap:demo", "con:demo", "spec:demo/things-merge"]);
    assert!(total > 3);
    // Every term must match, in ID or title.
    assert_eq!(ids("two one", &[], 10).0, [SCENARIO]);
    assert_eq!(
        ids("Things merge", &[NodeKind::Decision], 10).0,
        ["dec:2026-01-01-add-things/things-merge-eagerly"]
    );
    // Empty text lists every node of the kinds.
    assert_eq!(
        ids("", &[NodeKind::Concept], 10).0,
        ["con:broken", "con:demo", "con:other"]
    );
    let result = query::search(&graph, "", &[], 2);
    assert_eq!(result.nodes.len(), 2);
    assert_eq!(result.total, graph.nodes().len());
    let text = query::render_search(&result, &fixture());
    assert!(
        text.ends_with(&format!(
            "… {} more of {}; narrow the search, add --kind or raise --limit\n",
            result.total - 2,
            result.total
        )),
        "{text}"
    );
    assert_eq!(
        query::render_search(&query::search(&graph, "zzz", &[], 5), &fixture()),
        "no nodes match\n"
    );
    assert_eq!(
        query::search_json(&result, &fixture())["total"],
        result.total
    );
}

#[test]
fn impact_json_matches_the_impact() {
    let impacts = kg::run_impact(
        &kg::ImpactOptions {
            root: fixture(),
            scan: vec!["src".into()],
            depth: 1,
        },
        "demo",
    )
    .unwrap();
    let json = kg::impact::impact_json(&impacts[0], &fixture());
    assert_eq!(json["concept"], "con:demo");
    assert_eq!(json["title"], "Demo");
    assert_eq!(json["file"], "kg/concepts/demo.md");
    assert_eq!(
        json["entries"].as_array().unwrap().len(),
        impacts[0].entries.len()
    );
    assert_eq!(json["entries"][0]["section"], "specs");
    assert_eq!(json["entries"][0]["authored"], "specified_by");
    assert!(json["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["derived"] == "scenario of `spec:demo/things-merge`" && e["line"] == 9));
    assert_eq!(json["files"].as_array().unwrap().len(), 7);
}
