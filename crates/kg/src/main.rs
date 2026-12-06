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
    /// unknown fields).
    #[arg(long)]
    deny_warnings: bool,
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Lint(args) => lint(args),
        Command::Impact(args) => impact(args),
        Command::Build(args) => build(args),
    }
}

fn build(args: BuildArgs) -> ExitCode {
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
    let options = kg::ImpactOptions {
        root: args.root.clone(),
        scan: args.scan,
        depth: args.depth,
    };
    match kg::run_impact(&options, &args.target) {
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
