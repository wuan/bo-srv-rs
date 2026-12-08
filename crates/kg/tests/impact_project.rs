//! `kg impact` end to end on `tests/fixtures/project`.

use std::path::{Path, PathBuf};

use kg::impact::{Impact, Origin, Section};
use kg::ImpactOptions;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/project")
}

fn run(target: &str, depth: usize) -> Result<Vec<Impact>, String> {
    kg::run_impact(
        &ImpactOptions {
            root: fixture(),
            scan: vec!["src".into()],
            depth,
        },
        target,
    )
}

/// `(reference, origin label, via)` of one section.
fn section(impact: &Impact, section: Section) -> Vec<(String, String, Option<String>)> {
    impact
        .entries
        .iter()
        .filter(|e| e.section == section)
        .map(|e| {
            let origin = match &e.origin {
                Origin::Authored(field) => format!("authored {field}"),
                Origin::Derived(how) => format!("derived {how}"),
            };
            (e.reference.clone(), origin, e.via.clone())
        })
        .collect()
}

fn entries(list: &[(&str, &str, Option<&str>)]) -> Vec<(String, String, Option<String>)> {
    list.iter()
        .map(|(r, o, v)| (r.to_string(), o.to_string(), v.map(str::to_string)))
        .collect()
}

#[test]
fn combines_authored_and_derived_links() {
    let impacts = run("demo", 1).unwrap();
    assert_eq!(impacts.len(), 1);
    let impact = &impacts[0];
    assert_eq!(impact.concept, "con:demo");
    assert_eq!(impact.title.as_deref(), Some("Demo"));

    assert_eq!(
        section(impact, Section::Specs),
        entries(&[
            ("spec:demo/things-merge", "authored specified_by", None),
            (
                "spec:demo/two-things-become-one",
                "derived scenario of `spec:demo/things-merge`",
                None
            ),
        ])
    );
    assert_eq!(
        section(impact, Section::Tests),
        entries(&[(
            "test tests::merges",
            "derived #[verifies(\"demo/two-things-become-one\")]",
            None
        )])
    );
    assert_eq!(
        section(impact, Section::Changes),
        entries(&[(
            "chg:2026-01-01-add-things",
            "derived delta spec touches `spec:demo/things-merge`",
            None
        )])
    );
    assert_eq!(
        section(impact, Section::Decisions),
        entries(&[
            (
                "dec:2026-01-01-add-things/things-merge-eagerly",
                "authored decided_in",
                None
            ),
            (
                "dec:2026-01-01-add-things/no-undo-support",
                "derived decision of `chg:2026-01-01-add-things`",
                None
            ),
        ])
    );
    assert_eq!(
        section(impact, Section::Code),
        entries(&[
            ("fn:things::build", "authored defined_by", None),
            ("type:things::Thing", "authored produced_by", None),
            ("bin:demo-tool", "authored produced_by", None),
            (
                "file:src/stats/mod.rs",
                "authored consumed_by",
                Some("con:other")
            ),
        ])
    );
    // `con:other` points back at `con:demo`; the target is not listed again.
    assert_eq!(
        section(impact, Section::Related),
        entries(&[("con:other", "authored related", None)])
    );
}

#[test]
fn locations_point_at_the_definitions() {
    let impact = &run("con:demo", 1).unwrap()[0];
    let location = |reference: &str| {
        let entry = impact
            .entries
            .iter()
            .find(|e| e.reference == reference)
            .unwrap_or_else(|| panic!("{reference} missing"));
        let location = entry.location.as_ref().expect("located");
        let file = location.file.strip_prefix(fixture()).unwrap();
        (file.display().to_string(), location.line)
    };
    assert_eq!(
        location("spec:demo/two-things-become-one"),
        ("openspec/specs/demo/spec.md".into(), 9)
    );
    assert_eq!(location("test tests::merges"), ("src/things.rs".into(), 27));
    assert_eq!(
        location("dec:2026-01-01-add-things/things-merge-eagerly"),
        (
            "openspec/changes/archive/2026-01-01-add-things/design.md".into(),
            11
        )
    );
    assert_eq!(location("type:things::Thing"), ("src/things.rs".into(), 1));
    assert_eq!(
        location("doc:README.md#file-format"),
        ("README.md".into(), 3)
    );
    assert_eq!(
        location("bin:demo-tool"),
        ("src/bin/demo-tool.rs".into(), 0)
    );
}

#[test]
fn files_are_what_a_change_may_touch() {
    let impact = &run("demo", 1).unwrap()[0];
    let files: Vec<String> = impact
        .files(&fixture())
        .into_iter()
        .map(|f| f.display().to_string())
        .collect();
    assert_eq!(
        files,
        [
            "README.md",
            "kg/concepts/demo.md",
            "kg/concepts/other.md",
            "openspec/specs/demo/spec.md",
            "src/bin/demo-tool.rs",
            "src/stats/mod.rs",
            "src/things.rs",
        ]
    );
    let rendered = kg::impact::render(impact, &fixture());
    assert!(rendered.starts_with("con:demo: Demo (kg/concepts/demo.md)\n"));
    assert!(rendered.contains("\nFiles (7)\n"));
    assert!(rendered.contains("(derived: decision of `chg:2026-01-01-add-things`)"));
}

#[test]
fn depth_zero_skips_related_concepts() {
    let impact = &run("demo", 0).unwrap()[0];
    assert!(impact.entries.iter().all(|e| e.via.is_none()));
    assert_eq!(section(impact, Section::Related).len(), 1);
}

#[test]
fn finds_concepts_by_path_or_reference() {
    let concepts = |target| -> Vec<String> {
        run(target, 0)
            .unwrap()
            .into_iter()
            .map(|i| i.concept)
            .collect()
    };
    assert_eq!(concepts("src/stats/mod.rs"), ["con:other"]);
    assert_eq!(concepts("fn:things::build"), ["con:demo"]);
    // Same file as a listed reference counts too.
    assert_eq!(concepts("fn:things::Thing::method"), ["con:demo"]);

    assert_eq!(
        run("src/lib.rs", 0).unwrap_err(),
        "no concept references `src/lib.rs`"
    );
    // A dismissal is not a reference: `con:other` dismisses the section, so
    // only the concepts linking other README.md sections are found.
    assert_eq!(
        concepts("doc:README.md#get_things"),
        ["con:broken", "con:demo"]
    );
    assert!(run("con:missing", 0)
        .unwrap_err()
        .starts_with("no concept `con:missing`"));
}

#[test]
fn an_unparsable_concept_only_blocks_its_own_impact() {
    // The fixture contains `unparsable.md`; other concepts still work.
    assert!(run("demo", 0).is_ok());
    let err = run("unparsable", 0).unwrap_err();
    assert!(err.contains("nested mappings"), "{err}");
    assert!(err.ends_with("(run `kg lint`)"), "{err}");
}
