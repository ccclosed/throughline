//! Event inspector. Only the selected file is diffed and highlighted.

use gpui::{ClipboardItem, Div, FontWeight, Role};
use similar::ChangeTag;

use super::components::*;
use super::*;
use crate::model::{ToolResult, format_usd};
use crate::parsers::common::format_duration;

impl TraceViewer {
    pub(super) fn render_inspector(&self, layout: Layout, cx: &mut Context<Self>) -> Div {
        let full = layout.timeline == 0.;
        let mut pane = column()
            .w(px(layout.inspector))
            .flex_none()
            .h_full()
            .overflow_hidden()
            .bg(rgb(theme::PANEL))
            .border_l_1()
            .border_color(rgb(theme::BORDER))
            .child(
                pane_header("Inspector")
                    .when_some(self.selected_event_index(), |el, ix| {
                        el.child(count(format!("#{}", ix + 1), theme::MUTED))
                    })
                    .child(div().flex_1())
                    .when(self.selected_event().is_some(), |el| {
                        el.child(self.copy_button(cx))
                    })
                    .child(
                        icon_button(
                            "focus-inspector",
                            if full {
                                "Back to timeline"
                            } else {
                                "Expand inspector (Z)"
                            },
                            if full { Icon::Restore } else { Icon::Expand },
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if full {
                                this.panels.show_timeline();
                            } else {
                                this.panels.focused = true;
                            }
                            cx.notify();
                        })),
                    ),
            );
        let Some(event) = self.selected_event() else {
            return pane.child(
                column()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap_2()
                    .text_color(rgb(theme::MUTED))
                    .child(Icon::PanelRight.draw(26., theme::MUTED))
                    .child("Select an event to inspect it."),
            );
        };
        let mut meta = row()
            .gap_2()
            .px_4()
            .pb_3()
            .flex_none()
            .text_size(px(12.))
            .text_color(rgb(theme::MUTED))
            .child(timeline::event_badge(event))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(timeline::event_color(event)))
                    .child(timeline::event_label(event)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(timeline::event_summary(event)),
            );
        if let Some(start) = self.session.as_ref().and_then(|s| s.started_at_ms)
            && let Some(ts) = event.timestamp_ms
        {
            meta = meta.child(div().flex_none().child(format!(
                "+{}",
                format_duration(ts.saturating_sub(start).max(0) as u64)
            )));
        }
        pane = pane.child(meta).child(self.tabs(cx));
        let body = match self.inspector_tab {
            InspectorTab::Diff => self.render_diff(cx),
            InspectorTab::Output => self.render_output(event),
            InspectorTab::Raw => self.code_block("Raw JSON", &raw_text(event), true, false),
        };
        pane.child(
            div()
                .id("inspector-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.inspector_scroll)
                .p_4()
                .child(body),
        )
        .when(
            !event.usage.is_zero() || event.duration_ms.is_some() || event.cost_usd.is_some(),
            |el| {
                el.child(
                    row()
                        .flex_none()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(rgb(theme::BORDER))
                        .text_size(px(12.))
                        .text_color(rgb(theme::MUTED))
                        .when_some(event.usage_badge(), |el, n| el.child(format!("{n} tokens")))
                        .when_some(event.duration_ms, |el, ms| el.child(format_duration(ms)))
                        .when_some(event.cost_usd, |el, usd| el.child(format_usd(usd))),
                )
            },
        )
    }

    fn tabs(&self, cx: &mut Context<Self>) -> Div {
        let changes = self.change_count();
        let tabs = [InspectorTab::Output, InspectorTab::Diff, InspectorTab::Raw];
        row()
            .flex_none()
            .gap_1()
            .px_3()
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .children(
                tabs.into_iter()
                    .filter(|&tab| tab != InspectorTab::Diff || changes > 0)
                    .map(|tab| {
                        let selected = tab == self.inspector_tab;
                        button(tab.label(), tab.label())
                            .role(Role::Tab)
                            .aria_selected(selected)
                            .h(px(35.))
                            .rounded_none()
                            .border_b_2()
                            .font_weight(FontWeight::MEDIUM)
                            .border_color(rgb(if selected {
                                theme::ACCENT
                            } else {
                                theme::PANEL
                            }))
                            .text_color(rgb(if selected {
                                theme::ACCENT
                            } else {
                                theme::MUTED
                            }))
                            .child(tab.label())
                            .when(tab == InspectorTab::Diff, |el| {
                                el.child(count(changes, theme::TEXT))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.inspector_tab = tab;
                                this.reset_inspector();
                                cx.notify();
                            }))
                    }),
            )
    }

    fn result(&self) -> Option<&ToolResult> {
        let ix = *self.index.results.get(&self.selected_event_index()?)?;
        let EventKind::ToolResult(result) = &self.session.as_ref()?.events[ix].kind else {
            return None;
        };
        Some(result)
    }

    fn copy_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let copied = self.copy_feedback.is_some();
        button("copy", "Copy complete tab contents")
            .text_color(rgb(if copied { theme::ACCENT } else { theme::MUTED }))
            .child(
                if copied { Icon::Check } else { Icon::Copy }
                    .draw(15., if copied { theme::ACCENT } else { theme::MUTED }),
            )
            .child(if copied { "Copied" } else { "Copy" })
            .on_click(cx.listener(|this, _, _, cx| {
                let Some(event) = this.selected_event() else {
                    return;
                };
                let text = match this.inspector_tab {
                    InspectorTab::Diff => this
                        .selected_change()
                        .map(FileChange::unified_diff)
                        .unwrap_or_default(),
                    InspectorTab::Raw => raw_text(event),
                    InspectorTab::Output => match &event.kind {
                        EventKind::ToolCall(call) => {
                            let mut input =
                                serde_json::to_string_pretty(&call.input).unwrap_or_default();
                            if let Some(result) = this.result() {
                                input.push_str("\n\n");
                                input.push_str(&result.output);
                            }
                            input
                        }
                        _ => event.body().unwrap_or_default().to_string(),
                    },
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                this.copy_feedback = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(1400))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.copy_feedback = None;
                        cx.notify();
                    });
                }));
                cx.notify();
            }))
    }

    fn render_diff(&self, cx: &mut Context<Self>) -> Div {
        let Some(change) = self.selected_change() else {
            return div();
        };
        let changes = self.change_count();
        let can_split = change.before.is_some() || change.after.is_some();
        let ext = change
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("txt");
        let mut result = column().gap_3();
        if changes > 1 || can_split {
            result = result.child(
                row()
                    .justify_between()
                    .when(changes > 1, |el| {
                        el.child(
                            button("next-file", "Show next changed file")
                                .child(format!("File {} of {changes}", self.change_ix + 1))
                                .child(Icon::Right.draw(14., theme::MUTED))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.change_ix = (this.change_ix + 1) % changes;
                                    this.reset_inspector();
                                    cx.notify();
                                })),
                        )
                    })
                    .child(div().flex_1())
                    .when(can_split, |el| {
                        el.child(
                            button("diff-mode", "Toggle split and unified diff (F)")
                                .border_1()
                                .border_color(rgb(theme::BORDER))
                                .child(Icon::Split.draw(14., theme::MUTED))
                                .child(if self.diff_split {
                                    "Unified view"
                                } else {
                                    "Split view"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_diff_mode(&ToggleDiffMode, window, cx)
                                })),
                        )
                    }),
            );
        }
        let body = if !can_split && change.patch.is_none() {
            notice("Only line counts were recorded for this file.")
        } else if can_split && self.diff_split {
            self.split_diff(change, ext)
        } else {
            self.unified_diff(change, ext)
        };
        result.child(
            frame()
                .child(
                    block_title()
                        .child(Icon::File.draw(15., theme::MUTED))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_ellipsis_start()
                                .child(change.path.display().to_string()),
                        )
                        .child(line_stats(change.additions, change.deletions)),
                )
                .child(body),
        )
    }

    fn unified_diff(&self, change: &FileChange, ext: &str) -> Div {
        let diff = change.unified_diff();
        if diff.is_empty() {
            return notice("No lines changed.");
        }
        let mut lines = diff.lines();
        if diff.starts_with("--- ") && lines.clone().nth(1).is_some_and(|s| s.starts_with("+++ ")) {
            lines.nth(1);
        }
        let total = lines.clone().count();
        code()
            .children(lines.take(600).map(|line| {
                let (fg, bg) = match line.as_bytes().first() {
                    Some(b'+') => (theme::GREEN, theme::DIFF_ADD_BG),
                    Some(b'-') => (theme::RED, theme::DIFF_DEL_BG),
                    Some(b' ') => (theme::MUTED, theme::PANEL_DEEP),
                    _ => {
                        return div()
                            .px_2()
                            .py_1()
                            .text_color(rgb(theme::BLUE))
                            .bg(rgb(theme::DIFF_HUNK))
                            .child(line.to_string());
                    }
                };
                div()
                    .flex()
                    .px_2()
                    .bg(rgb(bg))
                    .child(
                        div()
                            .w(px(18.))
                            .flex_none()
                            .text_color(rgb(fg))
                            .child(line[..1].to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.highlighter.line(&line[1..], ext)),
                    )
            }))
            .when(total > 600, |el| el.child(capped_notice(total - 600)))
    }

    fn split_diff(&self, change: &FileChange, ext: &str) -> Div {
        let rows = change.side_by_side();
        let total = rows.len();
        if total == 0 {
            return notice("No lines changed.");
        }
        code()
            .children(rows.into_iter().take(500).map(|line| {
                let changed = line.tag != ChangeTag::Equal;
                let cell = |number: String, text: &str, bg| {
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .gap_1()
                        .pr_1()
                        .when(changed && !number.is_empty(), |el| el.bg(rgb(bg)))
                        .child(
                            div()
                                .min_w(px(25.))
                                .text_right()
                                .flex_none()
                                .text_color(rgb(theme::MUTED))
                                .child(number),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(self.highlighter.line(text, ext)),
                        )
                };
                div()
                    .flex()
                    .items_stretch()
                    .child(cell(line.old_line, &line.old, theme::DIFF_DEL_BG))
                    .child(div().w(px(1.)).bg(rgb(theme::BORDER)))
                    .child(cell(line.new_line, &line.new, theme::DIFF_ADD_BG))
            }))
            .when(total > 500, |el| el.child(capped_notice(total - 500)))
    }

    fn render_output(&self, event: &TraceEvent) -> Div {
        match &event.kind {
            EventKind::ToolCall(call) => {
                let input = serde_json::to_string_pretty(&call.input).unwrap_or_default();
                column()
                    .gap_3()
                    .child(self.code_block("Input", &input, true, false))
                    .when_some(self.result(), |el, result| {
                        el.child(self.code_block("Output", &result.output, false, result.is_error))
                    })
            }
            EventKind::ToolResult(result) => {
                self.code_block("Output", &result.output, false, result.is_error)
            }
            EventKind::Error { message } => self.code_block("Error", message, false, true),
            _ => {
                let text = event.body().unwrap_or_default();
                let lines = text.lines().count();
                column()
                    .text_size(px(14.))
                    .line_height(px(23.))
                    .text_color(rgb(theme::TEXT_BRIGHT))
                    .child(text.lines().take(500).collect::<Vec<_>>().join("\n"))
                    .when(lines > 500, |el| el.child(capped_notice(lines - 500)))
            }
        }
    }

    fn code_block(&self, label: &'static str, text: &str, json: bool, error: bool) -> Div {
        let total = text.lines().count();
        let limit = if json { 600 } else { 500 };
        frame()
            .when(error, |el| el.border_color(rgb(theme::RED).alpha(0.6)))
            .child(
                block_title()
                    .when(error, |el| {
                        el.bg(rgb(theme::DIFF_DEL_BG))
                            .text_color(rgb(theme::RED))
                            .child(Icon::Alert.draw(14., theme::RED))
                    })
                    .child(if error { "Error" } else { label })
                    .child(div().flex_1())
                    .child(div().text_color(rgb(theme::MUTED)).child(if total == 1 {
                        "1 line".into()
                    } else {
                        format!("{total} lines")
                    })),
            )
            .child(
                code()
                    .py_2()
                    .px_3()
                    .children(text.lines().take(limit).map(|line| {
                        let el = div().min_h(px(20.));
                        if json {
                            el.child(self.highlighter.line(line, "json"))
                        } else {
                            el.child(line.to_string())
                        }
                    }))
                    .when(total == 0, |el| {
                        el.child(div().text_color(rgb(theme::MUTED)).child("No output"))
                    })
                    .when(total > limit, |el| el.child(capped_notice(total - limit))),
            )
    }
}

fn frame() -> Div {
    column()
        .rounded_lg()
        .border_1()
        .border_color(rgb(theme::BORDER))
        .bg(rgb(theme::PANEL_DEEP))
        .overflow_hidden()
}

fn block_title() -> Div {
    row()
        .flex_none()
        .gap_2()
        .h(px(34.))
        .px_3()
        .bg(rgb(theme::PANEL_ALT))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
}

fn code() -> Div {
    column()
        .font_family(theme::MONO)
        .text_size(px(12.))
        .line_height(px(20.))
}

fn notice(text: impl Into<String>) -> Div {
    div()
        .p_3()
        .text_size(px(12.))
        .text_color(rgb(theme::MUTED))
        .child(text.into())
}

fn capped_notice(rest: usize) -> Div {
    notice(format!(
        "{rest} more lines · Copy includes the complete text."
    ))
}

fn raw_text(event: &TraceEvent) -> String {
    if !event.raw.is_null() {
        return serde_json::to_string_pretty(&event.raw).unwrap_or_default();
    }
    serde_json::to_string_pretty(&serde_json::json!({
        "id": event.id,
        "parent_id": event.parent_id,
        "timestamp_ms": event.timestamp_ms,
        "duration_ms": event.duration_ms,
        "kind": event.kind.label(),
        "title": event.title(),
        "tokens": event.usage,
        "model": event.model,
        "cost_usd": event.cost_usd,
    }))
    .unwrap_or_default()
}
