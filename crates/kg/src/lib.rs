//! Project knowledge-graph tooling (see `doc/planning/knowledge-graph.md`).
//!
//! `kg lint` checks what neither the compiler nor OpenSpec checks: which
//! scenarios have no `#[verifies]` test, and whether the references in the
//! authored `kg/concepts/` files resolve.

pub mod concepts;
pub mod decisions;
pub mod impact;
pub mod links;
pub mod lint;
pub mod resolve;

use std::io;
use std::path::PathBuf;

use spec_model::SpecIndex;

/// What `kg lint` checks.
#[derive(Debug, Clone)]
pub struct LintOptions {
    /// Project root, containing `openspec/` and optionally `kg/`.
    pub root: PathBuf,
    /// Directories scanned for `#[verifies]`, relative to `root`.
    pub scan: Vec<PathBuf>,
}

/// Runs every check of `kg lint`.
pub fn run_lint(options: &LintOptions) -> io::Result<lint::Report> {
    let root = &options.root;
    let openspec = root.join("openspec");
    if !openspec.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no openspec directory at {}", openspec.display()),
        ));
    }
    let index = SpecIndex::load(&openspec)?;
    let dirs: Vec<PathBuf> = options.scan.iter().map(|dir| root.join(dir)).collect();
    let scan = links::scan_dirs(&dirs)?;
    let mut report = lint::lint(&index, &scan);

    let (concepts, errors) = concepts::load_dir(&root.join("kg/concepts"))?;
    let concept_ids = concepts
        .iter()
        .map(|c| c.expected_id())
        .chain(errors.iter().map(|e| concepts::expected_id(&e.file)))
        .collect();
    let resolver = resolve::Resolver::new(root, &index, concept_ids);
    lint::lint_concepts(&mut report, &resolver, &concepts, &errors);
    report.sort();
    Ok(report)
}

/// What `kg impact` looks at.
#[derive(Debug, Clone)]
pub struct ImpactOptions {
    pub root: PathBuf,
    /// Directories scanned for `#[verifies]`, relative to `root`.
    pub scan: Vec<PathBuf>,
    /// Levels of `related` concepts to follow.
    pub depth: usize,
}

/// The impact of `target`: a concept (`con:<slug>` or `<slug>`), or any
/// reference or project path, in which case every concept listing it (or
/// something in the same file) is reported.
pub fn run_impact(options: &ImpactOptions, target: &str) -> Result<Vec<impact::Impact>, String> {
    let root = &options.root;
    let index = SpecIndex::load(&root.join("openspec")).map_err(|e| e.to_string())?;
    let dirs: Vec<PathBuf> = options.scan.iter().map(|dir| root.join(dir)).collect();
    let scan = links::scan_dirs(&dirs).map_err(|e| e.to_string())?;
    let (concepts, errors) =
        concepts::load_dir(&root.join("kg/concepts")).map_err(|e| e.to_string())?;
    // Other unparsable concept files do not block the impact; an unparsable
    // target does.
    let wanted = [target.to_string(), format!("con:{target}")];
    if let Some(error) = errors
        .iter()
        .find(|e| wanted.contains(&concepts::expected_id(&e.file)))
    {
        return Err(format!(
            "{}:{}: {} (run `kg lint`)",
            error.file.display(),
            error.line,
            error.message
        ));
    }
    let ids = concepts.iter().map(|c| c.expected_id()).collect();
    let resolver = resolve::Resolver::new(root, &index, ids);

    let concept_id = if target.starts_with("con:") {
        Some(target.to_string())
    } else {
        let candidate = format!("con:{target}");
        concepts
            .iter()
            .any(|c| c.expected_id() == candidate)
            .then_some(candidate)
    };
    let targets = match concept_id {
        Some(id) => vec![id],
        None => {
            let found = impact::concepts_referencing(&resolver, &concepts, target);
            if found.is_empty() {
                return Err(format!("no concept references `{target}`"));
            }
            found
        }
    };
    targets
        .iter()
        .map(|id| impact::impact(&resolver, &concepts, &scan.links, id, options.depth))
        .collect()
}
