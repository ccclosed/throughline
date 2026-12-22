use std::path::PathBuf;

use clap::{CommandFactory, Parser};
use throughline::headless::{self, ReportFormat};
use throughline::parsers::TraceSource;

#[derive(Parser, Debug)]
#[command(
    name = "throughline",
    version,
    about = "Native Agent Trace Viewer for Claude Code, OpenCode and Codex CLI sessions",
    long_about = "Inspect an agent session trace in a native GPUI window, print it with --headless, or serve it over MCP with --mcp."
)]
struct Cli {
    /// Session file, log directory, or OpenCode database to inspect
    path: Option<PathBuf>,
    /// Session id or slug when the store contains many sessions
    #[arg(long, value_name = "ID")]
    session: Option<String>,
    /// Serve a read-only snapshot of the selected session over MCP on stdin/stdout
    #[arg(long, requires = "path", conflicts_with_all = ["headless", "json", "markdown", "follow"])]
    mcp: bool,
    /// Print the trace to stdout instead of opening the window
    #[arg(long)]
    headless: bool,
    /// With --headless, emit JSON instead of a human summary
    #[arg(long)]
    json: bool,
    /// With --headless, emit a Markdown report instead of a human summary
    #[arg(long, conflicts_with_all = ["json", "follow"])]
    markdown: bool,
    /// Follow a live session and print new steps as they arrive
    #[arg(long)]
    follow: bool,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let Some(path) = cli.path else {
        Cli::command().print_help()?;
        println!();
        return Ok(());
    };
    let mut source = TraceSource::new(path);
    source.session_id = cli.session;

    if cli.mcp {
        return throughline::mcp::serve(&source);
    }
    if cli.follow {
        return headless::follow(&source, cli.json);
    }

    let format = if cli.markdown {
        ReportFormat::Markdown
    } else if cli.json {
        ReportFormat::Json
    } else {
        ReportFormat::Human
    };
    let wants_report = cli.json || cli.markdown;
    if !(cli.headless || wants_report || cfg!(not(desktop))) {
        #[cfg(desktop)]
        return throughline::ui::run(source);
    }
    headless::print_session(&source, format)
}
