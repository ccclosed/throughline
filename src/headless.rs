//! Non-GUI output: a CLI summary and a live follower built on the watcher.

use anyhow::Result;
use serde_json::{Value, json};

use crate::model::{Session, TraceEvent};
use crate::parsers::{ParserRegistry, TraceSource};
use crate::watcher::{LoadUpdate, SessionStream};

pub fn print_session(source: &TraceSource, json_output: bool) -> Result<()> {
    let session = ParserRegistry::new().parse(source)?;
    if json_output {
        println!("{}", serde_json::to_string_pretty(&session_json(&session))?);
    } else {
        print_human(&session);
    }
    Ok(())
}

/// Follows a live session until the process is interrupted.
pub fn follow(source: &TraceSource, json_output: bool) -> Result<()> {
    let stream = SessionStream::spawn(source.clone());
    let mut printed = 0usize;
    let mut loading = false;
    while let Some(update) = stream.recv() {
        match update {
            LoadUpdate::Loading => {
                if !loading {
                    eprintln!("… waiting for changes");
                    loading = true;
                }
            }
            LoadUpdate::Failed(err) => {
                eprintln!("error: {err}");
                loading = false;
            }
            LoadUpdate::Loaded(session) => {
                if json_output {
                    println!("{}", serde_json::to_string(&session_json(&session))?);
                } else {
                    if printed == 0 {
                        print_human(&session);
                    } else {
                        let start = session.started_at_ms.unwrap_or(0);
                        for (index, event) in session.events.iter().enumerate().skip(printed) {
                            print_event(index, event, 0, start);
                        }
                    }
                }
                printed = session.events.len();
                loading = false;
            }
        }
    }
    Ok(())
}

pub fn print_human(session: &Session) {
    println!("{}", session.summary_line());
    println!("  id:      {}", session.id);
    println!("  source:  {}", session.source.label());
    if let Some(path) = &session.source_path {
        println!("  file:    {}", path.display());
    }
    if let Some(cwd) = &session.cwd {
        println!("  cwd:     {}", cwd.display());
    }
    println!(
        "  tokens:  {} (in {}, out {}, cache read {}, cache write {})",
        session.usage.total(),
        session.usage.input,
        session.usage.output,
        session.usage.cache_read,
        session.usage.cache_write
    );
    println!(
        "  cost:    {} · cache hit {:.1}% · {} steps · {} errors · {} subagents{}",
        session.cost_label(),
        session.cache_hit_rate() * 100.0,
        session.step_count(),
        session.error_count(),
        session.subagent_count(),
        session
            .duration_ms()
            .map(|d| format!(" · {}", crate::parsers::common::format_duration(d)))
            .unwrap_or_default()
    );
    println!();
    let start = session.started_at_ms.unwrap_or(0);
    let depths = session.depths();
    for (index, event) in session.events.iter().enumerate() {
        print_event(index, event, depths[index], start);
    }
}

fn print_event(index: usize, event: &TraceEvent, depth: usize, start: i64) {
    let rel = event
        .timestamp_ms
        .map(|ts| crate::parsers::common::format_duration((ts - start).max(0) as u64))
        .unwrap_or_default();
    let indent = "  ".repeat(depth);
    let badge = event
        .usage_badge()
        .map(|b| format!("  [{b} tok]"))
        .unwrap_or_default();
    println!(
        "{:>4} {:>9}  {:<10} {indent}{}{badge}",
        index + 1,
        rel,
        event.kind.label(),
        event.title()
    );
}

pub fn session_json(session: &Session) -> Value {
    json!({
        "id": session.id,
        "title": session.title,
        "source": session.source.label(),
        "model": session.model,
        "cwd": session.cwd.as_ref().map(|p| p.display().to_string()),
        "started_at_ms": session.started_at_ms,
        "ended_at_ms": session.ended_at_ms,
        "duration_ms": session.duration_ms(),
        "tokens": {
            "input": session.usage.input,
            "output": session.usage.output,
            "cache_read": session.usage.cache_read,
            "cache_write": session.usage.cache_write,
            "reasoning": session.usage.reasoning,
            "total": session.usage.total(),
        },
        "cache_hit_rate": session.cache_hit_rate(),
        "cost_usd": session.cost_usd,
        "steps": session.step_count(),
        "errors": session.error_count(),
        "subagents": session.subagent_count(),
        "events": session.events.iter().map(|e| json!({
            "id": e.id,
            "parent_id": e.parent_id,
            "kind": e.kind.label(),
            "title": e.title(),
            "tokens": e.usage.total(),
            "timestamp_ms": e.timestamp_ms,
        })).collect::<Vec<_>>(),
        "file_changes": session.file_changes.iter().map(|c| json!({
            "path": c.path.display().to_string(),
            "additions": c.additions,
            "deletions": c.deletions,
        })).collect::<Vec<_>>(),
    })
}
