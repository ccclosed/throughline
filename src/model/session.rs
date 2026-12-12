//! A parsed agent session: metadata, the flat event stream and file changes.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::model::event::{EventId, EventKind, ToolKind, TraceEvent};
use crate::model::file_change::FileChange;
use crate::model::pricing::{estimate_cost, format_usd};
use crate::model::tokens::TokenUsage;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SessionSource {
    ClaudeCode,
    OpenCode,
    Codex,
    #[default]
    Generic,
}

impl SessionSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::OpenCode => "OpenCode",
            Self::Codex => "Codex CLI",
            Self::Generic => "Generic",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Session {
    pub id: String,
    pub title: Option<String>,
    /// Primary model; individual events may carry their own.
    pub model: Option<String>,
    pub source: SessionSource,
    pub source_path: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub started_at_ms: Option<i64>,
    pub ended_at_ms: Option<i64>,
    pub usage: TokenUsage,
    pub cost_usd: f64,
    /// True when `cost_usd` came from the log instead of the pricing table.
    pub cost_reported: bool,
    pub events: Vec<TraceEvent>,
    pub file_changes: Vec<FileChange>,
}

impl Session {
    pub fn new(id: impl Into<String>, source: SessionSource) -> Self {
        Self {
            id: id.into(),
            source,
            ..Self::default()
        }
    }

    pub fn push_event(&mut self, event: TraceEvent) {
        if let Some(ts) = event.timestamp_ms {
            self.started_at_ms = Some(self.started_at_ms.map_or(ts, |cur| cur.min(ts)));
            self.ended_at_ms = Some(self.ended_at_ms.map_or(ts, |cur| cur.max(ts)));
        }
        if self.model.is_none() {
            if let Some(model) = &event.model {
                self.model = Some(model.clone());
            }
        }
        self.events.push(event);
    }

    pub fn push_file_change(&mut self, change: FileChange) {
        self.file_changes.push(change);
    }

    pub fn duration_ms(&self) -> Option<u64> {
        match (self.started_at_ms, self.ended_at_ms) {
            (Some(start), Some(end)) if end >= start => Some((end - start) as u64),
            _ => None,
        }
    }

    pub fn step_count(&self) -> usize {
        self.events.len()
    }

    pub fn error_count(&self) -> usize {
        self.events.iter().filter(|e| e.is_error()).count()
    }

    pub fn cache_hit_rate(&self) -> f64 {
        self.usage.cache_hit_rate()
    }

    pub fn subagent_calls(&self) -> impl Iterator<Item = &TraceEvent> {
        self.events.iter().filter(|e| {
            e.tool_kind() == Some(ToolKind::SubagentSpawn)
        })
    }

    pub fn subagent_count(&self) -> usize {
        self.subagent_calls().count()
    }

    pub fn event_by_id(&self, id: &str) -> Option<&TraceEvent> {
        self.events.iter().find(|e| e.id == id)
    }

    pub fn event_index(&self, id: &str) -> Option<usize> {
        self.events.iter().position(|e| e.id == id)
    }

    /// Indices of direct children of `parent` (or roots when `None`), in order.
    pub fn children_of(&self, parent: Option<&str>) -> Vec<usize> {
        self.events
            .iter()
            .enumerate()
            .filter(|(_, e)| e.parent_id.as_deref() == parent)
            .map(|(i, _)| i)
            .collect()
    }

    /// Depth of every event in the nesting tree (roots are 0).
    pub fn depths(&self) -> Vec<usize> {
        let mut by_id: HashMap<&str, usize> = HashMap::with_capacity(self.events.len());
        for (i, event) in self.events.iter().enumerate() {
            by_id.insert(event.id.as_str(), i);
        }
        let mut depths = vec![0usize; self.events.len()];
        for i in 0..self.events.len() {
            let mut depth = 0usize;
            let mut cursor = self.events[i].parent_id.as_deref();
            // Guard against malformed cyclic parents in hand-edited logs.
            let mut hops = 0usize;
            while let Some(parent) = cursor {
                if hops > self.events.len() {
                    break;
                }
                hops += 1;
                match by_id.get(parent) {
                    Some(&p) if p != i => {
                        depth += 1;
                        cursor = self.events[p].parent_id.as_deref();
                    }
                    _ => break,
                }
            }
            depths[i] = depth;
        }
        depths
    }

    /// Fills in a title and an estimated cost when the log did not provide them.
    pub fn finalize(&mut self) {
        if self.title.as_deref().unwrap_or("").trim().is_empty() {
            self.title = self
                .events
                .iter()
                .find_map(|e| match &e.kind {
                    EventKind::UserPrompt { text } => Some(crate::model::event::first_line(text, 60)),
                    _ => None,
                })
                .filter(|t| !t.is_empty());
        }
        if !self.cost_reported {
            self.cost_usd = estimate_cost(self.model.as_deref(), self.usage);
        }
    }

    pub fn cost_label(&self) -> String {
        format_usd(self.cost_usd)
    }

    /// Short one-line summary for the session tree / CLI output.
    pub fn summary_line(&self) -> String {
        let title = self.title.clone().unwrap_or_else(|| "(untitled session)".into());
        format!(
            "{} · {} · {} tokens · {} · {} steps",
            title,
            self.model.as_deref().unwrap_or("unknown model"),
            crate::model::tokens::compact_count(self.usage.total()),
            self.cost_label(),
            self.step_count()
        )
    }

    /// Event id -> number of direct children, for tree rows.
    pub fn child_counts(&self) -> HashMap<EventId, usize> {
        let mut counts: HashMap<EventId, usize> = HashMap::new();
        for event in &self.events {
            if let Some(parent) = &event.parent_id {
                *counts.entry(parent.clone()).or_default() += 1;
            }
        }
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::event::{ToolCall, ToolResult};
    use serde_json::json;

    fn tool_event(id: &str, parent: Option<&str>) -> TraceEvent {
        TraceEvent::new(
            id,
            EventKind::ToolCall(ToolCall {
                call_id: format!("call-{id}"),
                name: "Task".into(),
                kind: ToolKind::SubagentSpawn,
                input: json!({"description": "explore"}),
                summary: "explore".into(),
            }),
        )
        .with_parent(parent.map(str::to_string))
    }

    #[test]
    fn tree_depths_and_children() {
        let mut session = Session::new("s", SessionSource::ClaudeCode);
        session.push_event(tool_event("a", None));
        session.push_event(tool_event("b", Some("a")));
        session.push_event(TraceEvent::new(
            "c",
            EventKind::ToolResult(ToolResult {
                call_id: "call-b".into(),
                output: "done".into(),
                is_error: false,
            }),
        ).with_parent(Some("b".into())));
        assert_eq!(session.children_of(None), vec![0]);
        assert_eq!(session.children_of(Some("a")), vec![1]);
        assert_eq!(session.depths(), vec![0, 1, 2]);
        assert_eq!(session.subagent_count(), 2);
    }

    #[test]
    fn timestamps_track_bounds() {
        let mut session = Session::new("s", SessionSource::Codex);
        session.push_event(TraceEvent::new("1", EventKind::Error { message: "x".into() }).with_timestamp(Some(500)));
        session.push_event(TraceEvent::new("2", EventKind::Error { message: "y".into() }).with_timestamp(Some(200)));
        session.push_event(TraceEvent::new("3", EventKind::Error { message: "z".into() }).with_timestamp(Some(900)));
        assert_eq!(session.started_at_ms, Some(200));
        assert_eq!(session.ended_at_ms, Some(900));
        assert_eq!(session.duration_ms(), Some(700));
        assert_eq!(session.error_count(), 3);
    }

    #[test]
    fn finalize_uses_first_prompt_as_title() {
        let mut session = Session::new("s", SessionSource::Generic);
        session.push_event(TraceEvent::new(
            "1",
            EventKind::UserPrompt {
                text: "Fix the failing parser test\nmore details".into(),
            },
        ));
        session.model = Some("claude-sonnet-4".into());
        session.usage = TokenUsage::new(1_000_000, 0);
        session.finalize();
        assert_eq!(session.title.as_deref(), Some("Fix the failing parser test"));
        assert!((session.cost_usd - 3.0).abs() < 1e-9);
    }

    #[test]
    fn cyclic_parents_do_not_hang() {
        let mut session = Session::new("s", SessionSource::Generic);
        session.push_event(TraceEvent::new("a", EventKind::Error { message: "".into() }).with_parent(Some("b".into())));
        session.push_event(TraceEvent::new("b", EventKind::Error { message: "".into() }).with_parent(Some("a".into())));
        let depths = session.depths();
        assert_eq!(depths.len(), 2);
    }
}
