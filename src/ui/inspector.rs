//! Right pane inspector: unified/side-by-side diffs, tool output, raw JSON.

use gpui::{CursorStyle, Div};
use serde_json::Value;
use similar::ChangeTag;

use super::*;
use crate::parsers::common::format_duration;

impl TraceViewer {
    pub(super) fn render_inspector(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(460.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(theme::PANEL))
            .border_l_1()
            .border_color(rgb(theme::BORDER))
            .child(self.render_inspector_header(cx))
            .child(
                div()
                    .id("inspector-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.inspector_scroll)
                    .child(match (self.selected_event(), self.inspector_tab) {
                        (Some(event), InspectorTab::Diff) => self.render_diff_tab(event),
                        (Some(event), InspectorTab::Output) => self.render_output_tab(event),
                        (Some(event), InspectorTab::Raw) => self.render_raw_tab(event),
                        (None, _) => empty_panel("Select an event in the timeline to inspect it."),
                    }),
            )
    }

    fn render_inspector_header(&self, cx: &mut Context<Self>) -> Div {
        let tabs = [InspectorTab::Diff, InspectorTab::Output, InspectorTab::Raw];
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .when_some(self.selected_event(), |this, event| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(rgb(timeline::event_color(event)))
                                .child(event.kind.label()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(rgb(theme::TEXT_BRIGHT))
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(event.title()),
                        )
                        .when_some(event.timestamp_ms, |this, ts| {
                            let start = self
                                .session
                                .as_ref()
                                .and_then(|s| s.started_at_ms)
                                .unwrap_or(ts);
                            this.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(format_duration((ts - start).max(0) as u64)),
                            )
                        })
                    })
                    .when(self.selected_event().is_none(), |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::MUTED))
                                .child("Inspector"),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .pb_1()
                    .children(tabs.into_iter().map(|tab| {
                        let active = self.inspector_tab == tab;
                        let count = if tab == InspectorTab::Diff {
                            self.selected_event()
                                .map(|event| self.changes_for_event(event).len())
                                .unwrap_or(0)
                        } else {
                            0
                        };
                        let label = if tab == InspectorTab::Diff {
                            format!("Diff ({count})")
                        } else {
                            tab.label().to_string()
                        };
                        div()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor(CursorStyle::PointingHand)
                            .bg(if active {
                                rgb(theme::PANEL_ALT)
                            } else {
                                rgb(theme::PANEL)
                            })
                            .text_color(if active {
                                rgb(theme::TEXT_BRIGHT)
                            } else {
                                rgb(theme::MUTED)
                            })
                            .hover(|style| style.bg(rgb(theme::SELECTION)))
                            .id(format!("inspector-tab-{}", tab.label()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.inspector_tab = tab;
                                cx.notify();
                            }))
                            .child(label)
                    }))
                    .child(div().flex_1())
                    .when(self.inspector_tab == InspectorTab::Diff, |this| {
                        this.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .text_xs()
                                .cursor(CursorStyle::PointingHand)
                                .bg(rgb(theme::PANEL_ALT))
                                .text_color(rgb(theme::TEXT))
                                .hover(|style| style.bg(rgb(theme::SELECTION)))
                                .id("diff-mode")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.diff_split = !this.diff_split;
                                    cx.notify();
                                }))
                                .child(if self.diff_split { "split" } else { "unified" }),
                        )
                    }),
            )
    }

    fn render_diff_tab(&self, event: &TraceEvent) -> Div {
        let changes = self.changes_for_event(event);
        if changes.is_empty() {
            return empty_panel(
                "No file changes recorded for this event. edit / write / patch tool calls populate this tab.",
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .children(
                changes
                    .into_iter()
                    .take(8)
                    .map(|change| self.render_file_change(change)),
            )
    }

    fn render_file_change(&self, change: &FileChange) -> Div {
        let extension = change
            .path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("txt")
            .to_string();
        let has_diff_content =
            change.patch.is_some() || change.before.is_some() || change.after.is_some();
        let body = if !has_diff_content && !change.is_empty() {
            div()
                .px_2()
                .py_2()
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .child(
                    "The agent recorded line counts but not the patch content for this file.",
                )
        } else if self.diff_split {
            self.render_split_diff(change, &extension)
        } else {
            self.render_unified_diff(change, &extension)
        };
        div()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(rgb(theme::BORDER))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .bg(rgb(theme::PANEL_ALT))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_BRIGHT))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(change.path.display().to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(rgb(theme::GREEN))
                                    .child(format!("+{}", change.additions)),
                            )
                            .child(
                                div()
                                    .text_color(rgb(theme::RED))
                                    .child(format!("−{}", change.deletions)),
                            ),
                    ),
            )
            .child(body)
    }

    fn render_unified_diff(&self, change: &FileChange, extension: &str) -> Div {
        let diff = change.unified_diff();
        let lines: Vec<&str> = diff.lines().collect();
        let shown = lines.len().min(600);
        let mut container = div()
            .flex()
            .flex_col()
            .font_family("monospace")
            .text_xs()
            .children(lines[..shown].iter().map(|line| {
                let is_hunk = line.starts_with("@@");
                let is_header = line.starts_with("+++") || line.starts_with("---");
                let sign = if is_header {
                    ""
                } else {
                    match line.chars().next() {
                        Some('+') => "+",
                        Some('-') => "-",
                        Some(' ') => " ",
                        _ => "",
                    }
                };
                let is_content = !is_header && !is_hunk && !sign.is_empty();
                let bg = if is_hunk {
                    Some(theme::DIFF_HUNK)
                } else if is_header {
                    None
                } else {
                    match sign {
                        "+" => Some(theme::DIFF_ADD_BG),
                        "-" => Some(theme::DIFF_DEL_BG),
                        _ => None,
                    }
                };
                let spans = if is_content {
                    self.highlighter.spans(&line[1..], extension)
                } else {
                    let color = if is_hunk {
                        rgb(theme::ACCENT)
                    } else if is_header {
                        rgb(theme::MUTED)
                    } else {
                        rgb(theme::TEXT)
                    };
                    vec![(line.to_string(), color)]
                };
                div()
                    .flex()
                    .items_start()
                    .when_some(bg, |this, bg| this.bg(rgb(bg)))
                    .child(
                        div()
                            .w(px(18.))
                            .flex_shrink_0()
                            .text_color(rgb(theme::MUTED))
                            .child(sign.to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .whitespace_nowrap()
                            .children(spans.into_iter().map(|(text, color)| {
                                div().text_color(color).child(text)
                            })),
                    )
            }));
        if lines.len() > shown {
            container = container.child(capped_notice(shown, lines.len()));
        }
        container
    }

    fn render_split_diff(&self, change: &FileChange, extension: &str) -> Div {
        let rows = change.side_by_side();
        let total = rows.len();
        let shown = total.min(500);
        let mut container = div()
            .flex()
            .flex_col()
            .font_family("monospace")
            .text_xs()
            .children(rows.into_iter().take(shown).map(|row| {
                let old_bg = if row.old.is_empty() || row.tag == ChangeTag::Equal {
                    None
                } else {
                    Some(theme::DIFF_DEL_BG)
                };
                let new_bg = if row.new.is_empty() || row.tag == ChangeTag::Equal {
                    None
                } else {
                    Some(theme::DIFF_ADD_BG)
                };
                div()
                    .flex()
                    .items_start()
                    .child(self.diff_cell(row.old_line, &row.old, old_bg, extension))
                    .child(div().w(px(1.)).bg(rgb(theme::BORDER)))
                    .child(self.diff_cell(row.new_line, &row.new, new_bg, extension))
            }));
        if total > shown {
            container = container.child(capped_notice(shown, total));
        }
        container
    }

    fn diff_cell(
        &self,
        line_no: String,
        text: &str,
        bg: Option<u32>,
        extension: &str,
    ) -> Div {
        div()
            .flex()
            .items_start()
            .flex_1()
            .min_w_0()
            .when_some(bg, |this, bg| this.bg(rgb(bg)))
            .child(
                div()
                    .w(px(30.))
                    .flex_shrink_0()
                    .text_color(rgb(theme::MUTED))
                    .child(line_no),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .whitespace_nowrap()
                    .children(
                        self.highlighter
                            .spans(text, extension)
                            .into_iter()
                            .map(|(text, color)| div().text_color(color).child(text)),
                    ),
            )
    }

    fn render_output_tab(&self, event: &TraceEvent) -> Div {
        let mut blocks: Vec<(String, String)> = Vec::new();
        match &event.kind {
            EventKind::ToolCall(call) => {
                blocks.push((
                    "input".to_string(),
                    serde_json::to_string_pretty(&call.input).unwrap_or_default(),
                ));
                if let Some(result) = self.result_for_call(&call.call_id) {
                    if let EventKind::ToolResult(result) = &result.kind {
                        blocks.push((
                            if result.is_error {
                                "error output".to_string()
                            } else {
                                "output".to_string()
                            },
                            result.output.clone(),
                        ));
                    }
                }
            }
            EventKind::ToolResult(result) => {
                blocks.push(("output".to_string(), result.output.clone()));
            }
            _ => {
                if let Some(body) = event.body() {
                    blocks.push(("content".to_string(), body.to_string()));
                }
            }
        }
        if blocks.is_empty() {
            return empty_panel("Nothing to show for this event.");
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .children(blocks.into_iter().map(|(label, text)| text_block(label, text)))
    }

    fn result_for_call(&self, call_id: &str) -> Option<&TraceEvent> {
        self.session.as_ref()?.events.iter().find(|event| {
            matches!(&event.kind, EventKind::ToolResult(result) if result.call_id == call_id)
        })
    }

    fn render_raw_tab(&self, event: &TraceEvent) -> Div {
        let raw = if event.raw.is_null() {
            event_json(event)
        } else {
            event.raw.clone()
        };
        let text = serde_json::to_string_pretty(&raw).unwrap_or_default();
        let total = text.lines().count();
        let shown = total.min(600);
        div()
            .p_2()
            .flex()
            .flex_col()
            .font_family("monospace")
            .text_xs()
            .text_color(rgb(theme::TEXT))
            .children(text.lines().take(shown).map(|line| {
                let trimmed = line.trim_start();
                let color = if trimmed.starts_with('}')
                    || trimmed.starts_with(']')
                    || trimmed.starts_with('{')
                    || trimmed.starts_with('[')
                {
                    theme::MUTED
                } else if trimmed.starts_with('"') && trimmed.contains(": ") {
                    theme::CYAN
                } else {
                    theme::TEXT
                };
                div()
                    .whitespace_nowrap()
                    .text_color(rgb(color))
                    .child(line.to_string())
            }))
            .when(total > shown, |this| {
                this.child(capped_notice(shown, total))
            })
    }
}

fn empty_panel(text: &str) -> Div {
    div()
        .p_4()
        .text_sm()
        .text_color(rgb(theme::MUTED))
        .child(text.to_string())
}

fn capped_notice(shown: usize, total: usize) -> Div {
    div()
        .px_2()
        .py_1()
        .text_xs()
        .text_color(rgb(theme::MUTED))
        .child(format!("… {} more lines not rendered", total - shown))
}

fn text_block(label: String, text: String) -> Div {
    let total = text.lines().count();
    let shown = total.min(500);
    div()
        .flex()
        .flex_col()
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::BORDER))
        .overflow_hidden()
        .child(
            div()
                .px_2()
                .py_1()
                .bg(rgb(theme::PANEL_ALT))
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .child(label),
        )
        .child(
            div()
                .p_2()
                .font_family("monospace")
                .text_xs()
                .text_color(rgb(theme::TEXT))
                .children(
                    text.lines()
                        .take(shown)
                        .map(|line| div().child(line.to_string())),
                )
                .when(total > shown, |this| {
                    this.child(capped_notice(shown, total))
                }),
        )
}

fn event_json(event: &TraceEvent) -> Value {
    serde_json::json!({
        "id": event.id,
        "parent_id": event.parent_id,
        "timestamp_ms": event.timestamp_ms,
        "duration_ms": event.duration_ms,
        "kind": event.kind.label(),
        "title": event.title(),
        "tokens": {
            "input": event.usage.input,
            "output": event.usage.output,
            "cache_read": event.usage.cache_read,
            "cache_write": event.usage.cache_write,
            "reasoning": event.usage.reasoning,
        },
        "model": event.model,
        "cost_usd": event.cost_usd,
    })
}
