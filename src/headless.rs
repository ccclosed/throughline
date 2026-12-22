//! Non-GUI output: CLI summary, JSON dumps, Markdown reports and a live follower.

use anyhow::Result;
use serde_json::{Value, json};

use crate::model::{EventKind, FileChange, Session, TraceEvent};
use crate::parsers::common::{format_duration, format_timestamp_utc};
use crate::parsers::{ParserRegistry, TraceSource};
use crate::watcher::{LoadUpdate, SessionStream};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    Human,
    Json,
    Markdown,
}

pub fn print_session(source: &TraceSource, format: ReportFormat) -> Result<()> {
    let session = ParserRegistry::new().parse(source)?;
    match format {
        ReportFormat::Human => print_human(&session),
        ReportFormat::Json => {
            println!("{}", serde_json::to_string_pretty(&session_json(&session))?)
        }
        ReportFormat::Markdown => print!("{}", session_markdown(&session)),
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
                } else if printed == 0 {
                    print_human(&session);
                } else {
                    let start = session.started_at_ms.unwrap_or(0);
                    for (index, event) in session.events.iter().enumerate().skip(printed) {
                        print_event(index, event, 0, start);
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
            .map(|d| format!(" · {}", format_duration(d)))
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
        .map(|ts| format_duration((ts - start).max(0) as u64))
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
    let mut report = summary_json(session);
    report["events"] = session.events.iter().map(event_json).collect();
    report["file_changes"] = session.file_changes.iter().map(change_json).collect();
    report
}

pub(crate) fn summary_json(session: &Session) -> Value {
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
    })
}

pub(crate) fn event_json(event: &TraceEvent) -> Value {
    json!({
        "id": event.id,
        "parent_id": event.parent_id,
        "kind": event.kind.label(),
        "title": event.title(),
        "tokens": event.usage.total(),
        "timestamp_ms": event.timestamp_ms,
    })
}

pub(crate) fn change_json(change: &FileChange) -> Value {
    json!({
        "path": change.path.display().to_string(),
        "additions": change.additions,
        "deletions": change.deletions,
    })
}

/// A self-contained Markdown report: summary, timeline, tool usage and diffs.
pub fn session_markdown(session: &Session) -> String {
    let mut out = String::new();
    let title = session.title.as_deref().unwrap_or(&session.id);
    out.push_str(&format!("# Agent trace: {}\n\n", md_cell(title)));
    out.push_str(&format!(
        "> Generated by **throughline** from a {} session.\n\n",
        session.source.label()
    ));

    out.push_str("## Summary\n\n| Field | Value |\n| --- | --- |\n");
    md_row(&mut out, "Session", format!("`{}`", md_cell(&session.id)));
    md_row(&mut out, "Source", session.source.label().to_string());
    md_row(
        &mut out,
        "Model",
        session.model.clone().unwrap_or_else(|| "unknown".into()),
    );
    if let Some(cwd) = &session.cwd {
        md_row(
            &mut out,
            "Working directory",
            format!("`{}`", md_cell(&cwd.display().to_string())),
        );
    }
    if let Some(started) = session.started_at_ms {
        md_row(&mut out, "Started", format_timestamp_utc(started));
    }
    if let Some(duration) = session.duration_ms() {
        md_row(&mut out, "Duration", format_duration(duration));
    }
    md_row(
        &mut out,
        "Tokens",
        format!(
            "{} (input {} · output {} · cache read {} · cache write {})",
            session.usage.total(),
            session.usage.input,
            session.usage.output,
            session.usage.cache_read,
            session.usage.cache_write
        ),
    );
    md_row(
        &mut out,
        "Cache hit rate",
        format!("{:.1}%", session.cache_hit_rate() * 100.0),
    );
    md_row(
        &mut out,
        "Cost",
        format!(
            "{} ({})",
            session.cost_label(),
            if session.cost_reported {
                "reported by the agent"
            } else {
                "estimated"
            }
        ),
    );
    md_row(&mut out, "Steps", session.step_count().to_string());
    md_row(&mut out, "Errors", session.error_count().to_string());
    md_row(
        &mut out,
        "Subagents",
        session.subagent_count().to_string(),
    );

    out.push_str("\n## Timeline\n\n");
    out.push_str("| # | Time | Kind | Event | Tokens | Duration |\n");
    out.push_str("| ---: | ---: | --- | --- | ---: | ---: |\n");
    let start = session.started_at_ms.unwrap_or(0);
    let depths = session.depths();
    for (index, event) in session.events.iter().enumerate() {
        let time = event
            .timestamp_ms
            .map(|ts| format_duration((ts - start).max(0) as u64))
            .unwrap_or_default();
        let indent = "&emsp;".repeat(depths.get(index).copied().unwrap_or(0).min(10));
        out.push_str(&format!(
            "| {} | {} | {} | {}{} | {} | {} |\n",
            index + 1,
            time,
            md_cell(event.kind.label()),
            indent,
            md_cell(&event.title()),
            event.usage_badge().unwrap_or_default(),
            event
                .duration_ms
                .map(format_duration)
                .unwrap_or_default(),
        ));
    }

    let mut tools: std::collections::BTreeMap<&'static str, usize> =
        std::collections::BTreeMap::new();
    for event in &session.events {
        if let EventKind::ToolCall(call) = &event.kind {
            *tools.entry(call.kind.label()).or_insert(0) += 1;
        }
    }
    if !tools.is_empty() {
        out.push_str("\n## Tool usage\n\n| Tool | Calls |\n| --- | ---: |\n");
        for (tool, count) in tools {
            out.push_str(&format!("| {tool} | {count} |\n"));
        }
    }

    if !session.file_changes.is_empty() {
        out.push_str("\n## File changes\n\n| File | Additions | Deletions |\n");
        out.push_str("| --- | ---: | ---: |\n");
        for change in &session.file_changes {
            out.push_str(&format!(
                "| `{}` | {} | {} |\n",
                md_cell(&change.path.display().to_string()),
                change.additions,
                change.deletions
            ));
        }
        out.push_str("\n### Diffs\n\n");
        for change in &session.file_changes {
            out.push_str(&format!(
                "<details>\n<summary><code>{}</code> (+{} −{})</summary>\n\n",
                md_cell(&change.path.display().to_string()),
                change.additions,
                change.deletions
            ));
            let diff = change.unified_diff();
            if diff.trim().is_empty() {
                out.push_str("_Patch content was not recorded by the agent._\n\n");
            } else {
                out.push_str("`````diff\n");
                let lines: Vec<&str> = diff.lines().collect();
                let shown = lines.len().min(400);
                for line in &lines[..shown] {
                    out.push_str(line);
                    out.push('\n');
                }
                if lines.len() > shown {
                    out.push_str(&format!("… {} more lines\n", lines.len() - shown));
                }
                out.push_str("`````\n\n");
            }
            out.push_str("</details>\n\n");
        }
    }

    out
}

fn md_row(out: &mut String, key: &str, value: String) {
    out.push_str(&format!("| {} | {} |\n", md_cell(key), md_cell(&value)));
}

/// Escapes a value for a Markdown table cell (or a one-line summary).
fn md_cell(text: &str) -> String {
    text.replace('|', "\\|")
        .replace('\r', " ")
        .replace('\n', " ")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        FileChange, SessionSource, TokenUsage, ToolCall, ToolKind, TraceEvent,
    };

    fn demo_session() -> Session {
        let mut session = Session::new("sess-1", SessionSource::ClaudeCode);
        session.title = Some("Demo | session".into());
        session.model = Some("claude-sonnet-4".into());
        session.cwd = Some("/home/dev/project".into());
        session.started_at_ms = Some(1_735_689_600_000);
        session.ended_at_ms = Some(1_735_689_609_000);
        session.usage = TokenUsage {
            input: 10,
            output: 20,
            cache_read: 30,
            cache_write: 5,
            reasoning: 0,
        };
        session.cost_usd = 0.5;
        session.cost_reported = true;
        session.push_event(
            TraceEvent::new(
                "e1",
                EventKind::UserPrompt {
                    text: "Fix | the bug".into(),
                },
            )
            .with_timestamp(Some(1_735_689_600_000)),
        );
        session.push_event(
            TraceEvent::new(
                "e2",
                EventKind::ToolCall(ToolCall {
                    call_id: "call-1".into(),
                    name: "Edit".into(),
                    kind: ToolKind::FileEdit,
                    input: json!({"file_path": "/tmp/a.rs"}),
                    summary: "/tmp/a.rs".into(),
                }),
            )
            .with_timestamp(Some(1_735_689_604_000))
            .with_usage(TokenUsage::new(1000, 200)),
        );
        session.push_file_change(FileChange::from_edit("e2", "/tmp/a.rs", "old\n", "new\n"));
        session
    }

    #[test]
    fn markdown_report_contains_summary_timeline_and_diff() {
        let markdown = session_markdown(&demo_session());
        assert!(markdown.starts_with("# Agent trace: Demo \\| session\n"));
        assert!(markdown.contains("## Summary"));
        assert!(markdown.contains("| Source | Claude Code |"));
        assert!(markdown.contains("2025-01-01 00:00:00 UTC"));
        assert!(markdown.contains("## Timeline"));
        assert!(markdown.contains("Fix \\| the bug"));
        assert!(markdown.contains("## Tool usage"));
        assert!(markdown.contains("| edit | 1 |"));
        assert!(markdown.contains("## File changes"));
        assert!(markdown.contains("`````diff"));
        assert!(markdown.contains("+new"));
        assert!(markdown.contains("</details>"));
    }

    #[test]
    fn markdown_escapes_pipes_and_flattens_newlines() {
        assert_eq!(md_cell("a|b\nc"), "a\\|b c");
    }

    #[test]
    fn json_report_has_the_same_numbers() {
        let value = session_json(&demo_session());
        assert_eq!(value["id"], "sess-1");
        assert_eq!(value["tokens"]["total"], 65);
        assert_eq!(value["steps"], 2);
        assert_eq!(value["file_changes"][0]["additions"], 1);
    }
}
