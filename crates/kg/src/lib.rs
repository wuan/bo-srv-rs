//! Project knowledge-graph tooling (see `doc/planning/knowledge-graph.md`).
//!
//! `kg lint` checks what neither the compiler nor OpenSpec checks: which
//! scenarios have no `#[verifies]` test, and whether the references in the
//! authored `kg/concepts/` files resolve. `kg build` extracts the project
//! into a [`graph::Graph`], which `kg impact` and the queries in [`query`]
//! (`kg node`, `trace`, `gaps`, `search`) traverse.

pub mod build;
pub mod concepts;
pub mod decisions;
pub mod doc_sections;
pub mod graph;
pub mod impact;
pub mod links;
pub mod lint;
pub mod query;
pub mod resolve;
pub mod scip;
pub mod stale;

use std::io;
use std::path::{Path, PathBuf};

use spec_model::SpecIndex;

/// What `kg lint` checks.
#[derive(Debug, Clone)]
pub struct LintOptions {
    /// Project root, containing `openspec/` and optionally `kg/`.
    pub root: PathBuf,
    /// Directories scanned for `#[verifies]`, relative to `root`.
    pub scan: Vec<PathBuf>,
    /// Git revision to compare against for stale concepts ([`stale`]);
    /// `None` skips that check.
    pub base: Option<String>,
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
    if let Some(base) = &options.base {
        let changed = stale::changes(root, base).map_err(io::Error::other)?;
        let graph = build::build(&resolver, &scan.links, &concepts);
        report
            .findings
            .extend(stale::stale_concepts(&graph, root, &changed, base));
    }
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

/// The parsed project: everything the graph is built from.
struct Project {
    root: PathBuf,
    index: SpecIndex,
    scan: links::Scan,
    concepts: Vec<concepts::Concept>,
    errors: Vec<concepts::ParseError>,
}

impl Project {
    fn load(root: &Path, scan: &[PathBuf]) -> Result<Self, String> {
        let index = SpecIndex::load(&root.join("openspec")).map_err(|e| e.to_string())?;
        let dirs: Vec<PathBuf> = scan.iter().map(|dir| root.join(dir)).collect();
        let scan = links::scan_dirs(&dirs).map_err(|e| e.to_string())?;
        let (concepts, errors) =
            concepts::load_dir(&root.join("kg/concepts")).map_err(|e| e.to_string())?;
        Ok(Project {
            root: root.to_path_buf(),
            index,
            scan,
            concepts,
            errors,
        })
    }

    /// A resolver that knows the parsed concepts (not the unparsable ones).
    fn resolver(&self) -> resolve::Resolver<'_> {
        let ids = self.concepts.iter().map(|c| c.expected_id()).collect();
        resolve::Resolver::new(&self.root, &self.index, ids)
    }

    fn graph(&self, resolver: &resolve::Resolver) -> graph::Graph {
        build::build(resolver, &self.scan.links, &self.concepts)
    }
}

/// What `kg build` reads.
#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub root: PathBuf,
    /// Directories scanned for `#[verifies]`, relative to `root`.
    pub scan: Vec<PathBuf>,
}

/// Builds the knowledge graph of the project. Unparsable concept files are
/// left out (`kg lint` reports them).
pub fn run_build(options: &BuildOptions) -> Result<graph::Graph, String> {
    let project = Project::load(&options.root, &options.scan)?;
    let resolver = project.resolver();
    Ok(project.graph(&resolver))
}

/// The impact of `target`: a concept (`con:<slug>` or `<slug>`), or any
/// reference or project path, in which case every concept listing it (or
/// something in the same file) is reported.
pub fn run_impact(options: &ImpactOptions, target: &str) -> Result<Vec<impact::Impact>, String> {
    let project = Project::load(&options.root, &options.scan)?;
    // Other unparsable concept files do not block the impact; an unparsable
    // target does.
    let wanted = [target.to_string(), format!("con:{target}")];
    if let Some(error) = project
        .errors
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
    let resolver = project.resolver();
    let graph = project.graph(&resolver);

    let is_concept = |id: &str| {
        graph
            .node(id)
            .is_some_and(|n| n.kind == graph::NodeKind::Concept)
    };
    let concept_id = if target.starts_with("con:") {
        Some(target.to_string())
    } else {
        Some(format!("con:{target}")).filter(|id| is_concept(id))
    };
    let targets = match concept_id {
        Some(id) => vec![id],
        None => {
            let found = impact::concepts_referencing(&graph, &resolver, target);
            if found.is_empty() {
                return Err(format!("no concept references `{target}`"));
            }
            found
        }
    };
    let scip_loaded = scip::index_exists(&options.root);
    targets
        .iter()
        .map(|id| impact::impact_with_scip(&graph, id, options.depth, scip_loaded))
        .collect()
}
