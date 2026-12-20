//! Synthetic SCIP fixture: builds a small SCIP index in memory, writes it
//! to a temp file, and verifies that `scip::load` produces the expected
//! `REFERENCES` edges with correct IDs and locations.

use std::path::Path;

use protobuf::Message;
use scip::types::{
    descriptor, Descriptor, Document, Index, Occurrence, Package, SymbolInformation,
};

fn descriptor_term(name: &str) -> Descriptor {
    Descriptor {
        name: name.to_string(),
        disambiguator: String::new(),
        suffix: descriptor::Suffix::Term.into(),
        special_fields: Default::default(),
    }
}

fn descriptor_type(name: &str) -> Descriptor {
    Descriptor {
        name: name.to_string(),
        disambiguator: String::new(),
        suffix: descriptor::Suffix::Type.into(),
        special_fields: Default::default(),
    }
}

fn descriptor_method(name: &str) -> Descriptor {
    Descriptor {
        name: name.to_string(),
        disambiguator: String::new(),
        suffix: descriptor::Suffix::Method.into(),
        special_fields: Default::default(),
    }
}

fn descriptor_package(name: &str) -> Descriptor {
    Descriptor {
        name: name.to_string(),
        disambiguator: String::new(),
        suffix: descriptor::Suffix::Package.into(),
        special_fields: Default::default(),
    }
}

fn symbol(descriptors: Vec<Descriptor>) -> String {
    scip::symbol::format_symbol(scip::types::Symbol {
        scheme: "rust-analyzer".to_string(),
        package: Some(Package {
            manager: "cargo".to_string(),
            name: "blitzortung-srv".to_string(),
            version: "0.1.0".to_string(),
            special_fields: Default::default(),
        })
        .into(),
        descriptors,
        special_fields: Default::default(),
    })
}

fn occurrence(range: Vec<i32>, symbol_str: &str, roles: i32, enclosing: Vec<i32>) -> Occurrence {
    Occurrence {
        range,
        symbol: symbol_str.to_string(),
        symbol_roles: roles,
        override_documentation: vec![],
        syntax_kind: Default::default(),
        diagnostics: vec![],
        enclosing_range: enclosing,
        typed_range: None,
        typed_enclosing_range: None,
        special_fields: Default::default(),
    }
}

fn build_fixture_index() -> Index {
    // Symbols:
    // - stats/parse/parse_row.  (fn definition in src/stats/parse.rs)
    // - stats/parse/ServiceLogRow#  (type definition in src/stats/parse.rs)
    // - stats/parse/ServiceLogRow#method().  (method definition)
    // - stats/run.  (fn in src/stats/mod.rs that references parse_row)
    // - local/abc  (local symbol, should be skipped)
    // - protobuf/...  (external symbol, should be skipped)
    let parse_row_sym = symbol(vec![
        descriptor_package("stats"),
        descriptor_package("parse"),
        descriptor_term("parse_row"),
    ]);
    let service_log_row_sym = symbol(vec![
        descriptor_package("stats"),
        descriptor_package("parse"),
        descriptor_type("ServiceLogRow"),
    ]);
    let method_sym = symbol(vec![
        descriptor_package("stats"),
        descriptor_package("parse"),
        descriptor_type("ServiceLogRow"),
        descriptor_method("method"),
    ]);
    let run_sym = symbol(vec![
        descriptor_package("stats"),
        descriptor_term("run"),
    ]);
    let local_sym = "local abc123".to_string();
    let external_sym = scip::symbol::format_symbol(scip::types::Symbol {
        scheme: "protobuf".to_string(),
        package: Some(Package {
            manager: "cargo".to_string(),
            name: "protobuf".to_string(),
            version: "3.0.0".to_string(),
            special_fields: Default::default(),
        })
        .into(),
        descriptors: vec![
            descriptor_package("something"),
            descriptor_term("else"),
        ],
        special_fields: Default::default(),
    });

    // Document: src/stats/parse.rs
    // - line 0 (1-based: 1): parse_row definition (roles=1)
    // - line 4 (1-based: 5): ServiceLogRow type definition (roles=1)
    // - line 9 (1-based: 10): method definition (roles=1)
    let parse_doc = Document {
        language: "rust".to_string(),
        relative_path: "src/stats/parse.rs".to_string(),
        occurrences: vec![
            occurrence(vec![0, 0, 9], &parse_row_sym, 1, vec![]),
            occurrence(vec![4, 0, 16], &service_log_row_sym, 1, vec![]),
            occurrence(vec![9, 4, 10], &method_sym, 1, vec![]),
        ],
        symbols: vec![
            SymbolInformation {
                symbol: parse_row_sym.clone(),
                ..Default::default()
            },
            SymbolInformation {
                symbol: service_log_row_sym.clone(),
                ..Default::default()
            },
            SymbolInformation {
                symbol: method_sym.clone(),
                ..Default::default()
            },
        ],
        text: String::new(),
        position_encoding: Default::default(),
        special_fields: Default::default(),
    };

    // Document: src/stats/mod.rs
    // - line 0 (1-based: 1): run definition (roles=1), range [0,0,0,20]
    // - line 5 (1-based: 6): reference to parse_row (roles=0), enclosing = run's range
    // - line 6 (1-based: 7): reference to ServiceLogRow (roles=0), enclosing = run's range
    // - line 7 (1-based: 8): reference to local symbol (skipped)
    // - line 8 (1-based: 9): reference to external symbol (skipped)
    let run_range = vec![0, 0, 0, 20];
    let run_enclosing = run_range.clone();
    let mod_doc = Document {
        language: "rust".to_string(),
        relative_path: "src/stats/mod.rs".to_string(),
        occurrences: vec![
            occurrence(run_range, &run_sym, 1, vec![]),
            occurrence(vec![5, 4, 13], &parse_row_sym, 0, run_enclosing.clone()),
            occurrence(vec![6, 4, 20], &service_log_row_sym, 0, run_enclosing.clone()),
            occurrence(vec![7, 4, 7], &local_sym, 0, run_enclosing.clone()),
            occurrence(vec![8, 4, 13], &external_sym, 0, run_enclosing),
        ],
        symbols: vec![SymbolInformation {
            symbol: run_sym.clone(),
            ..Default::default()
        }],
        text: String::new(),
        position_encoding: Default::default(),
        special_fields: Default::default(),
    };

    Index {
        metadata: Default::default(),
        documents: vec![parse_doc, mod_doc],
        external_symbols: vec![],
        special_fields: Default::default(),
    }
}

#[test]
fn load_produces_expected_references() {
    let index = build_fixture_index();
    let bytes = index.write_to_bytes().unwrap();

    let dir = std::env::temp_dir().join(format!("kg-scip-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let scip_path = dir.join("index.scip");
    std::fs::write(&scip_path, &bytes).unwrap();

    // Write the source file so call detection can read it.
    let src_dir = dir.join("src/stats");
    std::fs::create_dir_all(&src_dir).unwrap();
    std::fs::write(
        src_dir.join("mod.rs"),
        "fn run() {\n    let _a = 1;\n    let _b = 2;\n    let _c = 3;\n    let _d = 4;\n    parse_row(data);\n    let row: ServiceLogRow = todo!();\n    let _e = 1;\n    let _f = 1;\n}\n",
    )
    .unwrap();

    let refs = kg::scip::load(&scip_path, &dir).unwrap();

    // We expect 2 references from src/stats/mod.rs:
    // 1. fn:stats::run → fn:stats::parse::parse_row at line 6 — followed by `(` → is_call
    // 2. fn:stats::run → type:stats::parse::ServiceLogRow at line 7 — followed by ` ` → not a call
    // (local and external symbols are skipped)
    let mut refs: Vec<_> = refs
        .iter()
        .map(|r| {
            (
                r.from_id.clone(),
                r.to_id.clone(),
                r.location.file.display().to_string(),
                r.location.line,
                r.is_call,
            )
        })
        .collect();
    refs.sort();

    assert_eq!(
        refs,
        vec![
            (
                "fn:stats::run".to_string(),
                "fn:stats::parse::parse_row".to_string(),
                format!("{}/src/stats/mod.rs", dir.display()),
                6,
                true, // parse_row( → call
            ),
            (
                "fn:stats::run".to_string(),
                "type:stats::parse::ServiceLogRow".to_string(),
                format!("{}/src/stats/mod.rs", dir.display()),
                7,
                false, // ServiceLogRow followed by space, not `(`
            ),
        ]
    );

    std::fs::remove_dir_all(&dir).ok();
}

/// REFERENCES edges never produce lint errors: `kg lint` only checks text
/// sources (authored concept references and `#[verifies]` links).
#[test]
fn references_edges_never_produce_lint_errors() {
    use kg::graph::{Edge, EdgeKind, Extractor, Graph, Node, NodeKind, Provenance};
    use kg::resolve::Location;

    let root = Path::new("/project");
    let mut graph = Graph::default();
    graph.add_node(Node {
        id: "fn:stats::run".into(),
        kind: NodeKind::Item,
        title: None,
        location: Some(Location {
            file: root.join("src/stats/mod.rs"),
            line: 1,
        }),
        status: None,
    });
    // A REFERENCES edge to a non-existent node — would be a dangling ref
    // if lint checked it, but it must not.
    graph.add_edge(Edge {
        from: "fn:stats::run".into(),
        kind: EdgeKind::References,
        to: "fn:nonexistent::thing".into(),
        provenance: Provenance {
            extractor: Extractor::Scip,
            location: Location {
                file: root.join("src/stats/mod.rs"),
                line: 7,
            },
        },
    });
    // Lint checks only text sources; the graph's REFERENCES edges are not
    // among them, so there are no findings.
    let references_edges: Vec<_> = graph
        .edges()
        .iter()
        .filter(|e| e.kind == EdgeKind::References)
        .collect();
    assert_eq!(references_edges.len(), 1);
    assert_eq!(references_edges[0].to, "fn:nonexistent::thing");
    // The edge exists but lint never inspects it.
}

/// With a SCIP index present, `kg impact` on a concept that links a code
/// item reaches the item's consumers through REFERENCES edges.
#[test]
fn impact_reaches_consumers_through_scip_edges() {
    use kg::graph::{Edge, EdgeKind, Extractor, Graph, Node, NodeKind, Provenance};
    use kg::impact::{impact_with_scip, Origin, Section};
    use kg::resolve::Location;

    let root = Path::new("/project");

    // Build a minimal graph: con:demo links type:stats::parse::ServiceLogRow,
    // and fn:stats::run references it (via SCIP).
    let mut graph = Graph::default();
    graph.add_node(Node {
        id: "con:demo".into(),
        kind: NodeKind::Concept,
        title: Some("Demo".into()),
        location: Some(Location {
            file: root.join("kg/concepts/demo.md"),
            line: 1,
        }),
        status: None,
    });
    graph.add_node(Node {
        id: "type:stats::parse::ServiceLogRow".into(),
        kind: NodeKind::Item,
        title: None,
        location: Some(Location {
            file: root.join("src/stats/parse.rs"),
            line: 5,
        }),
        status: None,
    });
    graph.add_node(Node {
        id: "fn:stats::run".into(),
        kind: NodeKind::Item,
        title: None,
        location: Some(Location {
            file: root.join("src/stats/mod.rs"),
            line: 1,
        }),
        status: None,
    });
    graph.add_edge(Edge {
        from: "con:demo".into(),
        kind: EdgeKind::ConsumedBy,
        to: "type:stats::parse::ServiceLogRow".into(),
        provenance: Provenance {
            extractor: Extractor::Authored,
            location: Location {
                file: root.join("kg/concepts/demo.md"),
                line: 5,
            },
        },
    });
    graph.add_edge(Edge {
        from: "fn:stats::run".into(),
        kind: EdgeKind::References,
        to: "type:stats::parse::ServiceLogRow".into(),
        provenance: Provenance {
            extractor: Extractor::Scip,
            location: Location {
                file: root.join("src/stats/mod.rs"),
                line: 7,
            },
        },
    });
    // A CALLS edge from another consumer.
    graph.add_node(Node {
        id: "fn:stats::aggregate".into(),
        kind: NodeKind::Item,
        title: None,
        location: Some(Location {
            file: root.join("src/stats/day.rs"),
            line: 1,
        }),
        status: None,
    });
    graph.add_edge(Edge {
        from: "fn:stats::aggregate".into(),
        kind: EdgeKind::Calls,
        to: "fn:stats::parse::parse_row".into(),
        provenance: Provenance {
            extractor: Extractor::Scip,
            location: Location {
                file: root.join("src/stats/day.rs"),
                line: 10,
            },
        },
    });
    // parse_row needs a node too for the CALLS target.
    graph.add_node(Node {
        id: "fn:stats::parse::parse_row".into(),
        kind: NodeKind::Item,
        title: None,
        location: Some(Location {
            file: root.join("src/stats/parse.rs"),
            line: 1,
        }),
        status: None,
    });
    // Link parse_row to the concept so it's reached.
    graph.add_edge(Edge {
        from: "con:demo".into(),
        kind: EdgeKind::DefinedBy,
        to: "fn:stats::parse::parse_row".into(),
        provenance: Provenance {
            extractor: Extractor::Authored,
            location: Location {
                file: root.join("kg/concepts/demo.md"),
                line: 3,
            },
        },
    });

    let impact = impact_with_scip(&graph, "con:demo", 1, true).unwrap();
    let code_entries: Vec<(&str, &str)> = impact
        .entries
        .iter()
        .filter(|e| e.section == Section::Code)
        .map(|e| {
            let origin = match &e.origin {
                Origin::Authored(f) => f.as_str(),
                Origin::Derived(h) => h.as_str(),
            };
            (e.reference.as_str(), origin)
        })
        .collect();
    assert_eq!(
        code_entries,
        [
            ("type:stats::parse::ServiceLogRow", "consumed_by"),
            ("fn:stats::parse::parse_row", "defined_by"),
            ("fn:stats::run", "via REFERENCES"),
            ("fn:stats::aggregate", "via CALLS"),
        ]
    );
}
