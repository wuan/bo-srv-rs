//! `kg lint` end to end on `tests/fixtures/project`: valid concepts
//! (`demo.md`, `other.md`), one with a problem on every line (`broken.md`)
//! and an unparsable one.

use std::path::{Path, PathBuf};

use kg::lint::Report;
use kg::LintOptions;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/project")
}

fn run() -> Report {
    kg::run_lint(&LintOptions {
        root: fixture(),
        scan: vec!["src".into()],
        base: None,
    })
    .unwrap()
}

/// `(file name, line, code)` of every finding.
fn findings(report: &Report) -> Vec<(String, usize, &'static str)> {
    report
        .findings
        .iter()
        .map(|f| {
            let name = f.file.file_name().unwrap().to_string_lossy().into_owned();
            (name, f.line, f.code)
        })
        .collect()
}

#[test]
fn reports_every_concept_problem_and_nothing_for_the_valid_concept() {
    let report = run();
    let expected: Vec<(String, usize, &str)> = [
        ("broken.md", 2, "invalid-concept"), // id does not match the file name
        ("broken.md", 3, "invalid-concept"), // type is not Concept
        ("broken.md", 4, "broken-ref"),      // unknown capability
        ("broken.md", 6, "broken-ref"),      // spec typo
        ("broken.md", 8, "invalid-concept"), // scalar where a list belongs
        ("broken.md", 10, "broken-ref"),     // missing Rust item
        ("broken.md", 12, "broken-ref"),     // missing doc anchor
        ("broken.md", 16, "broken-ref"),     // missing doc anchor, dismissed
        ("unparsable.md", 3, "invalid-concept"), // nested mapping
        ("broken.md", 7, "unexpected-ref-kind"), // doc: under specified_by
        ("broken.md", 13, "unknown-field"),  // links_to
        ("broken.md", 16, "conflicting-ref"), // documented and dismissed
    ]
    .into_iter()
    .map(|(file, line, code)| (file.to_string(), line, code))
    .collect();
    assert_eq!(findings(&report), expected);
    assert!(report
        .findings
        .iter()
        .all(|f| !f.file.ends_with("demo.md") && !f.file.ends_with("other.md")));

    let spec_typo = &report.findings[3];
    assert!(spec_typo
        .message
        .contains("did you mean `demo/things-merge`?"));
}

#[test]
fn counts_concepts_and_references() {
    let report = run();
    assert_eq!((report.concepts, report.references), (4, 16));
    assert!(report.summary().contains("16 references in 4 concepts;"));
}

#[test]
fn python_references_are_no_longer_a_kind() {
    // bo-python is archived and no longer followed; `py:` is not a reference
    // kind any more, so a leftover one is reported instead of silently kept.
    let root = fixture();
    let specs = spec_model::SpecIndex::load(&root.join("openspec")).unwrap();
    let resolver = kg::resolve::Resolver::new(&root, &specs, Default::default());
    match resolver.resolve("py:blitzortung/service/base.py") {
        kg::resolve::Resolution::Broken(reason) => {
            assert!(reason.contains("unknown kind `py:`"), "{reason}")
        }
        other => panic!("expected a broken reference, got {other:?}"),
    }
}

#[test]
fn findings_render_as_github_annotations() {
    let finding = kg::lint::Finding {
        severity: kg::lint::Severity::Note,
        code: "stale-concept",
        file: PathBuf::from("./kg/concepts/demo.md"),
        line: 1,
        message: "100% stale\nreally".into(),
    };
    assert_eq!(
        finding.github_annotation(Path::new("/elsewhere")),
        "::notice file=kg/concepts/demo.md,line=1,title=kg stale-concept::100%25 stale%0Areally"
    );
    let error = kg::lint::Finding {
        severity: kg::lint::Severity::Error,
        line: 0,
        file: fixture().join("src/x.rs"),
        ..finding
    };
    assert_eq!(
        error.github_annotation(&fixture()),
        "::error file=src/x.rs,title=kg stale-concept::100%25 stale%0Areally"
    );
}
