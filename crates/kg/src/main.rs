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
    /// Check the links between OpenSpec specs and `#[verifies]` tests.
    ///
    /// Exits with 1 when there are errors (or warnings, with
    /// --deny-warnings) and with 2 when the project cannot be read.
    Lint(LintArgs),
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
    /// Fail on warnings too (unlinked scenarios, duplicate or removed links).
    #[arg(long)]
    deny_warnings: bool,
}

fn main() -> ExitCode {
    let Command::Lint(args) = Cli::parse().command;
    let report = match kg::run_lint(&args.root, &args.scan) {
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
