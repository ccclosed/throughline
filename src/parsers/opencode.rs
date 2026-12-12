//! Parser for OpenCode session stores.
//!
//! Supported inputs:
//! * the SQLite database (`opencode.db`) with the `session_v2` /
//!   `session_message` / `session_part` schema, or the older `session` /
//!   `message` / `part` schema
//! * the legacy JSON storage tree (`storage/session|message|part/**.json`)
//! * a JSON/JSONL export of a session (`{ "info": ..., "messages": [...] }`,
//!   `{ "session": ..., "messages": [...] }` or an array of messages)

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};

use crate::model::{
    EventKind, FileChange, Session, SessionSource, TokenUsage, ToolCall, ToolKind, ToolResult,
    TraceEvent, summarize_tool_input,
};
use crate::parsers::common::{
    find_files_with_ext, find_newest_with_ext, tool_output_text, value_timestamp,
};
use crate::parsers::{ParserId, TraceParser, TraceSource};

pub struct OpenCodeParser;

impl TraceParser for OpenCodeParser {
    fn id(&self) -> ParserId {
        ParserId::OpenCode
    }

    fn detect(&self, source: &TraceSource, sample: &str) -> f32 {
        let path = &source.path;
        let mut score = 0.0f32;
        if path.is_dir() {
            if path.join("opencode.db").is_file() || path.join("storage").is_dir() {
                score += 0.8;
            }
        }
        if path.file_name().and_then(|n| n.to_str()) == Some("opencode.db") {
            score += 0.6;
        }
        if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("db" | "sqlite" | "sqlite3")
        ) {
            score += 0.3;
        }
        if sample.contains("\"sessionID\"") {
            score += 0.4;
        }
        if sample.contains("\"messageID\"") {
            score += 0.1;
        }
        if sample.contains("\"providerID\"") && sample.contains("\"modelID\"") {
            score += 0.25;
        }
        if sample.contains("\"parts\"") && sample.contains("\"info\"") {
            score += 0.2;
        }
        if sample.contains("\"modelID\"") {
            score += 0.2;
        }
        if sample.contains("\"messages\"") {
            score += 0.1;
        }
        if sample.contains("session_v2") || sample.contains("session_part") {
            score += 0.3;
        }
        score.min(1.0)
    }

    fn parse(&self, source: &TraceSource) -> Result<Session> {
        parse_source(source)
    }
}

fn parse_source(source: &TraceSource) -> Result<Session> {
    let path = &source.path;
    if path.is_dir() {
        let db = path.join("opencode.db");
        if db.is_file() {
            return parse_sqlite(&db, source.session_id.as_deref());
        }
        let storage = path.join("storage");
        if storage.is_dir() {
            return parse_json_storage(&storage, source.session_id.as_deref());
        }
        if let Some(db) = find_files_with_ext(path, "db").into_iter().next() {
            return parse_sqlite(&db, source.session_id.as_deref());
        }
        if let Some(file) = find_newest_with_ext(path, "json") {
            return parse_json_file(&file, source.session_id.as_deref());
        }
        bail!(
            "no OpenCode database or JSON storage found under {}",
            path.display()
        );
    }
    match path.extension().and_then(|e| e.to_str()) {
        Some("db" | "sqlite" | "sqlite3") => parse_sqlite(path, source.session_id.as_deref()),
        Some("json") => parse_json_file(path, source.session_id.as_deref()),
        Some("jsonl") => parse_jsonl_export(path, source.session_id.as_deref()),
        _ => {
            if is_sqlite_file(path)? {
                parse_sqlite(path, source.session_id.as_deref())
            } else {
                parse_json_file(path, source.session_id.as_deref())
            }
        }
    }
}

fn is_sqlite_file(path: &Path) -> Result<bool> {
    let mut magic = [0u8; 16];
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    let read = file.read(&mut magic).unwrap_or(0);
    Ok(read == 16 && &magic == b"SQLite format 3\0")
}

// ---------------------------------------------------------------------------
// SQLite
// ---------------------------------------------------------------------------

fn open_db(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .with_context(|| format!("opening OpenCode database {}", path.display()))?;
    let _ = conn.busy_timeout(Duration::from_secs(2));
    Ok(conn)
}

fn table_exists(conn: &Connection, table: &str) -> bool {
    conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
        [table],
        |row| row.get::<_, i64>(0),
    )
    .map(|n| n > 0)
    .unwrap_or(false)
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info(\"{table}\")"))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn parse_sqlite(path: &Path, wanted: Option<&str>) -> Result<Session> {
    let conn = open_db(path)?;
    if table_exists(&conn, "session_v2") {
        parse_sqlite_v2(&conn, path, wanted)
    } else if table_exists(&conn, "session") {
        parse_sqlite_legacy(&conn, path, wanted)
    } else {
        bail!(
            "{} is a SQLite database but has no OpenCode session tables",
            path.display()
        )
    }
}

#[derive(Debug, Clone, Default)]
struct V2SessionRow {
    id: String,
    directory: Option<String>,
    title: Option<String>,
    cost: f64,
    usage: TokenUsage,
    model: Option<String>,
    time_created: Option<i64>,
    time_updated: Option<i64>,
}

fn model_from_json(text: Option<String>) -> Option<String> {
    let text = text?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| value.as_str().map(str::to_string))
}

fn sql_u64(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    Ok(row.get::<_, Option<i64>>(index)?.unwrap_or(0).max(0) as u64)
}

fn load_v2_session(conn: &Connection, id: &str) -> Result<V2SessionRow> {
    conn.query_row(
        "SELECT id, directory, title, cost, tokens_input, tokens_output, \
         tokens_reasoning, tokens_cache_read, tokens_cache_write, model, time_created, time_updated \
         FROM session_v2 WHERE id = ?1",
        [id],
        |row| {
            Ok(V2SessionRow {
                id: row.get(0)?,
                directory: row.get(1)?,
                title: row.get(2)?,
                cost: row.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
                usage: TokenUsage {
                    input: sql_u64(row, 4)?,
                    output: sql_u64(row, 5)?,
                    reasoning: sql_u64(row, 6)?,
                    cache_read: sql_u64(row, 7)?,
                    cache_write: sql_u64(row, 8)?,
                },
                model: model_from_json(row.get(9)?),
                time_created: row.get(10)?,
                time_updated: row.get(11)?,
            })
        },
    )
    .with_context(|| format!("session {id} not found in OpenCode database"))
}

fn pick_v2_session_id(conn: &Connection, wanted: Option<&str>) -> Result<String> {
    if let Some(wanted) = wanted {
        let found = conn
            .query_row(
                "SELECT id FROM session_v2 WHERE id = ?1 OR slug = ?1 \
                 ORDER BY time_updated DESC LIMIT 1",
                [wanted],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        return found.with_context(|| {
            format!("session '{wanted}' not found (pass a session id or slug)")
        });
    }
    conn.query_row(
        "SELECT id FROM session_v2 ORDER BY time_updated DESC LIMIT 1",
        [],
        |row| row.get::<_, String>(0),
    )
    .context("OpenCode database contains no sessions")
}

#[derive(Debug, Clone)]
struct PartRow {
    ordinal: i64,
    kind: String,
    call_id: Option<String>,
    data: String,
    time_created: i64,
}

#[derive(Debug, Clone)]
struct MessageRow {
    id: String,
    kind: String,
    data: String,
    time_created: i64,
}

#[derive(Default)]
struct Totals {
    /// Authoritative usage from `session_v2` rows (root + children).
    usage: TokenUsage,
    /// Sum of per-message usage, used when session rows lack totals.
    fallback_usage: TokenUsage,
    cost: f64,
    fallback_cost: f64,
    changes: Vec<FileChange>,
    model: Option<String>,
    title: Option<String>,
    cwd: Option<PathBuf>,
}

impl Totals {
    fn effective_usage(&self) -> TokenUsage {
        if self.usage.is_zero() {
            self.fallback_usage
        } else {
            self.usage
        }
    }

    fn effective_cost(&self) -> f64 {
        if self.cost > 0.0 {
            self.cost
        } else {
            self.fallback_cost
        }
    }
}

fn parse_sqlite_v2(conn: &Connection, path: &Path, wanted: Option<&str>) -> Result<Session> {
    let root_id = pick_v2_session_id(conn, wanted)?;
    let root = load_v2_session(conn, &root_id)?;

    let mut events = Vec::new();
    let mut totals = Totals::default();
    load_v2_events(conn, &root_id, 0, &mut events, &mut totals)?;

    // Chronological timeline; stable so equal timestamps keep DB order.
    events.sort_by_key(|event| event.timestamp_ms.unwrap_or(i64::MAX));

    let mut session = Session::new(root.id.clone(), SessionSource::OpenCode);
    session.title = root.title.clone();
    session.cwd = root.directory.as_deref().map(PathBuf::from);
    session.model = root.model.clone().or(totals.model.clone());
    session.source_path = Some(path.to_path_buf());
    session.started_at_ms = root.time_created.or_else(|| events.iter().filter_map(|e| e.timestamp_ms).min());
    session.ended_at_ms = root.time_updated.or_else(|| events.iter().filter_map(|e| e.timestamp_ms).max());
    session.usage = totals.effective_usage();
    session.cost_usd = totals.effective_cost();
    session.cost_reported = totals.cost > 0.0;
    session.file_changes = totals.changes;
    session.events = events;
    session.finalize();
    Ok(session)
}

fn load_v2_events(
    conn: &Connection,
    session_id: &str,
    depth: usize,
    out: &mut Vec<TraceEvent>,
    totals: &mut Totals,
) -> Result<()> {
    let row = load_v2_session(conn, session_id)?;
    totals.usage.add_assign(row.usage);
    totals.cost += row.cost;
    if totals.model.is_none() {
        totals.model = row.model.clone();
    }
    if totals.title.is_none() {
        totals.title = row.title.clone();
    }
    if totals.cwd.is_none() {
        totals.cwd = row.directory.as_deref().map(PathBuf::from);
    }

    let mut parts: HashMap<String, Vec<PartRow>> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT message_id, ordinal, type, call_id, data, time_created \
             FROM session_part WHERE session_id = ?1 ORDER BY message_id, ordinal",
        )?;
        let mut rows = stmt.query([session_id])?;
        while let Some(row) = rows.next()? {
            let message_id: String = row.get(0)?;
            parts.entry(message_id).or_default().push(PartRow {
                ordinal: row.get(1)?,
                kind: row.get(2)?,
                call_id: row.get(3)?,
                data: row.get(4)?,
                time_created: row.get(5)?,
            });
        }
    }

    let messages: Vec<MessageRow> = {
        let mut stmt = conn.prepare(
            "SELECT id, type, data, time_created FROM session_message \
             WHERE session_id = ?1 ORDER BY seq",
        )?;
        let rows = stmt.query_map([session_id], |row| {
            Ok(MessageRow {
                id: row.get(0)?,
                kind: row.get(1)?,
                data: row.get(2)?,
                time_created: row.get(3)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };

    for message in messages {
        let data: Value = serde_json::from_str(&message.data).unwrap_or(Value::Null);
        let message_usage = tokens_from_value(data.get("tokens"));
        let message_cost = data.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
        totals.fallback_usage.add_assign(message_usage);
        totals.fallback_cost += message_cost;

        let model = data
            .pointer("/model/id")
            .and_then(Value::as_str)
            .map(str::to_string);
        let ts = data
            .pointer("/time/created")
            .and_then(Value::as_i64)
            .or(Some(message.time_created));
        let first_event = out.len();

        match message.kind.as_str() {
            "user" => {
                let text = data
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| {
                        data.pointer("/metadata/displayText")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or_default();
                if !text.trim().is_empty() {
                    out.push(
                        TraceEvent::new(
                            format!("{}:user", message.id),
                            EventKind::UserPrompt { text },
                        )
                        .with_timestamp(ts)
                        .with_raw(data.clone()),
                    );
                }
            }
            "assistant" => {
                if let Some(rows) = parts.get(&message.id) {
                    for part in rows {
                        push_part_events(&message.id, part, out, totals);
                    }
                }
            }
            _ => {}
        }

        if !message_usage.is_zero() {
            if let Some(event) = out.get_mut(first_event) {
                event.usage = message_usage;
                if event.model.is_none() {
                    event.model = model;
                }
            }
        }
    }

    // Nested subagent sessions become SubagentSpawn nodes in the tree.
    if depth < 4 {
        let children: Vec<(String, Option<String>, i64)> = {
            let mut stmt = conn.prepare(
                "SELECT id, title, time_created FROM session_v2 \
                 WHERE parent_id = ?1 ORDER BY time_created",
            )?;
            let rows = stmt.query_map([session_id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (child_id, child_title, child_time) in children {
            let start = out.len();
            load_v2_events(conn, &child_id, depth + 1, out, totals)?;
            if out.len() == start {
                continue;
            }
            let spawn_id = format!("subagent-{child_id}");
            let title = child_title.unwrap_or_else(|| "subagent".into());
            let spawn = TraceEvent::new(
                spawn_id.clone(),
                EventKind::ToolCall(ToolCall {
                    call_id: child_id.clone(),
                    name: "agent".into(),
                    kind: ToolKind::SubagentSpawn,
                    input: json!({ "description": title, "session": child_id }),
                    summary: title,
                }),
            )
            .with_timestamp(Some(child_time));
            for event in &mut out[start..] {
                if event.parent_id.is_none() {
                    event.parent_id = Some(spawn_id.clone());
                }
            }
            out.insert(start, spawn);
        }
    }
    Ok(())
}

fn push_part_events(message_id: &str, part: &PartRow, out: &mut Vec<TraceEvent>, totals: &mut Totals) {
    let data: Value = serde_json::from_str(&part.data).unwrap_or(Value::Null);
    let part_type = data
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or(part.kind.as_str());
    let ts = data
        .pointer("/time/created")
        .and_then(Value::as_i64)
        .or(Some(part.time_created));
    let event_id = format!("{}:p{}", message_id, part.ordinal);

    match part_type {
        "text" => {
            let text = data.get("text").and_then(Value::as_str).unwrap_or_default();
            if !text.trim().is_empty() {
                out.push(
                    TraceEvent::new(event_id, EventKind::AssistantMessage { text: text.into() })
                        .with_timestamp(ts)
                        .with_raw(data),
                );
            }
        }
        "reasoning" => {
            let text = data.get("text").and_then(Value::as_str).unwrap_or_default();
            if !text.trim().is_empty() {
                out.push(
                    TraceEvent::new(event_id, EventKind::AssistantThought { text: text.into() })
                        .with_timestamp(ts)
                        .with_raw(data),
                );
            }
        }
        "tool" => {
            let name = data
                .get("name")
                .or_else(|| data.get("tool"))
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let call_id = data
                .get("id")
                .or_else(|| data.get("callID"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| part.call_id.clone())
                .unwrap_or_else(|| event_id.clone());
            let state = data.get("state").cloned().unwrap_or(Value::Null);
            let input = state.get("input").cloned().unwrap_or(Value::Null);
            let status = state.get("status").and_then(Value::as_str).unwrap_or("");
            let output = state
                .get("content")
                .map(tool_output_text)
                .or_else(|| state.get("output").map(tool_output_text))
                .unwrap_or_default();
            let exit_code = state.pointer("/metadata/exit").and_then(Value::as_i64);
            let is_error = status == "error" || exit_code.is_some_and(|code| code != 0);
            let kind = ToolKind::from_name(&name);
            let summary = summarize_tool_input(kind, &input);
            let created = ts;
            let completed = data
                .pointer("/time/completed")
                .and_then(Value::as_i64)
                .or_else(|| data.pointer("/time/ran").and_then(Value::as_i64));
            let duration = match (created, completed) {
                (Some(a), Some(b)) if b >= a => Some((b - a) as u64),
                _ => None,
            };

            let mut call_event = TraceEvent::new(
                event_id.clone(),
                EventKind::ToolCall(ToolCall {
                    call_id: call_id.clone(),
                    name,
                    kind,
                    input: input.clone(),
                    summary,
                }),
            )
            .with_timestamp(created)
            .with_raw(data.clone());
            call_event.duration_ms = duration;
            out.push(call_event);
            out.push(
                TraceEvent::new(
                    format!("{event_id}:result"),
                    EventKind::ToolResult(ToolResult {
                        call_id,
                        output,
                        is_error,
                    }),
                )
                .with_parent(Some(event_id.clone()))
                .with_timestamp(completed.or(created))
                .with_raw(data.clone()),
            );

            collect_part_file_changes(&event_id, kind, &input, &state, totals);
        }
        "subtask" => {
            let description = data
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("subagent")
                .to_string();
            out.push(
                TraceEvent::new(
                    event_id,
                    EventKind::ToolCall(ToolCall {
                        call_id: format!("subtask-{message_id}-{}", part.ordinal),
                        name: "agent".into(),
                        kind: ToolKind::SubagentSpawn,
                        input: data.clone(),
                        summary: description,
                    }),
                )
                .with_timestamp(ts)
                .with_raw(data),
            );
        }
        _ => {}
    }
}

fn collect_part_file_changes(
    event_id: &str,
    kind: ToolKind,
    input: &Value,
    state: &Value,
    totals: &mut Totals,
) {
    let path = input
        .get("path")
        .or_else(|| input.get("filePath"))
        .or_else(|| input.get("file_path"))
        .and_then(Value::as_str);
    if let Some(files) = state.pointer("/metadata/files").and_then(Value::as_array) {
        for file in files {
            let Some(path) = file.get("file").and_then(Value::as_str) else {
                continue;
            };
            if let Some(patch) = file.get("patch").and_then(Value::as_str) {
                let mut change = FileChange::from_patch(event_id.to_string(), path, patch);
                if let Some(additions) = file.get("additions").and_then(Value::as_u64) {
                    change.additions = additions as usize;
                }
                if let Some(deletions) = file.get("deletions").and_then(Value::as_u64) {
                    change.deletions = deletions as usize;
                }
                totals.changes.push(change);
            }
        }
    } else if let Some(path) = path {
        match kind {
            ToolKind::FileWrite => {
                if let Some(content) = input.get("content").and_then(Value::as_str) {
                    totals
                        .changes
                        .push(FileChange::from_write(event_id.to_string(), path, content));
                }
            }
            ToolKind::FileEdit => {
                let old = input
                    .get("oldString")
                    .or_else(|| input.get("old_string"))
                    .and_then(Value::as_str);
                let new = input
                    .get("newString")
                    .or_else(|| input.get("new_string"))
                    .and_then(Value::as_str);
                if let (Some(old), Some(new)) = (old, new) {
                    totals
                        .changes
                        .push(FileChange::from_edit(event_id.to_string(), path, old, new));
                }
            }
            _ => {}
        }
    }
}

fn tokens_from_value(value: Option<&Value>) -> TokenUsage {
    let Some(value) = value else {
        return TokenUsage::ZERO;
    };
    let n = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
    TokenUsage {
        input: n("input"),
        output: n("output"),
        reasoning: n("reasoning"),
        cache_read: value.pointer("/cache/read").and_then(Value::as_u64).unwrap_or(0),
        cache_write: value.pointer("/cache/write").and_then(Value::as_u64).unwrap_or(0),
    }
}

// ---------------------------------------------------------------------------
// Legacy SQLite schema (`session` / `message` / `part`)
// ---------------------------------------------------------------------------

fn parse_sqlite_legacy(conn: &Connection, path: &Path, wanted: Option<&str>) -> Result<Session> {
    let session_cols = table_columns(conn, "session")?;
    if !session_cols.iter().any(|c| c == "id") {
        bail!("legacy OpenCode `session` table has no id column");
    }
    let title_expr = if session_cols.iter().any(|c| c == "title") {
        "title"
    } else {
        "NULL"
    };
    let dir_expr = if session_cols.iter().any(|c| c == "directory") {
        "directory"
    } else {
        "NULL"
    };
    let order = if session_cols.iter().any(|c| c == "time_updated") {
        "time_updated DESC"
    } else if session_cols.iter().any(|c| c == "time_created") {
        "time_created DESC"
    } else {
        "rowid DESC"
    };
    let session_json: Value = {
        let sql = format!(
            "SELECT id, {title_expr}, {dir_expr} FROM session WHERE (?1 IS NULL OR id = ?1) ORDER BY {order} LIMIT 1"
        );
        let mut stmt = conn.prepare(&sql)?;
        let row = stmt
            .query_row(params![wanted], |row| {
                Ok(json!({
                    "id": row.get::<_, String>(0)?,
                    "title": row.get::<_, Option<String>>(1)?,
                    "directory": row.get::<_, Option<String>>(2)?,
                }))
            })
            .optional()?;
        row.with_context(|| format!("no matching session in {}", path.display()))?
    };
    let session_id = session_json["id"].as_str().unwrap_or_default().to_string();

    let message_cols = table_columns(conn, "message")?;
    let data_col = ["data", "json", "content"]
        .iter()
        .find(|c| message_cols.iter().any(|col| col == *c))
        .copied()
        .context("legacy OpenCode `message` table has no JSON data column")?;
    let sid_filter = if message_cols.iter().any(|c| c == "session_id") {
        "WHERE session_id = ?1"
    } else {
        ""
    };
    let mut messages: Vec<Value> = {
        let sql = format!("SELECT id, {data_col} FROM message {sid_filter} ORDER BY rowid");
        let mut stmt = conn.prepare(&sql)?;
        let map = |row: &rusqlite::Row<'_>| -> rusqlite::Result<Value> {
            let id: String = row.get(0)?;
            let data: String = row.get(1)?;
            let mut info: Value = serde_json::from_str(&data).unwrap_or(Value::Null);
            if info.get("id").is_none() {
                info["id"] = json!(id);
            }
            Ok(json!({ "info": info, "parts": [] }))
        };
        if sid_filter.is_empty() {
            let rows = stmt.query_map([], map)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            let rows = stmt.query_map([&session_id], map)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        }
    };

    if table_exists(conn, "part") {
        let part_cols = table_columns(conn, "part")?;
        if let Some(part_data_col) = ["data", "json", "content"]
            .iter()
            .find(|c| part_cols.iter().any(|col| col == *c))
            .copied()
        {
            if part_cols.iter().any(|c| c == "message_id") {
                let sql = format!(
                    "SELECT message_id, {part_data_col} FROM part ORDER BY rowid"
                );
                let parts: Vec<(String, String)> = {
                    let mut stmt = conn.prepare(&sql)?;
                    let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()?
                };
                for (message_id, raw) in parts {
                    let part: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
                    if let Some(message) = messages
                        .iter_mut()
                        .find(|m| m["info"]["id"].as_str() == Some(message_id.as_str()))
                    {
                        message["parts"].as_array_mut().unwrap().push(part);
                    }
                }
            }
        }
    }

    let export = json!({ "session": session_json, "messages": messages });
    session_from_export(&export, path, None)
}

// ---------------------------------------------------------------------------
// JSON storage / exports
// ---------------------------------------------------------------------------

fn read_json(path: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&text)
        .with_context(|| format!("parsing JSON in {}", path.display()))
}

fn parse_json_file(path: &Path, wanted: Option<&str>) -> Result<Session> {
    let value = read_json(path)?;
    session_from_export(&value, path, wanted)
}

fn parse_jsonl_export(path: &Path, wanted: Option<&str>) -> Result<Session> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading {}", path.display()))?;
    let values: Vec<Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    if values.is_empty() {
        bail!("no JSON objects found in {}", path.display());
    }
    session_from_export(&Value::Array(values), path, wanted)
}

fn parse_json_storage(storage: &Path, wanted: Option<&str>) -> Result<Session> {
    let session_files = find_files_with_ext(&storage.join("session"), "json");
    if session_files.is_empty() {
        bail!("no session JSON files under {}", storage.display());
    }
    let mut chosen: Option<(Value, PathBuf)> = None;
    for file in session_files {
        let value = read_json(&file).unwrap_or(Value::Null);
        let id = value.get("id").and_then(Value::as_str);
        let stem = file.file_stem().and_then(|s| s.to_str());
        let matches = wanted.is_none_or(|w| id == Some(w) || stem == Some(w));
        if !matches {
            continue;
        }
        let updated = value
            .pointer("/time/updated")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let replace = match &chosen {
            None => true,
            Some((current, _)) => {
                updated
                    >= current
                        .pointer("/time/updated")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
            }
        };
        if replace {
            chosen = Some((value, file));
        }
    }
    let (session_json, _) = chosen.with_context(|| match wanted {
        Some(w) => format!("session '{w}' not found in JSON storage"),
        None => "no readable session JSON".to_string(),
    })?;
    let session_id = session_json
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("opencode-session")
        .to_string();

    // message/<sessionID>/*.json
    let mut messages: Vec<Value> = Vec::new();
    for file in find_files_with_ext(&storage.join("message"), "json") {
        let parent = file
            .parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str());
        if parent != Some(session_id.as_str()) {
            continue;
        }
        let info = read_json(&file).unwrap_or(Value::Null);
        messages.push(json!({ "info": info, "parts": [] }));
    }
    messages.sort_by_key(|m| {
        m.pointer("/info/time/created")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    });

    // part/<messageID>/*.json, grouped once.
    let mut parts_by_message: HashMap<String, Vec<Value>> = HashMap::new();
    for file in find_files_with_ext(&storage.join("part"), "json") {
        if let Some(message_id) = file
            .parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
        {
            parts_by_message
                .entry(message_id.to_string())
                .or_default()
                .push(read_json(&file).unwrap_or(Value::Null));
        }
    }
    for parts in parts_by_message.values_mut() {
        parts.sort_by_key(|p| p.get("id").and_then(Value::as_str).unwrap_or("").to_string());
    }
    for message in &mut messages {
        if let Some(id) = message.pointer("/info/id").and_then(Value::as_str) {
            if let Some(parts) = parts_by_message.remove(id) {
                message["parts"] = Value::Array(parts);
            }
        }
    }

    let export = json!({ "session": session_json, "messages": messages });
    session_from_export(&export, storage, None)
}

/// Normalizes an OpenCode export (session + messages with parts) into a Session.
fn session_from_export(value: &Value, source: &Path, wanted: Option<&str>) -> Result<Session> {
    let (session_info, messages) = match value {
        Value::Array(items) => (Value::Null, items.clone()),
        Value::Object(_) => {
            let info = value
                .get("session")
                .or_else(|| value.get("info"))
                .cloned()
                .unwrap_or(Value::Null);
            let messages = value
                .get("messages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            // A bare message file: treat the object itself as one message.
            if messages.is_empty() && info.is_null() && value.get("role").is_some() {
                (Value::Null, vec![json!({ "info": value, "parts": [] })])
            } else {
                (info, messages)
            }
        }
        _ => bail!("unsupported OpenCode JSON shape"),
    };

    let id = session_info
        .get("id")
        .and_then(Value::as_str)
        .or(wanted)
        .unwrap_or("opencode-session");
    if let Some(wanted) = wanted {
        let slug = session_info.get("slug").and_then(Value::as_str);
        if id != wanted && slug != Some(wanted) {
            bail!("session '{wanted}' not found (file contains '{id}')");
        }
    }
    let mut session = Session::new(id, SessionSource::OpenCode);
    session.source_path = Some(source.to_path_buf());
    session.title = session_info
        .get("title")
        .and_then(Value::as_str)
        .map(str::to_string);
    session.cwd = session_info
        .get("directory")
        .or_else(|| session_info.pointer("/path/cwd"))
        .and_then(Value::as_str)
        .map(PathBuf::from);
    session.started_at_ms = value_timestamp(session_info.get("time").unwrap_or(&Value::Null));
    session.cost_usd = session_info
        .get("cost")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    session.cost_reported = session.cost_usd > 0.0;
    session.usage = TokenUsage {
        input: session_info.get("tokens_input").and_then(Value::as_u64).unwrap_or(0),
        output: session_info.get("tokens_output").and_then(Value::as_u64).unwrap_or(0),
        reasoning: session_info.get("tokens_reasoning").and_then(Value::as_u64).unwrap_or(0),
        cache_read: session_info.get("tokens_cache_read").and_then(Value::as_u64).unwrap_or(0),
        cache_write: session_info.get("tokens_cache_write").and_then(Value::as_u64).unwrap_or(0),
    };
    session.model = model_from_json(
        session_info
            .get("model")
            .map(|m| m.to_string())
            .or_else(|| session_info.get("modelID").map(|m| m.to_string())),
    );

    let mut message_usage = TokenUsage::ZERO;
    let mut message_cost = 0.0;
    for (index, message) in messages.iter().enumerate() {
        let info = message.get("info").unwrap_or(message);
        let parts = message
            .get("parts")
            .or_else(|| info.get("parts"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let role = info.get("role").and_then(Value::as_str).unwrap_or("");
        let usage = tokens_from_value(info.get("tokens"));
        message_usage.add_assign(usage);
        message_cost += info.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
        let model = info
            .get("modelID")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                info.pointer("/model/id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        if session.model.is_none() {
            session.model = model.clone();
        }
        let msg_id = info
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("msg-{index}"));
        let ts = value_timestamp(info.get("time").unwrap_or(&Value::Null));
        let first_event = session.events.len();

        if role == "user" {
            let text = parts
                .iter()
                .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
                .map(|p| p.get("text").and_then(Value::as_str).unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n");
            let text = if text.trim().is_empty() {
                info.get("text").and_then(Value::as_str).unwrap_or("").to_string()
            } else {
                text
            };
            if !text.trim().is_empty() {
                session.push_event(
                    TraceEvent::new(
                        format!("{msg_id}:user"),
                        EventKind::UserPrompt { text },
                    )
                    .with_timestamp(ts),
                );
            }
            continue;
        }
        if role != "assistant" && role != "agent" {
            continue;
        }
        for (part_index, part) in parts.iter().enumerate() {
            export_part_events(&msg_id, part_index, part, ts, &mut session);
        }
        if !usage.is_zero() {
            if let Some(event) = session.events.get_mut(first_event) {
                event.usage = usage;
                if event.model.is_none() {
                    event.model = model;
                }
            }
        }
    }
    if session.usage.is_zero() {
        session.usage = message_usage;
    }
    if session.cost_usd == 0.0 {
        session.cost_usd = message_cost;
        session.cost_reported = message_cost > 0.0;
    }
    if session.ended_at_ms.is_none() {
        session.ended_at_ms = session.events.iter().filter_map(|e| e.timestamp_ms).max();
    }
    session.finalize();
    Ok(session)
}

fn export_part_events(
    message_id: &str,
    part_index: usize,
    part: &Value,
    fallback_ts: Option<i64>,
    session: &mut Session,
) {
    let part_type = part.get("type").and_then(Value::as_str).unwrap_or("");
    let ts = value_timestamp(part.get("time").unwrap_or(&Value::Null)).or(fallback_ts);
    let event_id = format!("{message_id}:p{part_index}");
    match part_type {
        "text" => {
            let text = part.get("text").and_then(Value::as_str).unwrap_or_default();
            if !text.trim().is_empty() {
                session.push_event(
                    TraceEvent::new(event_id, EventKind::AssistantMessage { text: text.into() })
                        .with_timestamp(ts)
                        .with_raw(part.clone()),
                );
            }
        }
        "reasoning" => {
            let text = part.get("text").and_then(Value::as_str).unwrap_or_default();
            if !text.trim().is_empty() {
                session.push_event(
                    TraceEvent::new(event_id, EventKind::AssistantThought { text: text.into() })
                        .with_timestamp(ts)
                        .with_raw(part.clone()),
                );
            }
        }
        "tool" => {
            let name = part
                .get("tool")
                .or_else(|| part.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            let call_id = part
                .get("callID")
                .or_else(|| part.get("id"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| event_id.clone());
            let state = part.get("state").cloned().unwrap_or(Value::Null);
            let input = state.get("input").cloned().unwrap_or(Value::Null);
            let status = state.get("status").and_then(Value::as_str).unwrap_or("");
            let output = state
                .get("output")
                .map(tool_output_text)
                .or_else(|| state.get("content").map(tool_output_text))
                .unwrap_or_default();
            let exit = state.pointer("/metadata/exit").and_then(Value::as_i64);
            let is_error = status == "error" || exit.is_some_and(|code| code != 0);
            let kind = ToolKind::from_name(&name);
            let summary = summarize_tool_input(kind, &input);
            session.push_event(
                TraceEvent::new(
                    event_id.clone(),
                    EventKind::ToolCall(ToolCall {
                        call_id: call_id.clone(),
                        name,
                        kind,
                        input: input.clone(),
                        summary,
                    }),
                )
                .with_timestamp(ts)
                .with_raw(part.clone()),
            );
            session.push_event(
                TraceEvent::new(
                    format!("{event_id}:result"),
                    EventKind::ToolResult(ToolResult {
                        call_id,
                        output,
                        is_error,
                    }),
                )
                .with_parent(Some(event_id.clone()))
                .with_timestamp(ts)
                .with_raw(part.clone()),
            );
            let mut totals = Totals::default();
            collect_part_file_changes(&event_id, kind, &input, &state, &mut totals);
            for change in totals.changes {
                session.push_file_change(change);
            }
        }
        "subtask" | "agent" => {
            let description = part
                .get("description")
                .or_else(|| part.get("prompt"))
                .and_then(Value::as_str)
                .unwrap_or("subagent")
                .to_string();
            session.push_event(
                TraceEvent::new(
                    event_id,
                    EventKind::ToolCall(ToolCall {
                        call_id: format!("subtask-{message_id}-{part_index}"),
                        name: "agent".into(),
                        kind: ToolKind::SubagentSpawn,
                        input: part.clone(),
                        summary: description,
                    }),
                )
                .with_timestamp(ts)
                .with_raw(part.clone()),
            );
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_v2_db(path: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE session_v2 (
                id TEXT PRIMARY KEY, parent_id TEXT, directory TEXT, title TEXT,
                cost REAL, tokens_input INTEGER, tokens_output INTEGER,
                tokens_reasoning INTEGER, tokens_cache_read INTEGER,
                tokens_cache_write INTEGER, model TEXT,
                time_created INTEGER, time_updated INTEGER, slug TEXT
            );
            CREATE TABLE session_message (
                id TEXT PRIMARY KEY, session_id TEXT NOT NULL, type TEXT NOT NULL,
                seq INTEGER NOT NULL, time_created INTEGER NOT NULL,
                time_updated INTEGER NOT NULL, data TEXT NOT NULL
            );
            CREATE TABLE session_part (
                message_id TEXT NOT NULL, session_id TEXT NOT NULL,
                ordinal INTEGER NOT NULL, type TEXT NOT NULL, call_id TEXT,
                time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL,
                data TEXT NOT NULL, PRIMARY KEY (message_id, ordinal)
            );
            "#,
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_v2 VALUES ('ses_root', NULL, '/work/proj', 'Demo session', 0.25, 100, 50, 10, 900, 5, '{\"id\":\"claude-sonnet-4\",\"providerID\":\"p\"}', 1000, 5000, 'demo')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_v2 VALUES ('ses_child', 'ses_root', '/work/proj', 'Child agent', 0.05, 10, 5, 0, 0, 0, '{\"id\":\"gpt-5-codex\"}', 2000, 3000, 'child')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_message VALUES ('msg_user', 'ses_root', 'user', 1, 1000, 1000, '{\"text\":\"Please fix the bug\",\"time\":{\"created\":1000}}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_message VALUES ('msg_asst', 'ses_root', 'assistant', 2, 1100, 2000, '{\"time\":{\"created\":1100},\"model\":{\"id\":\"claude-sonnet-4\"},\"tokens\":{\"input\":100,\"output\":50,\"reasoning\":10,\"cache\":{\"read\":900,\"write\":5}},\"cost\":0.25}')",
            [],
        )
        .unwrap();
        // text, tool with file patch
        conn.execute(
            "INSERT INTO session_part VALUES ('msg_asst', 'ses_root', 0, 'text', NULL, 1100, 1200, '{\"type\":\"text\",\"text\":\"Looking into it\"}')",
            [],
        )
        .unwrap();
        let tool = serde_json::json!({
            "type": "tool", "id": "call_1", "name": "edit",
            "state": {
                "status": "completed",
                "input": {"path": "/work/proj/src/lib.rs", "oldString": "a", "newString": "b"},
                "content": [{"type":"text","text":"Edited file"}],
                "metadata": {"files": [{
                    "file": "/work/proj/src/lib.rs",
                    "patch": "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1 +1 @@\n-a\n+b\n",
                    "additions": 1, "deletions": 1
                }]}
            },
            "time": {"created": 1200, "completed": 1800}
        });
        conn.execute(
            "INSERT INTO session_part VALUES ('msg_asst', 'ses_root', 1, 'tool', 'call_1', 1200, 1800, ?1)",
            [tool.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_part VALUES ('msg_asst', 'ses_root', 2, 'reasoning', NULL, 1800, 1900, '{\"type\":\"reasoning\",\"text\":\"next step\"}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_message VALUES ('msg_child', 'ses_child', 'assistant', 1, 2000, 2100, '{\"time\":{\"created\":2000},\"tokens\":{\"input\":10,\"output\":5}}')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO session_part VALUES ('msg_child', 'ses_child', 0, 'text', NULL, 2000, 2100, '{\"type\":\"text\",\"text\":\"child work\"}')",
            [],
        )
        .unwrap();
    }

    #[test]
    fn parses_v2_sqlite() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("opencode.db");
        make_v2_db(&db);
        let session = parse_sqlite(&db, None).unwrap();
        assert_eq!(session.id, "ses_root");
        assert_eq!(session.title.as_deref(), Some("Demo session"));
        assert_eq!(session.model.as_deref(), Some("claude-sonnet-4"));
        assert_eq!(session.cwd.as_deref(), Some(Path::new("/work/proj")));
        assert!(session.usage.input >= 110);
        assert!(session.usage.cache_read >= 900);
        // usage includes the child session
        assert_eq!(session.usage.output, 55);
        // user prompt + text + tool call + result + reasoning, plus the child
        // agent's text and its spawn node
        assert_eq!(session.step_count(), 7);
        assert_eq!(session.subagent_count(), 1);
        assert_eq!(session.file_changes.len(), 1);
        assert_eq!(session.file_changes[0].additions, 1);
        assert_eq!(session.file_changes[0].deletions, 1);
        // tool result nested under its call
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
        assert!((session.cost_usd - 0.30).abs() < 1e-9);
    }

    #[test]
    fn selects_session_by_id_or_slug() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("opencode.db");
        make_v2_db(&db);
        let child = parse_sqlite(&db, Some("child")).unwrap();
        assert_eq!(child.id, "ses_child");
        assert_eq!(child.title.as_deref(), Some("Child agent"));
        let missing = parse_sqlite(&db, Some("nope")).unwrap_err();
        assert!(missing.to_string().contains("not found"));
    }

    #[test]
    fn parses_json_storage_tree() {
        let dir = tempfile::tempdir().unwrap();
        let storage = dir.path().join("storage");
        std::fs::create_dir_all(storage.join("session/proj")).unwrap();
        std::fs::create_dir_all(storage.join("message/ses_1")).unwrap();
        std::fs::create_dir_all(storage.join("part/msg_1")).unwrap();
        std::fs::create_dir_all(storage.join("part/msg_0")).unwrap();
        std::fs::write(
            storage.join("session/proj/ses_1.json"),
            r#"{"id":"ses_1","title":"Stored session","directory":"/tmp","time":{"created":1000,"updated":2000},"modelID":"claude-sonnet-4"}"#,
        )
        .unwrap();
        std::fs::write(
            storage.join("message/ses_1/msg_0.json"),
            r#"{"id":"msg_0","sessionID":"ses_1","role":"user","time":{"created":1000}}"#,
        )
        .unwrap();
        std::fs::write(
            storage.join("message/ses_1/msg_1.json"),
            r#"{"id":"msg_1","sessionID":"ses_1","role":"assistant","modelID":"claude-sonnet-4","tokens":{"input":10,"output":2,"cache":{"read":5,"write":0}},"cost":0.01,"time":{"created":1100}}"#,
        )
        .unwrap();
        std::fs::write(
            storage.join("part/msg_0/p0.json"),
            r#"{"id":"p0","messageID":"msg_0","type":"text","text":"hello there"}"#,
        )
        .unwrap();
        std::fs::write(
            storage.join("part/msg_1/p0.json"),
            r#"{"id":"p0","messageID":"msg_1","type":"text","text":"hi"}"#,
        )
        .unwrap();
        std::fs::write(
            storage.join("part/msg_1/p1.json"),
            r#"{"id":"p1","messageID":"msg_1","type":"tool","tool":"bash","callID":"c1","state":{"status":"completed","input":{"command":"ls"},"output":"a.rs"}}"#,
        )
        .unwrap();
        let session = parse_json_storage(&storage, None).unwrap();
        assert_eq!(session.id, "ses_1");
        assert_eq!(session.title.as_deref(), Some("Stored session"));
        assert_eq!(session.step_count(), 4);
        assert_eq!(session.usage.input, 10);
        assert_eq!(session.usage.cache_read, 5);
        assert_eq!(session.file_changes.len(), 0);
    }

    #[test]
    fn parses_json_export_array() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("export.json");
        std::fs::write(
            &file,
            r#"{"info":{"id":"ses_x","title":"Export","modelID":"gpt-5"},
                "messages":[
                  {"info":{"id":"m0","role":"user","time":{"created":1}},"parts":[{"type":"text","text":"do it"}]},
                  {"info":{"id":"m1","role":"assistant","tokens":{"input":3,"output":4},"cost":0.02},"parts":[
                     {"type":"reasoning","text":"thinking"},
                     {"type":"tool","tool":"write","callID":"w1","state":{"input":{"path":"/tmp/a","content":"x\n"},"output":"ok","status":"completed"}},
                     {"type":"text","text":"done"}
                  ]}
                ]}"#,
        )
        .unwrap();
        let session = parse_json_file(&file, None).unwrap();
        assert_eq!(session.id, "ses_x");
        assert_eq!(session.step_count(), 5);
        assert_eq!(session.usage.input, 3);
        assert_eq!(session.file_changes.len(), 1);
        assert!(session.file_changes[0].unified_diff().contains("+x"));
    }

    #[test]
    fn detects_opencode_inputs() {
        let parser = OpenCodeParser;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("opencode.db"), b"x").unwrap();
        let score = parser.detect(&TraceSource::new(dir.path()), "");
        assert!(score > 0.7);
        let export = r#"{"info":{"sessionID":"s"},"parts":[{"messageID":"m"}]}"#;
        assert!(parser.detect(&TraceSource::new("/tmp/x.json"), export) > 0.5);
    }
}
