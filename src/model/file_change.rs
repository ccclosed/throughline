//! File changes extracted from edit/write/patch tool calls.

use std::path::PathBuf;

use similar::{ChangeTag, TextDiff};

#[derive(Debug, Clone, PartialEq)]
pub struct FileChange {
    /// Event that produced the change.
    pub event_id: String,
    pub path: PathBuf,
    /// Full old content when known.
    pub before: Option<String>,
    /// Full new content when known.
    pub after: Option<String>,
    /// A unified patch supplied by the agent, when the log carries one.
    pub patch: Option<String>,
    pub additions: usize,
    pub deletions: usize,
}

impl FileChange {
    pub fn from_edit(
        event_id: impl Into<String>,
        path: impl Into<PathBuf>,
        before: impl Into<String>,
        after: impl Into<String>,
    ) -> Self {
        let before = before.into();
        let after = after.into();
        let (additions, deletions) = diff_stats(&before, &after);
        Self {
            event_id: event_id.into(),
            path: path.into(),
            before: Some(before),
            after: Some(after),
            patch: None,
            additions,
            deletions,
        }
    }

    pub fn from_write(
        event_id: impl Into<String>,
        path: impl Into<PathBuf>,
        content: impl Into<String>,
    ) -> Self {
        let content = content.into();
        let additions = content.lines().count();
        Self {
            event_id: event_id.into(),
            path: path.into(),
            before: None,
            after: Some(content),
            patch: None,
            additions,
            deletions: 0,
        }
    }

    pub fn from_patch(
        event_id: impl Into<String>,
        path: impl Into<PathBuf>,
        patch: impl Into<String>,
    ) -> Self {
        let patch = patch.into();
        let (additions, deletions) = patch_stats(&patch);
        Self {
            event_id: event_id.into(),
            path: path.into(),
            before: None,
            after: None,
            patch: Some(patch),
            additions,
            deletions,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.additions == 0 && self.deletions == 0
    }

    /// Unified diff for display. Prefers an agent-supplied patch; otherwise
    /// diffs before/after (missing sides are treated as empty).
    pub fn unified_diff(&self) -> String {
        if let Some(patch) = &self.patch {
            return patch.clone();
        }
        let before = self.before.as_deref().unwrap_or("");
        let after = self.after.as_deref().unwrap_or("");
        let diff = TextDiff::from_lines(before, after);
        let (old_label, new_label) = if self.path.is_absolute() {
            (
                self.path.display().to_string(),
                self.path.display().to_string(),
            )
        } else {
            (
                format!("a/{}", self.path.display()),
                format!("b/{}", self.path.display()),
            )
        };
        diff.unified_diff()
            .header(&old_label, &new_label)
            .to_string()
    }

    /// Side-by-side rows: deletions and insertions at the same position are
    /// paired into a single "modified" row.
    pub fn side_by_side(&self) -> Vec<SideBySideRow> {
        let before = self.before.as_deref().unwrap_or("");
        let after = self.after.as_deref().unwrap_or("");
        let diff = TextDiff::from_lines(before, after);
        let mut rows = Vec::new();
        let mut old_no = 1usize;
        let mut new_no = 1usize;
        let mut pending_delete: Option<(String, String)> = None;
        let flush_delete = |rows: &mut Vec<SideBySideRow>,
                            pending: &mut Option<(String, String)>| {
            if let Some((old_line, old)) = pending.take() {
                rows.push(SideBySideRow {
                    old_line,
                    old,
                    new_line: String::new(),
                    new: String::new(),
                    tag: ChangeTag::Delete,
                });
            }
        };
        for change in diff.iter_all_changes() {
            let text = change.to_string().trim_end_matches('\n').to_string();
            match change.tag() {
                ChangeTag::Equal => {
                    flush_delete(&mut rows, &mut pending_delete);
                    rows.push(SideBySideRow {
                        old_line: old_no.to_string(),
                        old: text.clone(),
                        new_line: new_no.to_string(),
                        new: text,
                        tag: ChangeTag::Equal,
                    });
                    old_no += 1;
                    new_no += 1;
                }
                ChangeTag::Delete => {
                    flush_delete(&mut rows, &mut pending_delete);
                    pending_delete = Some((old_no.to_string(), text));
                    old_no += 1;
                }
                ChangeTag::Insert => {
                    let new_line = new_no.to_string();
                    new_no += 1;
                    if let Some((old_line, old)) = pending_delete.take() {
                        rows.push(SideBySideRow {
                            old_line,
                            old,
                            new_line,
                            new: text,
                            tag: ChangeTag::Insert,
                        });
                    } else {
                        rows.push(SideBySideRow {
                            old_line: String::new(),
                            old: String::new(),
                            new_line,
                            new: text,
                            tag: ChangeTag::Insert,
                        });
                    }
                }
            }
        }
        flush_delete(&mut rows, &mut pending_delete);
        rows
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SideBySideRow {
    pub old_line: String,
    pub old: String,
    pub new_line: String,
    pub new: String,
    pub tag: ChangeTag,
}

pub fn diff_stats(before: &str, after: &str) -> (usize, usize) {
    let diff = TextDiff::from_lines(before, after);
    let mut additions = 0;
    let mut deletions = 0;
    for change in diff.iter_all_changes() {
        match change.tag() {
            ChangeTag::Insert => additions += 1,
            ChangeTag::Delete => deletions += 1,
            ChangeTag::Equal => {}
        }
    }
    (additions, deletions)
}

pub fn patch_stats(patch: &str) -> (usize, usize) {
    let mut additions = 0;
    let mut deletions = 0;
    for line in patch.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            additions += 1;
        } else if line.starts_with('-') {
            deletions += 1;
        }
    }
    (additions, deletions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_stats_and_unified_diff() {
        let change = FileChange::from_edit("e1", "/tmp/a.txt", "one\ntwo\nthree\n", "one\n2\nthree\nfour\n");
        assert_eq!(change.additions, 2);
        assert_eq!(change.deletions, 1);
        let diff = change.unified_diff();
        assert!(diff.contains("-two"));
        assert!(diff.contains("+2"));
        assert!(diff.contains("+four"));
        assert!(diff.contains("--- /tmp/a.txt"));
        assert!(diff.contains("+++ /tmp/a.txt"));
    }

    #[test]
    fn write_counts_additions() {
        let change = FileChange::from_write("e2", "x.rs", "fn main() {}\n");
        assert_eq!(change.additions, 1);
        assert_eq!(change.deletions, 0);
        assert!(change.unified_diff().contains("+fn main() {}"));
    }

    #[test]
    fn patch_stats_ignore_headers() {
        let patch = "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old\n+new\n+extra\n";
        assert_eq!(patch_stats(patch), (2, 1));
        let change = FileChange::from_patch("e3", "x", patch);
        assert_eq!(change.additions, 2);
        assert_eq!(change.deletions, 1);
        assert_eq!(change.unified_diff(), patch);
    }

    #[test]
    fn side_by_side_pairs_modifications() {
        let change = FileChange::from_edit("e4", "x", "a\nb\n", "a\nc\n");
        let rows = change.side_by_side();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].old, "a");
        assert_eq!(rows[0].new, "a");
        assert_eq!(rows[1].old, "b");
        assert_eq!(rows[1].new, "c");
        assert_eq!(rows[1].old_line, "2");
        assert_eq!(rows[1].new_line, "2");
    }
}
