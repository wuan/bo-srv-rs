use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};

use kg::lint::Severity;

/// Project knowledge-graph tooling.
#[derive(Parser)]
#[command(name = "kg", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check the links between OpenSpec specs and `#[verifies]` tests, and
    /// the references in the `kg/concepts/` files.
    ///
    /// Exits with 1 when there are errors (or warnings, with
    /// --deny-warnings) and with 2 when the project cannot be read.
    Lint(LintArgs),
    /// Show everything a change to a concept touches: requirements,
    /// scenarios, tests, changes, decisions, code, docs, fixtures.
    ///
    /// TARGET is a concept (`con:servicelog-row` or `servicelog-row`), or a
    /// reference or project path (`src/stats/parse.rs`), in which case every
    /// concept that lists it is shown. Exits with 2 when nothing matches.
    Impact(ImpactArgs),
    /// Extract the project into the knowledge graph and write it as JSON.
    ///
    /// Nodes are specs, changes, decisions, concepts, tests and the code,
    /// docs and files concepts link to; every edge records the extractor and
    /// the file and line it came from. Exits with 2 when the project cannot
    /// be read.
    Build(BuildArgs),
    /// Show one node of the graph with its incoming and outgoing edges and
    /// where each edge was found.
    ///
    /// ID is a graph ID: `spec:<capability>/<slug>`, `con:<slug>`,
    /// `chg:<change>`, `dec:<change>/<slug>`, `cap:<capability>`,
    /// `test:<file>::<function>`, `fn:`/`type:`/`const:<path>`, `bin:`,
    /// `file:`, `doc:`. Exits with 2 when there is no such node (with
    /// suggestions).
    Node(NodeArgs),
    /// Follow requirements to their scenarios and tests, with the changes
    /// that touched them and the concepts and code that specify them.
    ///
    /// ID is a capability (all its requirements), a requirement, a scenario,
    /// a test (what it verifies) or a concept (what specifies it). Exits
    /// with 2 for other nodes or no node.
    Trace(TraceArgs),
    /// List scenarios without a `#[verifies]` test and references whose
    /// target does not exist.
    ///
    /// The same facts as the corresponding `kg lint` warnings and errors,
    /// as a query. Always exits with 0 when the project can be read; use
    /// `kg lint` to fail a build.
    Gaps(GapsArgs),
    /// Find nodes by ID or title.
    ///
    /// Every whitespace-separated term must occur in the ID or title
    /// (ignoring case). Exact IDs rank first, then ID matches, then title
    /// matches.
    Search(SearchArgs),
}

/// Where the project is; shared by the graph queries.
#[derive(Args)]
struct ProjectArgs {
    /// Project root, containing `openspec/` and `kg/`.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Source directory to scan for `#[verifies]`, relative to the root.
    /// Repeatable.
    #[arg(long = "scan", value_name = "DIR", default_values = ["src", "tests"])]
    scan: Vec<PathBuf>,
    /// Print JSON instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct NodeArgs {
    /// Graph ID of the node.
    id: String,
    #[command(flatten)]
    project: ProjectArgs,
}

#[derive(Args)]
struct TraceArgs {
    /// Capability, requirement, scenario, test or concept.
    id: String,
    #[command(flatten)]
    project: ProjectArgs,
}

#[derive(Args)]
struct GapsArgs {
    /// Only these kinds: `untested`, `dangling`, `unlisted-doc` (doc
    /// sections a concept may be missing; a heuristic). Default: all.
    kinds: Vec<String>,
    #[command(flatten)]
    project: ProjectArgs,
}

#[derive(Args)]
struct SearchArgs {
    /// Search terms; none lists every node (of --kind).
    terms: Vec<String>,
    /// Only nodes of this kind (`scenario`, `concept`, `test`, …).
    /// Repeatable.
    #[arg(long = "kind", value_name = "KIND")]
    kinds: Vec<String>,
    /// Maximum number of results.
    #[arg(long, default_value_t = 20)]
    limit: usize,
    #[command(flatten)]
    project: ProjectArgs,
}

#[derive(Args)]
struct BuildArgs {
    /// Project root, containing `openspec/` and `kg/`.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Source directory to scan for `#[verifies]`, relative to the root.
    /// Repeatable.
    #[arg(long = "scan", value_name = "DIR", default_values = ["src", "tests"])]
    scan: Vec<PathBuf>,
    /// Output file, relative to the root; `-` for stdout.
    #[arg(long, default_value = "target/kg/graph.json")]
    out: PathBuf,
}

#[derive(Args)]
struct ImpactArgs {
    /// Concept, reference or project path.
    target: String,
    /// Project root, containing `openspec/` and `kg/`.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Source directory to scan for `#[verifies]`, relative to the root.
    /// Repeatable.
    #[arg(long = "scan", value_name = "DIR", default_values = ["src", "tests"])]
    scan: Vec<PathBuf>,
    /// Levels of `related` concepts to include.
    #[arg(long, default_value_t = 1)]
    depth: usize,
    /// Print JSON (an array, one object per concept) instead of text.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct LintArgs {
    /// Project root, containing `openspec/`.
    #[arg(long, default_value = ".")]
    root: PathBuf,
    /// Source directory to scan for `#[verifies]`, relative to the root.
    /// Repeatable.
    #[arg(long = "scan", value_name = "DIR", default_values = ["src", "tests"])]
    scan: Vec<PathBuf>,
    /// Fail on warnings too (unlinked scenarios, duplicate or removed links,
    /// unknown fields). Notes never fail.
    #[arg(long)]
    deny_warnings: bool,
    /// Also note concepts whose linked items, sections or files changed
    /// since the merge-base with this revision (committed or in the working
    /// tree) while the concept file did not, e.g. `--base origin/main`.
    #[arg(long, value_name = "REV")]
    base: Option<String>,
    /// Also print each finding as a GitHub Actions annotation.
    #[arg(long)]
    github: bool,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Lint(args) => lint(args),
        Command::Impact(args) => impact(args),
        Command::Build(args) => build(args),
        Command::Node(args) => query("node", &args.project, |graph, root| {
            let view = kg::query::node(graph, &args.id)?;
            Ok(Output {
                text: kg::query::render_node(&view, graph, root),
                json: kg::query::node_view_json(&view, root),
            })
        }),
        Command::Trace(args) => query("trace", &args.project, |graph, root| {
            let trace = kg::query::trace(graph, &args.id)?;
            Ok(Output {
                text: kg::query::render_trace(&trace, root),
                json: kg::query::trace_json(&trace, root),
            })
        }),
        Command::Gaps(args) => {
            let kinds = args
                .kinds
                .iter()
                .map(|k| {
                    kg::query::GapKind::parse(k).ok_or_else(|| {
                        format!("unknown gap kind `{k}` (untested, dangling, unlisted-doc)")
                    })
                })
                .collect::<Result<Vec<_>, _>>();
            query("gaps", &args.project, |graph, root| {
                let gaps = kg::query::gaps(graph, root, &kinds?);
                Ok(Output {
                    text: kg::query::render_gaps(&gaps, root),
                    json: kg::query::gaps_json(&gaps, root),
                })
            })
        }
        Command::Search(args) => {
            let kinds = args
                .kinds
                .iter()
                .map(|k| {
                    kg::graph::NodeKind::parse(k).ok_or_else(|| {
                        let known: Vec<&str> =
                            kg::graph::NodeKind::ALL.iter().map(|k| k.name()).collect();
                        format!("unknown node kind `{k}` ({})", known.join(", "))
                    })
                })
                .collect::<Result<Vec<_>, _>>();
            query("search", &args.project, |graph, root| {
                let result = kg::query::search(graph, &args.terms.join(" "), &kinds?, args.limit);
                Ok(Output {
                    text: kg::query::render_search(&result, root),
                    json: kg::query::search_json(&result, root),
                })
            })
        }
    }
}

struct Output {
    text: String,
    json: serde_json::Value,
}

/// Prints a warning when `target/kg/index.scip` is older than the newest
/// file under `src/`.
fn warn_if_stale_scip(root: &std::path::Path) {
    if kg::scip::index_exists(root) && kg::scip::is_stale(root) {
        eprintln!(
            "kg: warning: target/kg/index.scip is older than the newest file under src/; \
             regenerate with `rust-analyzer scip . --output target/kg/index.scip`"
        );
    }
}

/// Builds the graph, runs `run` on it and prints its text or JSON. Exits
/// with 2 when the project cannot be read or `run` fails.
fn query(
    name: &str,
    project: &ProjectArgs,
    run: impl FnOnce(&kg::graph::Graph, &std::path::Path) -> Result<Output, String>,
) -> ExitCode {
    let options = kg::BuildOptions {
        root: project.root.clone(),
        scan: project.scan.clone(),
    };
    let output = kg::run_build(&options).and_then(|graph| run(&graph, &project.root));
    match output {
        Ok(output) if project.json => {
            println!("{}", output.json);
            ExitCode::SUCCESS
        }
        Ok(output) => {
            print!("{}", output.text);
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("kg {name}: {err}");
            ExitCode::from(2)
        }
    }
}

fn build(args: BuildArgs) -> ExitCode {
    warn_if_stale_scip(&args.root);
    let options = kg::BuildOptions {
        root: args.root.clone(),
        scan: args.scan,
    };
    let graph = match kg::run_build(&options) {
        Ok(graph) => graph,
        Err(err) => {
            eprintln!("kg build: {err}");
            return ExitCode::from(2);
        }
    };
    let mut json = graph.to_json(&args.root).to_string();
    json.push('\n');
    if args.out.as_os_str() == "-" {
        print!("{json}");
        return ExitCode::SUCCESS;
    }
    let out = args.root.join(&args.out);
    let written = out
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&out, json));
    if let Err(err) = written {
        eprintln!("kg build: cannot write {}: {err}", out.display());
        return ExitCode::from(2);
    }
    eprintln!("kg build: {} -> {}", graph.summary(), args.out.display());
    ExitCode::SUCCESS
}

fn impact(args: ImpactArgs) -> ExitCode {
    warn_if_stale_scip(&args.root);
    let options = kg::ImpactOptions {
        root: args.root.clone(),
        scan: args.scan,
        depth: args.depth,
    };
    match kg::run_impact(&options, &args.target) {
        Ok(impacts) if args.json => {
            let values: Vec<serde_json::Value> = impacts
                .iter()
                .map(|i| kg::impact::impact_json(i, &options.root))
                .collect();
            println!("{}", serde_json::Value::Array(values));
            ExitCode::SUCCESS
        }
        Ok(impacts) => {
            // Locations are joined onto the root, so rendering relative to it
            // prints project-relative paths.
            for (index, impact) in impacts.iter().enumerate() {
                if index > 0 {
                    println!();
                }
                print!("{}", kg::impact::render(impact, &options.root));
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("kg impact: {err}");
            ExitCode::from(2)
        }
    }
}

fn lint(args: LintArgs) -> ExitCode {
    let options = kg::LintOptions {
        root: args.root.clone(),
        scan: args.scan.clone(),
        base: args.base.clone(),
    };
    let report = match kg::run_lint(&options) {
        Ok(report) => report,
        Err(err) => {
            eprintln!("kg lint: {err}");
            return ExitCode::from(2);
        }
    };
    let root = args.root.canonicalize().unwrap_or(args.root.clone());
    for finding in &report.findings {
        let rendered = finding.render(&root);
        // Findings carry root-joined paths; strip a plain `./` root too.
        let rendered = rendered.strip_prefix("./").unwrap_or(&rendered);
        println!("{rendered}");
        if args.github {
            println!("{}", finding.github_annotation(&root));
        }
    }
    println!("{}", report.summary());

    let failed = report.count(Severity::Error) > 0
        || (args.deny_warnings && report.count(Severity::Warning) > 0);
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
