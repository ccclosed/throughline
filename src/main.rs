use std::path::PathBuf;

use clap::{CommandFactory, Parser};
use throughline::headless;
use throughline::parsers::TraceSource;

#[derive(Parser, Debug)]
#[command(
    name = "throughline",
    version,
    about = "Native Agent Trace Viewer for Claude Code, OpenCode and Codex CLI sessions",
    long_about = "Inspect an agent session trace in a native GPUI window, or dump it to the terminal with --headless."
)]
struct Cli {
    /// Session file, log directory, or OpenCode database to inspect
    path: Option<PathBuf>,
    /// Session id or slug when the store contains many sessions
    #[arg(long, value_name = "ID")]
    session: Option<String>,
    /// Print the trace to stdout instead of opening the window
    #[arg(long)]
    headless: bool,
    /// With --headless, emit JSON instead of a human summary
    #[arg(long)]
    json: bool,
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

    if cli.follow {
        return headless::follow(&source, cli.json);
    }

    if !(cli.headless || cfg!(not(desktop))) {
        #[cfg(desktop)]
        return throughline::ui::run(source);
    }
    headless::print_session(&source, cli.json)
}
