//! Snapshot-specific lookups. A filter edit should not rescan parents or rebuild the tree.

use std::collections::HashMap;

use crate::model::{EventKind, Session, ToolKind};

#[derive(Default)]
pub(super) struct TraceIndex {
    pub depths: Vec<usize>,
    pub tools: Vec<Option<ToolKind>>,
    pub counts: Vec<(ToolKind, usize)>,
    pub prompts: Vec<usize>,
    pub agents: Vec<usize>,
    pub errors: Vec<usize>,
    pub children: HashMap<usize, Vec<usize>>,
    pub results: HashMap<usize, usize>,
    pub changes: HashMap<usize, Vec<usize>>,
    pub files: Vec<(usize, usize)>,
    pub max_tokens: u64,
    pub max_duration: u64,
}

impl TraceIndex {
    pub fn new(session: &Session) -> Self {
        let mut index = Self {
            depths: session.depths(),
            ..Self::default()
        };
        let mut by_id = HashMap::new();
        let mut counts = HashMap::new();
        for (ix, event) in session.events.iter().enumerate() {
            by_id.insert(event.id.as_str(), ix);
        }
        for (ix, event) in session.events.iter().enumerate() {
            let parent = event
                .parent_id
                .as_deref()
                .and_then(|id| by_id.get(id))
                .copied();
            if let Some(parent) = parent {
                index.children.entry(parent).or_default().push(ix);
            }
            let mut tool = event.tool_kind();
            match &event.kind {
                EventKind::UserPrompt { .. } => index.prompts.push(ix),
                EventKind::ToolCall(call) if call.kind == ToolKind::SubagentSpawn => {
                    index.agents.push(ix)
                }
                EventKind::ToolResult(result) => {
                    if let Some(parent) = parent
                        && session.events[parent].call_id() == Some(result.call_id.as_str())
                    {
                        tool = session.events[parent].tool_kind();
                        index.results.insert(parent, ix);
                    }
                }
                _ => {}
            }
            if let Some(kind) = tool {
                *counts.entry(kind).or_default() += 1;
            }
            index.tools.push(tool);
            if event.is_error() {
                index.errors.push(ix);
            }
            index.max_tokens = index.max_tokens.max(event.usage.total());
            index.max_duration = index
                .max_duration
                .max(event.duration_ms.unwrap_or_default());
        }
        index.counts = counts.into_iter().collect();
        index.counts.sort_by_key(|(kind, _)| kind.label());
        for (ix, change) in session.file_changes.iter().enumerate() {
            if let Some(&event_ix) = by_id.get(change.event_id.as_str()) {
                let changes = index.changes.entry(event_ix).or_default();
                index.files.push((event_ix, changes.len()));
                changes.push(ix);
            }
        }
        index
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FileChange, TraceEvent};
    use crate::parsers::claude;

    #[test]
    fn filters_include_answers_but_not_unrelated_nested_messages() {
        let mut session = claude::parse_str(
            "test.jsonl".as_ref(),
            include_str!("../../tests/fixtures/claude_code.jsonl"),
        )
        .unwrap();
        let edit = session
            .events
            .iter()
            .position(|e| e.tool_kind() == Some(ToolKind::FileEdit))
            .unwrap();
        let id = session.events[edit].id.clone();
        session.push_event(
            TraceEvent::new(
                "note",
                EventKind::AssistantMessage {
                    text: "note".into(),
                },
            )
            .with_parent(Some(id.clone())),
        );
        session.push_file_change(FileChange::from_write(id, "two.rs", "more"));
        let index = TraceIndex::new(&session);
        assert_eq!(index.tools[index.results[&edit]], Some(ToolKind::FileEdit));
        assert_eq!(index.tools.last(), Some(&None));
        assert!(index.counts.contains(&(ToolKind::FileEdit, 2)));
        assert_eq!(index.files.last(), Some(&(edit, 1)));
    }
}
