//! Parser for Codex CLI transcripts and generic OpenAI Responses dumps.
//!
//! Codex writes JSONL lines of `session_meta`, `turn_context`, `response_item`
//! and `event_msg`. Generic Responses API dumps (a response object with an
//! `output` array, or JSONL of response items) are handled by the same parser.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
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

pub struct CodexParser;

impl TraceParser for CodexParser {
    fn id(&self) -> ParserId {
        ParserId::Codex
    }

    fn detect(&self, source: &TraceSource, sample: &str) -> f32 {
        let mut score = 0.0f32;
        if source.path.is_dir() && find_newest_with_ext(&source.path, "jsonl").is_some() {
            score += 0.1;
        }
        if sample.contains("\"session_meta\"")
            || sample.contains("\"response_item\"")
            || sample.contains("codex_cli_rs")
        {
            score += 0.6;
        }
        if sample.contains("\"function_call\"") || sample.contains("\"function_call_output\"") {
            score += 0.2;
        }
        if sample.contains("\"input_tokens\"")
            && (sample.contains("\"cached_input_tokens\"") || sample.contains("\"output_tokens\""))
        {
            score += 0.15;
        }
        if sample.contains("\"output_text\"") || sample.contains("\"reasoning_text\"") {
            score += 0.1;
        }
        // A whole Responses API document (pretty JSON, not JSONL).
        if let Ok(value) = serde_json::from_str::<Value>(sample.trim()) {
            if value.is_array() || value.get("output").is_some() || value.get("usage").is_some() {
                score += 0.3;
            }
        }
        score.min(1.0)
    }

    fn parse(&self, source: &TraceSource) -> Result<Session> {
        let path = resolve_input(&source.path)?;
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading Codex transcript {}", path.display()))?;
        // A whole document that parses as one JSON value is either a Responses
        // dump or a single JSONL record; otherwise treat it as JSONL.
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            let is_response = value.is_array()
                || value.get("output").is_some()
                || value.get("response").is_some()
                || value.get("usage").is_some();
            if is_response {
                return parse_responses_json(&path, &value);
            }
        }
        parse_codex_jsonl(&path, &text)
    }
}

fn resolve_input(path: &Path) -> Result<PathBuf> {
    if path.is_dir() {
        find_newest_with_ext(path, "jsonl")
            .or_else(|| find_newest_with_ext(path, "json"))
            .with_context(|| format!("no Codex .jsonl transcript found under {}", path.display()))
    } else {
        Ok(path.to_path_buf())
    }
}

#[derive(Default)]
struct ParsedLine {
    events: Vec<TraceEvent>,
    changes: Vec<FileChange>,
    usage_total: Option<TokenUsage>,
    usage_last: Option<TokenUsage>,
    model: Option<String>,
    session_id: Option<String>,
    cwd: Option<PathBuf>,
    ts: Option<i64>,
    is_response_item: bool,
    is_event_msg: bool,
    event_msg_type: Option<String>,
}

fn parse_codex_jsonl(path: &Path, text: &str) -> Result<Session> {
    let lines: Vec<&str> = text.lines().collect();
    let parsed: Vec<Option<ParsedLine>> = lines
        .par_iter()
        .enumerate()
        .map(|(index, line)| parse_codex_line(index, line))
        .collect();
    let has_response_items = parsed
        .iter()
        .flatten()
        .any(|line| line.is_response_item);

    let mut session = Session::new(String::new(), SessionSource::Codex);
    session.source_path = Some(path.to_path_buf());

    let mut call_event_ids: HashMap<String, String> = HashMap::new();
    let mut pending_results: Vec<(usize, String)> = Vec::new();
    let mut fallback_usage = TokenUsage::ZERO;
    let mut final_total: Option<TokenUsage> = None;

    for line in parsed.into_iter().flatten() {
        if let Some(id) = line.session_id {
            if session.id.is_empty() {
                session.id = id;
            }
        }
        if session.cwd.is_none() {
            session.cwd = line.cwd;
        }
        if session.model.is_none() {
            session.model = line.model;
        }

        // Prefer structured response items over duplicated event_msg text.
        if has_response_items
            && line.is_event_msg
            && matches!(
                line.event_msg_type.as_deref(),
                Some("agent_message" | "agent_reasoning" | "user_message")
            )
        {
            continue;
        }

        if let Some(total) = line.usage_total {
            final_total = Some(total);
        }
        if let Some(last) = line.usage_last {
            fallback_usage.add_assign(last);
            attach_usage_to_last_event(&mut session.events, last);
        }

        for mut event in line.events {
            if event.timestamp_ms.is_none() {
                event.timestamp_ms = line.ts;
            }
            let event_index = session.events.len();
            let mut pending_call: Option<String> = None;
            match &event.kind {
                EventKind::ToolCall(call) => {
                    call_event_ids.insert(call.call_id.clone(), event.id.clone());
                }
                EventKind::ToolResult(result) => {
                    if let Some(call_event) = call_event_ids.get(&result.call_id) {
                        event.parent_id = Some(call_event.clone());
                    } else {
                        pending_call = Some(result.call_id.clone());
                    }
                }
                _ => {}
            }
            session.push_event(event);
            if let Some(call_id) = pending_call {
                pending_results.push((event_index, call_id));
            }
        }
        for mut change in line.changes {
            if let Some(event_id) = call_event_ids.get(&change.event_id) {
                change.event_id = event_id.clone();
            }
            session.push_file_change(change);
        }
    }

    for (index, call_id) in pending_results {
        if let (Some(event), Some(call_event)) =
            (session.events.get_mut(index), call_event_ids.get(&call_id))
        {
            event.parent_id = Some(call_event.clone());
        }
    }

    session.usage = final_total.unwrap_or(fallback_usage);
    if session.id.is_empty() {
        session.id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("codex-session")
            .to_string();
    }
    session.finalize();
    Ok(session)
}

fn attach_usage_to_last_event(events: &mut [TraceEvent], usage: TokenUsage) {
    for event in events.iter_mut().rev() {
        if event.usage.is_zero()
            && matches!(
                event.kind,
                EventKind::AssistantMessage { .. }
                    | EventKind::AssistantThought { .. }
                    | EventKind::ToolCall(_)
                    | EventKind::ToolResult(_)
            )
        {
            event.usage = usage;
            return;
        }
    }
}

fn parse_codex_line(index: usize, line: &str) -> Option<ParsedLine> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let entry: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(err) => {
            return Some(ParsedLine {
                events: vec![TraceEvent::new(
                    format!("codex-line-{index}"),
                    EventKind::Error {
                        message: format!("invalid JSON on line {}: {err}", index + 1),
                    },
                )],
                ..Default::default()
            });
        }
    };
    let line_type = entry.get("type").and_then(Value::as_str).unwrap_or("");
    let ts = entry.get("timestamp").and_then(|v| {
        v.as_str()
            .and_then(parse_timestamp)
            .or_else(|| v.as_i64().map(|n| if n < 100_000_000_000 { n * 1000 } else { n }))
    });
    let mut parsed = ParsedLine {
        ts,
        ..Default::default()
    };

    match line_type {
        "session_meta" => {
            let payload = entry.get("payload").unwrap_or(&Value::Null);
            parsed.session_id = payload.get("id").and_then(Value::as_str).map(str::to_string);
            parsed.cwd = payload
                .get("cwd")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            parsed.model = payload
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        "turn_context" => {
            let payload = entry.get("payload").unwrap_or(&Value::Null);
            parsed.cwd = payload
                .get("cwd")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            parsed.model = payload
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        "response_item" => {
            parsed.is_response_item = true;
            let payload = entry.get("payload").unwrap_or(&Value::Null);
            parse_response_item(
                payload,
                &format!("codex-{index}"),
                parsed.ts,
                &mut parsed.events,
                &mut parsed.changes,
            );
        }
        "event_msg" => {
            parsed.is_event_msg = true;
            let payload = entry.get("payload").unwrap_or(&Value::Null);
            let msg_type = payload
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            parsed.event_msg_type = Some(msg_type.clone());
            match msg_type.as_str() {
                "token_count" => {
                    let info = payload.get("info").unwrap_or(&Value::Null);
                    if let Some(total) = info.get("total_token_usage") {
                        parsed.usage_total = Some(openai_usage(total));
                    }
                    if let Some(last) = info.get("last_token_usage") {
                        parsed.usage_last = Some(openai_usage(last));
                    }
                    if parsed.usage_total.is_none() && parsed.usage_last.is_none() {
                        parsed.usage_last = Some(openai_usage(info));
                    }
                }
                "agent_message" | "agent_reasoning" | "user_message" => {
                    let text = payload
                        .get("message")
                        .or_else(|| payload.get("text"))
                        .map(content_text)
                        .unwrap_or_default();
                    if !text.trim().is_empty() {
                        let kind = if msg_type == "user_message" {
                            EventKind::UserPrompt { text }
                        } else if msg_type == "agent_reasoning" {
                            EventKind::AssistantThought { text }
                        } else {
                            EventKind::AssistantMessage { text }
                        };
                        parsed.events.push(
                            TraceEvent::new(format!("codex-{index}:text"), kind)
                                .with_timestamp(parsed.ts)
                                .with_raw(payload.clone()),
                        );
                    }
                }
                "error" | "stream_error" => {
                    let message = payload
                        .get("message")
                        .map(content_text)
                        .filter(|m| !m.is_empty())
                        .unwrap_or_else(|| "Codex reported an error".into());
                    parsed.events.push(
                        TraceEvent::new(
                            format!("codex-{index}:err"),
                            EventKind::Error { message },
                        )
                        .with_timestamp(parsed.ts)
                        .with_raw(payload.clone()),
                    );
                }
                "patch_apply_begin" => {
                    if let Some(changes) = payload.get("changes").and_then(Value::as_object) {
                        for (path, stats) in changes {
                            let additions = stats
                                .get("add")
                                .or_else(|| stats.get("additions"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0) as usize;
                            let deletions = stats
                                .get("del")
                                .or_else(|| stats.get("deletions"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0) as usize;
                            parsed.changes.push(FileChange {
                                event_id: String::new(),
                                path: PathBuf::from(path),
                                before: None,
                                after: None,
                                patch: None,
                                additions,
                                deletions,
                            });
                        }
                    }
                }
                "turn_diff" => {
                    if let Some(diff) = payload.get("unified_diff").and_then(Value::as_str) {
                        parsed.changes.push(FileChange::from_patch(
                            String::new(),
                            "(turn)",
                            diff,
                        ));
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    Some(parsed)
}

fn parse_response_item(
    item: &Value,
    id_prefix: &str,
    ts: Option<i64>,
    events: &mut Vec<TraceEvent>,
    changes: &mut Vec<FileChange>,
) {
    let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
    match item_type {
        "message" => {
            let role = item.get("role").and_then(Value::as_str).unwrap_or("");
            let text = item
                .get("content")
                .map(content_text)
                .unwrap_or_default();
            if text.trim().is_empty() {
                return;
            }
            let kind = if role == "user" {
                EventKind::UserPrompt { text }
            } else {
                EventKind::AssistantMessage { text }
            };
            events.push(
                TraceEvent::new(format!("{id_prefix}:msg"), kind)
                    .with_timestamp(ts)
                    .with_raw(item.clone()),
            );
        }
        "reasoning" => {
            let text = item
                .get("summary")
                .map(content_text)
                .filter(|t| !t.is_empty())
                .or_else(|| item.get("content").map(content_text))
                .unwrap_or_default();
            if !text.trim().is_empty() {
                events.push(
                    TraceEvent::new(
                        format!("{id_prefix}:reason"),
                        EventKind::AssistantThought { text },
                    )
                    .with_timestamp(ts)
                    .with_raw(item.clone()),
                );
            }
        }
        "function_call" | "custom_tool_call" | "local_shell_call" | "web_search_call" => {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(match item_type {
                    "local_shell_call" => "shell",
                    "web_search_call" => "web_search",
                    _ => "tool",
                })
                .to_string();
            let call_id = item
                .get("call_id")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("{id_prefix}:call"));
            let input = item
                .get("arguments")
                .map(|args| {
                    args.as_str()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .unwrap_or_else(|| args.clone())
                })
                .or_else(|| item.get("action").cloned())
                .or_else(|| item.get("input").cloned())
                .unwrap_or(Value::Null);
            let kind = ToolKind::from_name(&name);
            let summary = summarize_tool_input(kind, &input);
            let event_id = format!("{id_prefix}:call-{call_id}");
            events.push(
                TraceEvent::new(
                    event_id.clone(),
                    EventKind::ToolCall(ToolCall {
                        call_id: call_id.clone(),
                        name: name.clone(),
                        kind,
                        input: input.clone(),
                        summary,
                    }),
                )
                .with_timestamp(ts)
                .with_raw(item.clone()),
            );
            if kind == ToolKind::Patch {
                let patch = input
                    .get("input")
                    .or_else(|| input.get("patch"))
                    .or_else(|| input.get("content"))
                    .and_then(Value::as_str);
                if let Some(patch) = patch {
                    changes.extend(parse_apply_patch(patch, &event_id));
                }
            }
        }
        "function_call_output" | "custom_tool_call_output" | "local_shell_call_output" => {
            let call_id = item
                .get("call_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let output = item
                .get("output")
                .map(tool_output_text)
                .unwrap_or_default();
            let is_error = item
                .pointer("/output/success")
                .and_then(Value::as_bool)
                == Some(false);
            events.push(
                TraceEvent::new(
                    format!("{id_prefix}:out-{call_id}"),
                    EventKind::ToolResult(ToolResult {
                        call_id,
                        output,
                        is_error,
                    }),
                )
                .with_timestamp(ts)
                .with_raw(item.clone()),
            );
        }
        _ => {}
    }
}

fn openai_usage(value: &Value) -> TokenUsage {
    let n = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
    let input = n("input_tokens");
    let cached = value
        .pointer("/input_tokens_details/cached_tokens")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| n("cached_input_tokens"));
    let output = n("output_tokens");
    let reasoning = value
        .pointer("/output_tokens_details/reasoning_tokens")
        .and_then(Value::as_u64)
        .unwrap_or_else(|| n("reasoning_output_tokens"));
    TokenUsage {
        input: input.saturating_sub(cached),
        output,
        cache_read: cached,
        cache_write: 0,
        reasoning,
    }
}

/// Splits an `*** Begin Patch` payload into per-file changes.
fn parse_apply_patch(patch: &str, event_id: &str) -> Vec<FileChange> {
    let mut changes = Vec::new();
    let mut current: Option<(String, Vec<&str>, char)> = None;
    let flush = |current: &mut Option<(String, Vec<&str>, char)>, out: &mut Vec<FileChange>| {
        let Some((path, body, directive)) = current.take() else {
            return;
        };
        match directive {
            'a' => {
                let content = body
                    .iter()
                    .filter_map(|l| l.strip_prefix('+'))
                    .collect::<Vec<_>>()
                    .join("\n");
                out.push(FileChange::from_write(event_id, &path, content));
            }
            _ => {
                let mut text = format!("--- a/{path}\n+++ b/{path}\n");
                for line in body {
                    text.push_str(line);
                    text.push('\n');
                }
                out.push(FileChange::from_patch(event_id, &path, text));
            }
        }
    };
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("*** Update File: ") {
            flush(&mut current, &mut changes);
            current = Some((rest.trim().to_string(), Vec::new(), 'u'));
        } else if let Some(rest) = line.strip_prefix("*** Add File: ") {
            flush(&mut current, &mut changes);
            current = Some((rest.trim().to_string(), Vec::new(), 'a'));
        } else if let Some(rest) = line.strip_prefix("*** Delete File: ") {
            flush(&mut current, &mut changes);
            current = Some((rest.trim().to_string(), Vec::new(), 'd'));
        } else if line.starts_with("*** ") {
            flush(&mut current, &mut changes);
        } else if let Some((_, body, _)) = current.as_mut() {
            body.push(line);
        }
    }
    flush(&mut current, &mut changes);
    changes
}

// ---------------------------------------------------------------------------
// Generic OpenAI Responses JSON
// ---------------------------------------------------------------------------

fn parse_responses_json(path: &Path, value: &Value) -> Result<Session> {
    // Collect response objects: a single response, an array of responses, or an
    // array of response items.
    let mut responses: Vec<&Value> = Vec::new();
    match value {
        Value::Array(items) => {
            let all_items = items.iter().all(|item| {
                item.get("output").is_none()
                    && item.get("response").is_none()
                    && item.get("type").is_some()
            });
            if all_items {
                responses.extend(items.iter());
            } else {
                for item in items {
                    responses.push(item.get("response").unwrap_or(item));
                }
            }
        }
        Value::Object(map) => {
            if let Some(response) = map.get("response") {
                responses.push(response);
            } else if map.contains_key("output") || map.contains_key("usage") {
                responses.push(value);
            } else if let Some(items) = map.get("items").and_then(Value::as_array) {
                responses.extend(items.iter());
            } else {
                responses.push(value);
            }
        }
        _ => bail!("unsupported OpenAI Responses JSON shape in {}", path.display()),
    }

    let mut session = Session::new(
        path.file_stem().and_then(|s| s.to_str()).unwrap_or("responses"),
        SessionSource::Codex,
    );
    session.source_path = Some(path.to_path_buf());
    let mut call_event_ids: HashMap<String, String> = HashMap::new();
    let mut pending_results: Vec<(usize, String)> = Vec::new();

    for (index, response) in responses.iter().enumerate() {
        let looks_like_response = response.get("output").is_some()
            || response.get("usage").is_some()
            || response.get("object").and_then(Value::as_str) == Some("response");
        if looks_like_response {
            if let Some(id) = response.get("id").and_then(Value::as_str) {
                session.id = id.to_string();
            }
        }
        if session.model.is_none() {
            session.model = response
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        if let Some(usage) = response.get("usage") {
            session.usage.add_assign(openai_usage(usage));
        }
        let ts = response
            .get("created_at")
            .and_then(|v| v.as_i64().map(|n| if n < 100_000_000_000 { n * 1000 } else { n }));
        let mut events = Vec::new();
        let mut changes = Vec::new();
        if let Some(output) = response.get("output").and_then(Value::as_array) {
            for item in output {
                parse_response_item(item, &format!("resp-{index}"), ts, &mut events, &mut changes);
            }
        } else {
            parse_response_item(
                response,
                &format!("resp-{index}"),
                ts,
                &mut events,
                &mut changes,
            );
        }
        for mut event in events {
            match &event.kind {
                EventKind::ToolCall(call) => {
                    call_event_ids.insert(call.call_id.clone(), event.id.clone());
                }
                EventKind::ToolResult(result) => {
                    if let Some(call_event) = call_event_ids.get(&result.call_id) {
                        event.parent_id = Some(call_event.clone());
                    } else {
                        pending_results.push((session.events.len(), result.call_id.clone()));
                    }
                }
                _ => {}
            }
            session.events.push(event);
        }
        for mut change in changes {
            if let Some(event_id) = call_event_ids.get(&change.event_id) {
                change.event_id = event_id.clone();
            }
            session.push_file_change(change);
        }
    }
    for (index, call_id) in pending_results {
        if let (Some(event), Some(call_event)) =
            (session.events.get_mut(index), call_event_ids.get(&call_id))
        {
            event.parent_id = Some(call_event.clone());
        }
    }
    session.finalize();
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODEX: &str = r#"{"timestamp":"2025-01-01T10:00:00Z","type":"session_meta","payload":{"id":"codex-1","cwd":"/work","originator":"codex_cli_rs","model":"gpt-5-codex"}}
{"timestamp":"2025-01-01T10:00:01Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"List files"}]}}
{"timestamp":"2025-01-01T10:00:02Z","type":"response_item","payload":{"type":"reasoning","summary":[{"type":"summary_text","text":"I should run ls"}]}}
{"timestamp":"2025-01-01T10:00:03Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"ls\"]}","call_id":"call_1"}}
{"timestamp":"2025-01-01T10:00:04Z","type":"response_item","payload":{"type":"function_call_output","call_id":"call_1","output":"a.rs\nb.rs"}}
{"timestamp":"2025-01-01T10:00:05Z","type":"response_item","payload":{"type":"function_call","name":"apply_patch","arguments":"{\"input\":\"*** Begin Patch\\n*** Update File: src/a.rs\\n@@\\n-old\\n+new\\n*** End Patch\"}","call_id":"call_2"}}
{"timestamp":"2025-01-01T10:00:06Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"output_tokens":80,"reasoning_output_tokens":20},"last_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"output_tokens":80,"reasoning_output_tokens":20}}}}
{"timestamp":"2025-01-01T10:00:07Z","type":"event_msg","payload":{"type":"agent_message","message":"done"}}
"#;

    #[test]
    fn parses_codex_jsonl() {
        let session = parse_codex_jsonl(Path::new("/tmp/codex.jsonl"), CODEX).unwrap();
        assert_eq!(session.id, "codex-1");
        assert_eq!(session.model.as_deref(), Some("gpt-5-codex"));
        assert_eq!(session.cwd.as_deref(), Some(Path::new("/work")));
        // prompt, reasoning, call, result, call = 5 (event_msg agent_message skipped)
        assert_eq!(session.step_count(), 5);
        assert_eq!(session.usage.input, 600);
        assert_eq!(session.usage.cache_read, 400);
        assert_eq!(session.usage.output, 80);
        assert_eq!(session.usage.reasoning, 20);
        // tool result nested
        let depths = session.depths();
        let call = session
            .events
            .iter()
            .position(|e| matches!(&e.kind, EventKind::ToolCall(c) if c.call_id == "call_1"))
            .unwrap();
        let result = session
            .events
            .iter()
            .position(|e| matches!(&e.kind, EventKind::ToolResult(r) if r.call_id == "call_1"))
            .unwrap();
        assert_eq!(depths[result], depths[call] + 1);
        assert_eq!(session.file_changes.len(), 1);
        assert_eq!(session.file_changes[0].path, PathBuf::from("src/a.rs"));
        assert_eq!(session.file_changes[0].additions, 1);
        assert_eq!(session.file_changes[0].deletions, 1);
    }

    #[test]
    fn parses_generic_responses_json() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("response.json");
        std::fs::write(
            &file,
            r#"{
              "id": "resp_1",
              "model": "gpt-5",
              "output": [
                {"type":"message","role":"assistant","content":[{"type":"output_text","text":"Here you go"}]},
                {"type":"reasoning","summary":[{"type":"summary_text","text":"thinking"}]},
                {"type":"function_call","name":"shell","arguments":"{\"command\":[\"ls\"]}","call_id":"c1"},
                {"type":"function_call_output","call_id":"c1","output":"a.rs"}
              ],
              "usage": {"input_tokens": 100, "input_tokens_details": {"cached_tokens": 40}, "output_tokens": 25, "output_tokens_details": {"reasoning_tokens": 5}}
            }"#,
        )
        .unwrap();
        let parser = CodexParser;
        let session = parser
            .parse(&TraceSource::new(&file))
            .unwrap();
        assert_eq!(session.id, "resp_1");
        assert_eq!(session.model.as_deref(), Some("gpt-5"));
        assert_eq!(session.step_count(), 4);
        assert_eq!(session.usage.input, 60);
        assert_eq!(session.usage.cache_read, 40);
        assert_eq!(session.usage.output, 25);
        assert_eq!(session.usage.reasoning, 5);
    }

    #[test]
    fn detects_codex() {
        let parser = CodexParser;
        let score = parser.detect(&TraceSource::new("/tmp/c.jsonl"), CODEX);
        assert!(score > 0.8, "score {score}");
        assert_eq!(
            parser.detect(&TraceSource::new("/tmp/c.jsonl"), r#"{"foo":1}"#),
            0.0
        );
    }

    #[test]
    fn apply_patch_splits_files() {
        let patch = "*** Begin Patch\n*** Update File: a.txt\n@@\n-x\n+y\n*** Add File: b.txt\n+hello\n+world\n*** End Patch";
        let changes = parse_apply_patch(patch, "e1");
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].path, PathBuf::from("a.txt"));
        assert_eq!(changes[0].additions, 1);
        assert_eq!(changes[0].deletions, 1);
        assert_eq!(changes[1].path, PathBuf::from("b.txt"));
        assert_eq!(changes[1].additions, 2);
    }

    #[test]
    fn invalid_json_line_is_error_event() {
        let session = parse_codex_jsonl(Path::new("/tmp/x.jsonl"), "{oops}\n").unwrap();
        assert_eq!(session.error_count(), 1);
    }
}
