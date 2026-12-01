//! Project knowledge-graph tooling (see `doc/planning/knowledge-graph.md`).
//!
//! For now this is `kg lint`: the checks between OpenSpec specs and the
//! `#[verifies]` links on tests that the compile-time attribute cannot do on
//! its own, most importantly "which scenarios have no test".

pub mod links;
pub mod lint;

use std::io;
use std::path::{Path, PathBuf};

use spec_model::SpecIndex;

/// Loads `<root>/openspec`, scans `scan_dirs` (relative to `root`) and lints.
pub fn run_lint(root: &Path, scan_dirs: &[PathBuf]) -> io::Result<lint::Report> {
    let openspec = root.join("openspec");
    if !openspec.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no openspec directory at {}", openspec.display()),
        ));
    }
    let index = SpecIndex::load(&openspec)?;
    let dirs: Vec<PathBuf> = scan_dirs.iter().map(|dir| root.join(dir)).collect();
    let scan = links::scan_dirs(&dirs)?;
    Ok(lint::lint(&index, &scan))
}
