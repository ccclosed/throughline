//! The normalized, tree-aware event model every parser produces.

use serde_json::Value;

use crate::model::tokens::{TokenUsage, compact_count};

pub type EventId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolKind {
    Bash,
    FileRead,
    FileEdit,
    FileWrite,
    Grep,
    Glob,
    SubagentSpawn,
    WebFetch,
    WebSearch,
    Todo,
    Patch,
    Other,
}

impl ToolKind {
    /// Maps raw tool names from Claude Code, OpenCode and Codex CLI onto the
    /// small set of kinds the viewer knows how to render specially.
    pub fn from_name(name: &str) -> Self {
        let n = name.to_ascii_lowercase().replace(['-', ' '], "_");
        match n.as_str() {
            "bash" | "shell" | "local_shell" | "shell_command" | "exec_command"
            | "run_terminal_cmd" | "terminal" => Self::Bash,
            "read" | "file_read" | "read_file" | "view" | "cat" => Self::FileRead,
            "edit" | "multiedit" | "multi_edit" | "str_replace" | "str_replace_editor"
            | "edit_file" | "notebook_edit" | "notebookedit" => Self::FileEdit,
            "write" | "write_file" | "create_file" => Self::FileWrite,
            "grep" | "search" | "rg" | "ripgrep" => Self::Grep,
            "glob" | "list_files" | "ls" => Self::Glob,
            "task" | "agent" | "subagent" | "spawn_agent" | "dispatch_agent" | "subtask" => {
                Self::SubagentSpawn
            }
            "webfetch" | "fetch" | "web_fetch" | "browser" => Self::WebFetch,
            "websearch" | "web_search" => Self::WebSearch,
            "todowrite" | "todo_read" | "todo" | "update_plan" | "plan" => Self::Todo,
            "apply_patch" | "patch" => Self::Patch,
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bash => "shell",
            Self::FileRead => "read",
            Self::FileEdit => "edit",
            Self::FileWrite => "write",
            Self::Grep => "grep",
            Self::Glob => "glob",
            Self::SubagentSpawn => "agent",
            Self::WebFetch => "fetch",
            Self::WebSearch => "search",
            Self::Todo => "plan",
            Self::Patch => "patch",
            Self::Other => "tool",
        }
    }

    /// Single-character glyph used in the timeline gutter (no icon assets needed).
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Bash => "$",
            Self::FileRead => "◉",
            Self::FileEdit => "±",
            Self::FileWrite => "✎",
            Self::Grep => "⌕",
            Self::Glob => "⌘",
            Self::SubagentSpawn => "⑂",
            Self::WebFetch => "↧",
            Self::WebSearch => "⌕",
            Self::Todo => "☑",
            Self::Patch => "±",
            Self::Other => "•",
        }
    }

    pub fn is_diff(self) -> bool {
        matches!(self, Self::FileEdit | Self::FileWrite | Self::Patch)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub call_id: String,
    pub name: String,
    pub kind: ToolKind,
    pub input: Value,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    pub call_id: String,
    pub output: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EventKind {
    UserPrompt { text: String },
    AssistantMessage { text: String },
    AssistantThought { text: String },
    ToolCall(ToolCall),
    ToolResult(ToolResult),
    Error { message: String },
}

impl EventKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::UserPrompt { .. } => "prompt",
            Self::AssistantMessage { .. } => "assistant",
            Self::AssistantThought { .. } => "thinking",
            Self::ToolCall(call) => call.kind.label(),
            Self::ToolResult(_) => "result",
            Self::Error { .. } => "error",
        }
    }

    pub fn is_tool_call(&self) -> bool {
        matches!(self, Self::ToolCall(_))
    }

    pub fn is_error(&self) -> bool {
        match self {
            Self::Error { .. } => true,
            Self::ToolResult(result) => result.is_error,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraceEvent {
    pub id: EventId,
    /// Nesting is meaningful, not conversational: tool results nest under their
    /// call, subagent work nests under the spawn call.
    pub parent_id: Option<EventId>,
    pub timestamp_ms: Option<i64>,
    pub duration_ms: Option<u64>,
    pub kind: EventKind,
    pub usage: TokenUsage,
    pub model: Option<String>,
    pub cost_usd: Option<f64>,
    /// Original payload, shown in the inspector's "Raw JSON" tab.
    pub raw: Value,
}

impl TraceEvent {
    pub fn new(id: impl Into<EventId>, kind: EventKind) -> Self {
        Self {
            id: id.into(),
            parent_id: None,
            timestamp_ms: None,
            duration_ms: None,
            kind,
            usage: TokenUsage::ZERO,
            model: None,
            cost_usd: None,
            raw: Value::Null,
        }
    }

    pub fn with_parent(mut self, parent: Option<EventId>) -> Self {
        self.parent_id = parent;
        self
    }

    pub fn with_timestamp(mut self, ts: Option<i64>) -> Self {
        self.timestamp_ms = ts;
        self
    }

    pub fn with_usage(mut self, usage: TokenUsage) -> Self {
        self.usage = usage;
        self
    }

    pub fn with_raw(mut self, raw: Value) -> Self {
        self.raw = raw;
        self
    }

    pub fn is_error(&self) -> bool {
        self.kind.is_error()
    }

    pub fn tool_kind(&self) -> Option<ToolKind> {
        match &self.kind {
            EventKind::ToolCall(call) => Some(call.kind),
            _ => None,
        }
    }

    pub fn call_id(&self) -> Option<&str> {
        match &self.kind {
            EventKind::ToolCall(call) => Some(&call.call_id),
            EventKind::ToolResult(result) => Some(&result.call_id),
            _ => None,
        }
    }

    /// One-line description used by the timeline and the session tree.
    pub fn title(&self) -> String {
        match &self.kind {
            EventKind::UserPrompt { text } => first_line(text, 80),
            EventKind::AssistantMessage { text } => first_line(text, 80),
            EventKind::AssistantThought { text } => first_line(text, 80),
            EventKind::ToolCall(call) => {
                if call.summary.is_empty() {
                    call.name.clone()
                } else {
                    format!("{} · {}", call.kind.label(), call.summary)
                }
            }
            EventKind::ToolResult(result) => {
                let prefix = if result.is_error { "error" } else { "result" };
                format!("{prefix} · {}", first_line(&result.output, 64))
            }
            EventKind::Error { message } => first_line(message, 80),
        }
    }

    /// Body text shown when the event is expanded.
    pub fn body(&self) -> Option<&str> {
        match &self.kind {
            EventKind::UserPrompt { text }
            | EventKind::AssistantMessage { text }
            | EventKind::AssistantThought { text } => Some(text),
            EventKind::ToolResult(result) => Some(&result.output),
            EventKind::Error { message } => Some(message),
            EventKind::ToolCall(_) => None,
        }
    }

    /// Lowercased haystack for the header search box.
    pub fn search_text(&self) -> String {
        let mut out = String::new();
        out.push_str(match &self.kind {
            EventKind::UserPrompt { text }
            | EventKind::AssistantMessage { text }
            | EventKind::AssistantThought { text } => text,
            EventKind::ToolCall(call) => &call.summary,
            EventKind::ToolResult(result) => &result.output,
            EventKind::Error { message } => message,
        });
        if let EventKind::ToolCall(call) = &self.kind {
            out.push(' ');
            out.push_str(&call.name);
            out.push(' ');
            out.push_str(&call.input.to_string());
        }
        out.to_ascii_lowercase()
    }

    /// Case-insensitive substring match used by the UI filter.
    ///
    /// Unlike [`Self::search_text`] this does not allocate a lowercased copy of
    /// potentially huge tool outputs: ASCII queries are matched in place.
    pub fn matches_query(&self, query_lower: &str) -> bool {
        if query_lower.is_empty() {
            return true;
        }
        let matches = |text: &str| text_matches_query(text, query_lower);
        match &self.kind {
            EventKind::UserPrompt { text }
            | EventKind::AssistantMessage { text }
            | EventKind::AssistantThought { text } => matches(text),
            EventKind::ToolCall(call) => {
                matches(&call.name) || matches(&call.summary) || matches(&call.input.to_string())
            }
            EventKind::ToolResult(result) => matches(&result.output),
            EventKind::Error { message } => matches(message),
        }
    }

    /// Token badge for this step, when it reported usage.
    pub fn usage_badge(&self) -> Option<String> {
        if self.usage.is_zero() {
            None
        } else {
            Some(compact_count(self.usage.total()))
        }
    }
}

pub fn first_line(text: &str, max_chars: usize) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    truncate_chars(line, max_chars)
}

fn text_matches_query(text: &str, query_lower: &str) -> bool {
    if query_lower.is_ascii() {
        contains_ignore_ascii_case(text, query_lower)
    } else {
        text.to_lowercase().contains(query_lower)
    }
}

fn contains_ignore_ascii_case(haystack: &str, needle_lower: &str) -> bool {
    let needle = needle_lower.as_bytes();
    if needle.is_empty() {
        return true;
    }
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle))
}

pub fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Extracts a short, human summary from a tool input payload.
pub fn summarize_tool_input(kind: ToolKind, input: &Value) -> String {
    let str_at = |keys: &[&str]| -> Option<String> {
        keys.iter()
            .find_map(|key| input.get(*key).and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .map(|s| truncate_chars(s, 72))
    };
    let s = match kind {
        ToolKind::Bash => {
            if let Some(cmd) = input.get("command") {
                match cmd {
                    Value::String(s) => truncate_chars(s, 72),
                    Value::Array(items) => {
                        let joined = items
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ");
                        truncate_chars(&joined, 72)
                    }
                    _ => String::new(),
                }
            } else {
                str_at(&["cmd"]).unwrap_or_default()
            }
        }
        ToolKind::FileRead | ToolKind::FileEdit | ToolKind::FileWrite | ToolKind::Patch => str_at(&[
            "file_path",
            "path",
            "filename",
            "file",
        ])
        .unwrap_or_default(),
        ToolKind::Grep | ToolKind::Glob => {
            str_at(&["pattern", "query"]).unwrap_or_default()
        }
        ToolKind::SubagentSpawn => {
            str_at(&["description", "subagent_type", "agent", "prompt"]).unwrap_or_default()
        }
        ToolKind::WebFetch | ToolKind::WebSearch => {
            str_at(&["url", "query"]).unwrap_or_default()
        }
        ToolKind::Todo => str_at(&["plan", "todos"]).unwrap_or_default(),
        ToolKind::Other => str_at(&["description", "name", "command", "path"]).unwrap_or_default(),
    };
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tool_names_map_across_agents() {
        assert_eq!(ToolKind::from_name("Bash"), ToolKind::Bash);
        assert_eq!(ToolKind::from_name("shell"), ToolKind::Bash);
        assert_eq!(ToolKind::from_name("local_shell"), ToolKind::Bash);
        assert_eq!(ToolKind::from_name("str_replace_editor"), ToolKind::FileEdit);
        assert_eq!(ToolKind::from_name("Task"), ToolKind::SubagentSpawn);
        assert_eq!(ToolKind::from_name("something-else"), ToolKind::Other);
    }

    #[test]
    fn summary_uses_bash_command() {
        let input = json!({"command": "cargo test --all"});
        assert_eq!(summarize_tool_input(ToolKind::Bash, &input), "cargo test --all");
    }

    #[test]
    fn summary_uses_file_path_for_edits() {
        let input = json!({"file_path": "/tmp/a.rs", "old_string": "x", "new_string": "y"});
        assert_eq!(summarize_tool_input(ToolKind::FileEdit, &input), "/tmp/a.rs");
    }

    #[test]
    fn event_title_and_search() {
        let mut event = TraceEvent::new(
            "e1",
            EventKind::ToolCall(ToolCall {
                call_id: "call-1".into(),
                name: "Bash".into(),
                kind: ToolKind::Bash,
                input: json!({"command": "ls -la"}),
                summary: "ls -la".into(),
            }),
        );
        assert!(event.title().contains("ls -la"));
        assert!(event.search_text().contains("bash"));
        event.usage = TokenUsage::new(1000, 200);
        assert_eq!(event.usage_badge().as_deref(), Some("1.2k"));
    }

    #[test]
    fn truncation_is_char_safe() {
        assert_eq!(truncate_chars("привет мир", 6), "приве…");
    }

    #[test]
    fn query_matching_is_case_insensitive() {
        let event = TraceEvent::new(
            "e1",
            EventKind::ToolResult(ToolResult {
                call_id: "c".into(),
                output: "Hello WORLD\nПривет Мир".into(),
                is_error: false,
            }),
        );
        assert!(event.matches_query("world"));
        assert!(event.matches_query("hello"));
        assert!(event.matches_query("привет"));
        assert!(!event.matches_query("absent"));
        assert!(event.matches_query(""));
    }
}
