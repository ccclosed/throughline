//! Parser for Claude Code session transcripts (`~/.claude/projects/**/*.jsonl`).
//!
//! Each line is a complete JSON object: user/assistant turns, tool calls and
//! results, thinking blocks and token usage. Lines are parsed in parallel with
//! rayon and folded in file order, so a 50 MB transcript stays snappy while the
//! tree links (tool result -> call, sidechain -> spawning task) stay correct.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rayon::prelude::*;
use serde_json::Value;

use crate::model::{
    EventKind, FileChange, Session, SessionSource, TokenUsage, ToolCall, ToolKind, ToolResult,
    TraceEvent, summarize_tool_input,
};
use crate::parsers::common::{
    content_text, find_newest_with_ext, parse_timestamp, tool_output_text,
};
use crate::parsers::{ParserId, TraceParser, TraceSource};

pub struct ClaudeParser;

impl TraceParser for ClaudeParser {
    fn id(&self) -> ParserId {
        ParserId::ClaudeCode
    }

    fn detect(&self, source: &TraceSource, sample: &str) -> f32 {
        let mut score = 0.0f32;
        if source.path.is_dir() {
            if source
                .path
                .components()
                .any(|c| c.as_os_str() == "projects" || c.as_os_str() == ".claude")
            {
                score += 0.5;
            }
            if find_newest_with_ext(&source.path, "jsonl").is_some() {
                score += 0.2;
            }
        }
        for line in sample.lines().take(40) {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if v.get("parentUuid").is_some() {
                score += 0.35;
            }
            if v.get("isSidechain").is_some() {
                score += 0.15;
            }
            if v.get("sessionId").is_some() && v.get("uuid").is_some() {
                score += 0.25;
            }
            if v.get("message").is_some()
                && matches!(v.get("type").and_then(Value::as_str), Some("user" | "assistant"))
            {
                score += 0.15;
            }
            if v.get("type").and_then(Value::as_str) == Some("summary")
                && v.get("leafUuid").is_some()
            {
                score += 0.1;
            }
        }
        score.min(1.0)
    }

    fn parse(&self, source: &TraceSource) -> Result<Session> {
        let file = resolve_transcript(&source.path)?;
        let content = std::fs::read_to_string(&file)
            .with_context(|| format!("reading Claude Code transcript {}", file.display()))?;
        parse_str(&file, &content)
    }
}

/// If `path` is a directory, pick the newest `.jsonl` transcript below it.
pub fn resolve_transcript(path: &Path) -> Result<PathBuf> {
    if path.is_dir() {
        find_newest_with_ext(path, "jsonl").with_context(|| {
            format!(
                "no .jsonl Claude Code transcript found under {}",
                path.display()
            )
        })
    } else {
        Ok(path.to_path_buf())
    }
}

#[derive(Default)]
struct ParsedLine {
    events: Vec<TraceEvent>,
    /// Changes derived from tool inputs (Edit/Write/MultiEdit).
    changes: Vec<FileChange>,
    /// Changes derived from Claude's richer `toolUseResult` payload.
    result_changes: Vec<FileChange>,
    usage: TokenUsage,
    usage_key: Option<String>,
    model: Option<String>,
    session_id: Option<String>,
    cwd: Option<PathBuf>,
    title: Option<String>,
    ts: Option<i64>,
    duration_ms: Option<u64>,
    sidechain: bool,
}

pub fn parse_str(path: &Path, content: &str) -> Result<Session> {
    let lines: Vec<&str> = content.lines().collect();
    // Parallel parse, deterministic fold: rayon's collect keeps input order.
    let parsed: Vec<Option<ParsedLine>> = lines
        .par_iter()
        .enumerate()
        .map(|(index, line)| parse_line(index, line))
        .collect();

    let mut session = Session::new(String::new(), SessionSource::ClaudeCode);
    session.source_path = Some(path.to_path_buf());

    let mut call_event_ids: HashMap<String, String> = HashMap::new();
    let mut pending_result_events: Vec<(usize, String)> = Vec::new();
    let mut active_tasks: Vec<String> = Vec::new();
    let mut seen_usage: HashSet<String> = HashSet::new();
    let mut pending_changes: Vec<(String, FileChange)> = Vec::new();
    let mut pending_result_changes: Vec<(String, FileChange)> = Vec::new();

    for line in parsed.into_iter().flatten() {
        if let Some(id) = line.session_id {
            if session.id.is_empty() {
                session.id = id;
            }
        }
        if session.cwd.is_none() {
            session.cwd = line.cwd;
        }
        if session.title.is_none() {
            session.title = line.title;
        }
        if session.model.is_none() {
            session.model = line.model.clone();
        }

        let count_usage = line
            .usage_key
            .as_ref()
            .map_or(true, |key| seen_usage.insert(key.clone()));
        if count_usage {
            session.usage.add_assign(line.usage);
        }

        let mut first = true;
        let inherited_parent = if line.sidechain {
            active_tasks.last().cloned()
        } else {
            None
        };

        for mut event in line.events {
            if event.timestamp_ms.is_none() {
                event.timestamp_ms = line.ts;
            }
            if event.duration_ms.is_none() {
                event.duration_ms = line.duration_ms;
            }
            if first && count_usage && !line.usage.is_zero() {
                event.usage = line.usage;
            }
            first = false;
            if event.parent_id.is_none() {
                event.parent_id = inherited_parent.clone();
            }

            let event_index = session.events.len();
            let mut pending_call: Option<String> = None;
            match &event.kind {
                EventKind::ToolCall(call) => {
                    call_event_ids.insert(call.call_id.clone(), event.id.clone());
                    if call.kind == ToolKind::SubagentSpawn {
                        active_tasks.push(event.id.clone());
                    }
                }
                EventKind::ToolResult(result) => {
                    if let Some(call_event) = call_event_ids.get(&result.call_id) {
                        event.parent_id = Some(call_event.clone());
                        if active_tasks.last() == Some(call_event) {
                            active_tasks.pop();
                        }
                    } else {
                        pending_call = Some(result.call_id.clone());
                    }
                }
                _ => {}
            }
            session.push_event(event);
            if let Some(call_id) = pending_call {
                pending_result_events.push((event_index, call_id));
            }
        }
        pending_changes.extend(line.changes.into_iter().map(|c| (c.event_id.clone(), c)));
        pending_result_changes.extend(
            line.result_changes
                .into_iter()
                .map(|c| (c.event_id.clone(), c)),
        );
    }

    for (index, call_id) in pending_result_events {
        if let Some(call_event) = call_event_ids.get(&call_id) {
            if let Some(event) = session.events.get_mut(index) {
                event.parent_id = Some(call_event.clone());
            }
        }
    }

    // File changes were keyed by tool call id; point them at the call event.
    // A `toolUseResult` payload is richer than the tool input, so when both
    // describe the same call only the result-derived change survives.
    let result_call_ids: HashSet<String> = pending_result_changes
        .iter()
        .map(|(call_id, _)| call_id.clone())
        .collect();
    let mut seen_result_changes: HashSet<(String, PathBuf, usize, usize)> = HashSet::new();
    for (call_id, mut change) in pending_changes {
        if result_call_ids.contains(&call_id) {
            continue;
        }
        let Some(event_id) = call_event_ids.get(&call_id) else {
            continue;
        };
        change.event_id = event_id.clone();
        session.push_file_change(change);
    }
    for (call_id, mut change) in pending_result_changes {
        let Some(event_id) = call_event_ids.get(&call_id) else {
            continue;
        };
        change.event_id = event_id.clone();
        let key = (
            event_id.clone(),
            change.path.clone(),
            change.additions,
            change.deletions,
        );
        if seen_result_changes.insert(key) {
            session.push_file_change(change);
        }
    }

    if session.id.is_empty() {
        session.id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("claude-session")
            .to_string();
    }
    session.finalize();
    Ok(session)
}

fn parse_line(index: usize, line: &str) -> Option<ParsedLine> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let entry: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(err) => {
            return Some(ParsedLine {
                events: vec![TraceEvent::new(
                    format!("line-{index}"),
                    EventKind::Error {
                        message: format!("invalid JSON on line {}: {err}", index + 1),
                    },
                )],
                ..Default::default()
            });
        }
    };

    let mut parsed = ParsedLine {
        ts: entry.get("timestamp").and_then(|v| {
            v.as_str()
                .and_then(parse_timestamp)
                .or_else(|| v.as_i64().map(|n| if n < 100_000_000_000 { n * 1000 } else { n }))
        }),
        sidechain: entry
            .get("isSidechain")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        session_id: entry
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_string),
        cwd: entry
            .get("cwd")
            .and_then(Value::as_str)
            .map(PathBuf::from),
        duration_ms: entry.get("durationMs").and_then(Value::as_u64),
        ..Default::default()
    };

    let uuid = entry
        .get("uuid")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("line-{index}"));
    let entry_type = entry.get("type").and_then(Value::as_str).unwrap_or("");

    match entry_type {
        "summary" => {
            parsed.title = entry
                .get("summary")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        "custom-title" => {
            parsed.title = entry
                .get("customTitle")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        "user" => parse_user_entry(&entry, &uuid, &mut parsed),
        "assistant" => parse_assistant_entry(&entry, &uuid, &mut parsed),
        "system" => {
            let is_error = entry.get("level").and_then(Value::as_str) == Some("error")
                || entry.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true)
                || entry
                    .get("subtype")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.contains("error"));
            if is_error {
                let message = entry
                    .get("message")
                    .map(content_text)
                    .filter(|m| !m.is_empty())
                    .or_else(|| entry.get("content").map(content_text))
                    .unwrap_or_else(|| "Claude Code reported an error".into());
                parsed.events.push(
                    TraceEvent::new(format!("{uuid}:err"), EventKind::Error { message })
                        .with_raw(entry.clone()),
                );
            }
        }
        _ => {}
    }
    Some(parsed)
}

fn parse_user_entry(entry: &Value, uuid: &str, parsed: &mut ParsedLine) {
    let content = entry
        .get("message")
        .and_then(|m| m.get("content"))
        .cloned()
        .unwrap_or(Value::Null);
    let tool_use_result = entry.get("toolUseResult");

    match &content {
        Value::String(text) => {
            if !text.trim().is_empty() {
                parsed.events.push(
                    TraceEvent::new(
                        format!("{uuid}:b0"),
                        EventKind::UserPrompt { text: text.clone() },
                    )
                    .with_raw(entry.clone()),
                );
            }
        }
        Value::Array(blocks) => {
            for (i, block) in blocks.iter().enumerate() {
                let block_type = block.get("type").and_then(Value::as_str).unwrap_or("");
                match block_type {
                    "tool_result" => {
                        let call_id = block
                            .get("tool_use_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let output = block
                            .get("content")
                            .map(tool_output_text)
                            .unwrap_or_default();
                        let is_error = block
                            .get("is_error")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        parsed.events.push(
                            TraceEvent::new(
                                format!("{uuid}:r{i}"),
                                EventKind::ToolResult(ToolResult {
                                    call_id: call_id.clone(),
                                    output,
                                    is_error,
                                }),
                            )
                            .with_raw(block.clone()),
                        );
                        if let Some(tur) = tool_use_result {
                            parsed
                                .result_changes
                                .extend(file_changes_from_tool_use_result(&call_id, tur));
                        }
                    }
                    "text" => {
                        let text = block
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if !text.trim().is_empty() {
                            parsed.events.push(
                                TraceEvent::new(
                                    format!("{uuid}:b{i}"),
                                    EventKind::UserPrompt {
                                        text: text.to_string(),
                                    },
                                )
                                .with_raw(block.clone()),
                            );
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn parse_assistant_entry(entry: &Value, uuid: &str, parsed: &mut ParsedLine) {
    let message = entry.get("message").cloned().unwrap_or(Value::Null);
    parsed.model = message
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            entry
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    if let Some(usage) = message.get("usage") {
        parsed.usage = claude_usage(usage);
        parsed.usage_key = message
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| Some(format!("uuid:{uuid}")));
    }

    let content = message.get("content").cloned().unwrap_or(Value::Null);
    match content {
        Value::String(text) => {
            if !text.trim().is_empty() {
                parsed.events.push(
                    TraceEvent::new(
                        format!("{uuid}:b0"),
                        EventKind::AssistantMessage { text },
                    )
                    .with_raw(entry.clone()),
                );
            }
        }
        Value::Array(blocks) => {
            for (i, block) in blocks.iter().enumerate() {
                let block_type = block.get("type").and_then(Value::as_str).unwrap_or("");
                match block_type {
                    "text" => {
                        let text = block
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if !text.trim().is_empty() {
                            parsed.events.push(
                                TraceEvent::new(
                                    format!("{uuid}:b{i}"),
                                    EventKind::AssistantMessage {
                                        text: text.to_string(),
                                    },
                                )
                                .with_raw(block.clone()),
                            );
                        }
                    }
                    "thinking" | "redacted_thinking" => {
                        let text = block
                            .get("thinking")
                            .and_then(Value::as_str)
                            .unwrap_or("[redacted thinking]");
                        parsed.events.push(
                            TraceEvent::new(
                                format!("{uuid}:b{i}"),
                                EventKind::AssistantThought {
                                    text: text.to_string(),
                                },
                            )
                            .with_raw(block.clone()),
                        );
                    }
                    "tool_use" => {
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("tool")
                            .to_string();
                        let call_id = block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let input = block.get("input").cloned().unwrap_or(Value::Null);
                        let kind = ToolKind::from_name(&name);
                        let summary = summarize_tool_input(kind, &input);
                        parsed.changes.extend(file_changes_from_tool_input(
                            &call_id,
                            kind,
                            &input,
                        ));
                        parsed.events.push(
                            TraceEvent::new(
                                format!("{uuid}:t{i}"),
                                EventKind::ToolCall(ToolCall {
                                    call_id,
                                    name,
                                    kind,
                                    input,
                                    summary,
                                }),
                            )
                            .with_raw(block.clone()),
                        );
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn claude_usage(usage: &Value) -> TokenUsage {
    let n = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let mut cache_write = n("cache_creation_input_tokens");
    if cache_write == 0 {
        if let Some(details) = usage.get("cache_creation").and_then(Value::as_object) {
            cache_write = details.values().filter_map(Value::as_u64).sum();
        }
    }
    TokenUsage {
        input: n("input_tokens"),
        output: n("output_tokens"),
        cache_read: n("cache_read_input_tokens"),
        cache_write,
        reasoning: 0,
    }
}

fn file_changes_from_tool_input(
    call_id: &str,
    kind: ToolKind,
    input: &Value,
) -> Vec<FileChange> {
    let path = input
        .get("file_path")
        .or_else(|| input.get("path"))
        .and_then(Value::as_str);
    let Some(path) = path else {
        return Vec::new();
    };
    match kind {
        ToolKind::FileEdit => {
            if let Some(edits) = input.get("edits").and_then(Value::as_array) {
                return edits
                    .iter()
                    .filter_map(|edit| {
                        let old = edit.get("old_string").and_then(Value::as_str)?;
                        let new = edit.get("new_string").and_then(Value::as_str)?;
                        Some(FileChange::from_edit(call_id, path, old, new))
                    })
                    .collect();
            }
            match (
                input.get("old_string").and_then(Value::as_str),
                input.get("new_string").and_then(Value::as_str),
            ) {
                (Some(old), Some(new)) => vec![FileChange::from_edit(call_id, path, old, new)],
                _ => Vec::new(),
            }
        }
        ToolKind::FileWrite => input
            .get("content")
            .and_then(Value::as_str)
            .map(|content| vec![FileChange::from_write(call_id, path, content)])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Claude Code attaches a rich `toolUseResult` to tool-result lines. Prefer it:
/// it has the full old/new strings (or a structured patch) instead of fragments.
fn file_changes_from_tool_use_result(call_id: &str, tur: &Value) -> Vec<FileChange> {
    let Some(obj) = tur.as_object() else {
        return Vec::new();
    };
    let path = obj
        .get("filePath")
        .or_else(|| obj.get("path"))
        .and_then(Value::as_str);
    let Some(path) = path else {
        return Vec::new();
    };
    if let (Some(old), Some(new)) = (
        obj.get("oldString").and_then(Value::as_str),
        obj.get("newString").and_then(Value::as_str),
    ) {
        return vec![FileChange::from_edit(call_id, path, old, new)];
    }
    if let Some(content) = obj.get("content").and_then(Value::as_str) {
        return vec![FileChange::from_write(call_id, path, content)];
    }
    if let Some(hunks) = obj.get("structuredPatch").and_then(Value::as_array) {
        let mut patch = String::new();
        patch.push_str(&format!("--- a/{path}\n+++ b/{path}\n"));
        for hunk in hunks {
            let old_start = hunk.get("oldStart").and_then(Value::as_i64).unwrap_or(0);
            let old_lines = hunk.get("oldLines").and_then(Value::as_i64).unwrap_or(0);
            let new_start = hunk.get("newStart").and_then(Value::as_i64).unwrap_or(0);
            let new_lines = hunk.get("newLines").and_then(Value::as_i64).unwrap_or(0);
            patch.push_str(&format!(
                "@@ -{old_start},{old_lines} +{new_start},{new_lines} @@\n"
            ));
            if let Some(lines) = hunk.get("lines").and_then(Value::as_array) {
                for line in lines.iter().filter_map(Value::as_str) {
                    patch.push_str(line);
                    patch.push('\n');
                }
            }
        }
        return vec![FileChange::from_patch(call_id, path, patch)];
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::pricing::estimate_cost;

    const SAMPLE: &str = r#"{"type":"summary","summary":"Refactor parser","leafUuid":"u-sum"}
{"parentUuid":null,"isSidechain":false,"cwd":"/work/proj","sessionId":"sess-1","type":"user","message":{"role":"user","content":"Fix the parser"},"uuid":"u1","timestamp":"2025-01-01T10:00:00Z"}
{"parentUuid":"u1","isSidechain":false,"sessionId":"sess-1","type":"assistant","message":{"id":"m1","model":"claude-sonnet-4-20250514","role":"assistant","content":[{"type":"thinking","thinking":"Let me look"},{"type":"text","text":"I will read the file"},{"type":"tool_use","id":"tool-1","name":"Read","input":{"file_path":"/work/proj/src/lib.rs"}}],"usage":{"input_tokens":100,"output_tokens":50,"cache_read_input_tokens":900,"cache_creation_input_tokens":10}},"uuid":"u2","timestamp":"2025-01-01T10:00:05Z"}
{"parentUuid":"u2","isSidechain":false,"sessionId":"sess-1","type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tool-1","content":"fn main() {}"}]},"uuid":"u3","timestamp":"2025-01-01T10:00:06Z"}
{"parentUuid":"u3","isSidechain":true,"sessionId":"sess-1","type":"assistant","message":{"id":"m2","model":"claude-sonnet-4-20250514","role":"assistant","content":[{"type":"tool_use","id":"tool-2","name":"Task","input":{"description":"explore repo","subagent_type":"Explore"}}],"usage":{"input_tokens":10,"output_tokens":5}},"uuid":"u4","timestamp":"2025-01-01T10:00:07Z"}
{"parentUuid":"u4","isSidechain":true,"sessionId":"sess-1","type":"assistant","message":{"id":"m3","model":"claude-sonnet-4-20250514","role":"assistant","content":[{"type":"text","text":"Found it"}],"usage":{"input_tokens":5,"output_tokens":2}},"uuid":"u5","timestamp":"2025-01-01T10:00:08Z"}
{"parentUuid":"u5","isSidechain":false,"sessionId":"sess-1","type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tool-2","content":"Agent finished"}]},"uuid":"u6","timestamp":"2025-01-01T10:00:09Z"}
{"parentUuid":"u6","isSidechain":false,"sessionId":"sess-1","type":"assistant","message":{"id":"m4","model":"claude-sonnet-4-20250514","role":"assistant","content":[{"type":"tool_use","id":"tool-3","name":"Edit","input":{"file_path":"/work/proj/src/lib.rs","old_string":"fn main() {}","new_string":"fn main() { run(); }"}}],"usage":{"input_tokens":20,"output_tokens":10}},"uuid":"u7","timestamp":"2025-01-01T10:00:10Z"}
{"parentUuid":"u7","isSidechain":false,"sessionId":"sess-1","type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tool-3","content":"ok"}]},"toolUseResult":{"filePath":"/work/proj/src/lib.rs","oldString":"fn main() {}","newString":"fn main() { run(); }"},"uuid":"u8","timestamp":"2025-01-01T10:00:11Z"}
"#;

    #[test]
    fn detects_claude_sample() {
        let parser = ClaudeParser;
        let source = TraceSource::new("/tmp/session.jsonl");
        let score = parser.detect(&source, SAMPLE);
        assert!(score > 0.8, "score was {score}");
    }

    #[test]
    fn parses_events_and_metadata() {
        let session = parse_str(Path::new("/tmp/sess-1.jsonl"), SAMPLE).unwrap();
        assert_eq!(session.id, "sess-1");
        assert_eq!(session.title.as_deref(), Some("Refactor parser"));
        assert_eq!(session.model.as_deref(), Some("claude-sonnet-4-20250514"));
        assert_eq!(session.cwd.as_deref(), Some(Path::new("/work/proj")));
        assert_eq!(session.step_count(), 10);
        assert_eq!(session.duration_ms(), Some(11_000));
        // 100+50+900+10 + 10+5 + 5+2 + 20+10
        assert_eq!(session.usage.input, 135);
        assert_eq!(session.usage.output, 67);
        assert_eq!(session.usage.cache_read, 900);
        assert_eq!(session.usage.cache_write, 10);
        assert!((session.cost_usd - estimate_cost(session.model.as_deref(), session.usage)).abs() < 1e-9);
    }

    #[test]
    fn nests_tool_results_and_sidechains() {
        let session = parse_str(Path::new("/tmp/sess-1.jsonl"), SAMPLE).unwrap();
        let depths = session.depths();
        // result of tool-1 is nested under the Read call
        let read_idx = session
            .events
            .iter()
            .position(|e| matches!(&e.kind, EventKind::ToolCall(c) if c.call_id == "tool-1"))
            .unwrap();
        let read_result_idx = session
            .events
            .iter()
            .position(|e| matches!(&e.kind, EventKind::ToolResult(r) if r.call_id == "tool-1"))
            .unwrap();
        assert_eq!(depths[read_idx], 0);
        assert_eq!(depths[read_result_idx], 1);
        // sidechain assistant event is nested under the Task call
        let task_idx = session
            .events
            .iter()
            .position(|e| matches!(&e.kind, EventKind::ToolCall(c) if c.call_id == "tool-2"))
            .unwrap();
        let side_idx = session
            .events
            .iter()
            .position(|e| matches!(&e.kind, EventKind::AssistantMessage { text } if text == "Found it"))
            .unwrap();
        assert_eq!(depths[side_idx], depths[task_idx] + 1);
    }

    #[test]
    fn extracts_file_changes_without_duplicates() {
        let session = parse_str(Path::new("/tmp/sess-1.jsonl"), SAMPLE).unwrap();
        // Read produces none, Edit produces exactly one (deduped by path).
        assert_eq!(session.file_changes.len(), 1);
        let change = &session.file_changes[0];
        assert_eq!(change.path, PathBuf::from("/work/proj/src/lib.rs"));
        assert_eq!(change.additions, 1);
        assert_eq!(change.deletions, 1);
        assert!(change.unified_diff().contains("+fn main() { run(); }"));
    }

    #[test]
    fn invalid_json_becomes_error_event() {
        let session = parse_str(Path::new("/tmp/x.jsonl"), "{not json}\n").unwrap();
        assert_eq!(session.error_count(), 1);
        assert!(matches!(&session.events[0].kind, EventKind::Error { .. }));
    }

    #[test]
    fn dedupes_repeated_message_usage() {
        let repeated = r#"{"type":"assistant","sessionId":"s","uuid":"a1","message":{"id":"same","model":"claude-sonnet-4","content":[{"type":"text","text":"hi"}],"usage":{"input_tokens":10,"output_tokens":2}},"timestamp":"2025-01-01T00:00:00Z"}
{"type":"assistant","sessionId":"s","uuid":"a2","message":{"id":"same","model":"claude-sonnet-4","content":[{"type":"text","text":"hi again"}],"usage":{"input_tokens":10,"output_tokens":2}},"timestamp":"2025-01-01T00:00:01Z"}
"#;
        let session = parse_str(Path::new("/tmp/x.jsonl"), repeated).unwrap();
        assert_eq!(session.usage.input, 10);
        assert_eq!(session.usage.output, 2);
    }
}
