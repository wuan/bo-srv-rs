//! Loading a real `openspec` directory tree.

use std::path::{Path, PathBuf};

use spec_model::{find_openspec_dir, Kind, SpecIndex};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/openspec")
}

#[test]
fn loads_main_specs_and_active_change_deltas() {
    let index = SpecIndex::load(&fixture()).unwrap();
    let ids: Vec<_> = index.entries().iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "demo/things-merge",
            "demo/two-things-become-one",
            "demo/legacy-behaviour",
            "demo/legacy-still-works",
            "demo/widgets",
            "demo/a-widget-is-created",
        ]
    );
    assert_eq!(
        index.resolve("demo/a-widget-is-created").unwrap().kind,
        Kind::Scenario
    );
}

#[test]
fn ignores_archived_changes() {
    let index = SpecIndex::load(&fixture()).unwrap();
    assert!(index.resolve("demo/archived-scenario").is_err());
    assert_eq!(index.files().len(), 2);
}

#[test]
fn missing_directories_yield_an_empty_index() {
    let index = SpecIndex::load(&fixture().join("does-not-exist")).unwrap();
    assert!(index.entries().is_empty());
}

#[test]
fn finds_the_closest_openspec_directory_walking_up() {
    if std::env::var_os(spec_model::OPENSPEC_DIR_ENV).is_some() {
        return; // overridden in this environment
    }
    let start = fixture().join("specs/demo");
    assert_eq!(find_openspec_dir(&start), Some(fixture()));
}
