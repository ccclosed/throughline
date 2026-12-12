//! Center pane: the virtualized event timeline / waterfall.

use gpui::{AnyElement, CursorStyle, Div, WeakEntity, list};

use super::*;
use crate::parsers::common::format_duration;

impl TraceViewer {
    pub(super) fn render_timeline(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .child(
                div()
                    .h(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .border_b_1()
                    .border_color(rgb(theme::BORDER_SUBTLE))
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child("TIMELINE")
                    .child(format!(
                        "{} shown · {} total",
                        self.visible.len(),
                        self.session.as_ref().map(|s| s.events.len()).unwrap_or(0)
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(list(self.list_state.clone(), move |row, _window, cx| {
                        let Some(entity) = weak.upgrade() else {
                            return div().into_any_element();
                        };
                        let row_weak = weak.clone();
                        entity.read_with(cx, |this, _| this.render_timeline_row(row, row_weak))
                    })),
            )
    }

    fn render_timeline_row(&self, row: usize, weak: WeakEntity<Self>) -> AnyElement {
        let Some(session) = self.session.as_ref() else {
            return div().into_any_element();
        };
        let Some(&event_ix) = self.visible.get(row) else {
            return div().into_any_element();
        };
        let event = &session.events[event_ix];
        let selected = row == self.selected;
        let expanded = self.expanded.contains(&event.id);
        let depth = self.depths.get(event_ix).copied().unwrap_or(0).min(10);
        let start = session.started_at_ms.unwrap_or(0);
        let relative = event
            .timestamp_ms
            .map(|ts| format_duration((ts - start).max(0) as u64))
            .unwrap_or_else(|| "–".to_string());
        let color = event_color(event);
        let max_tokens = self.max_event_tokens.max(1);
        let fraction = (event.usage.total() as f32 / max_tokens as f32).clamp(0.0, 1.0);
        let click_weak = weak.clone();

        div()
            .id(format!("timeline-row-{row}"))
            .flex()
            .flex_col()
            .px_3()
            .py_1()
            .border_b_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .bg(if selected {
                rgb(theme::SELECTION)
            } else {
                rgb(theme::BG)
            })
            .cursor(CursorStyle::PointingHand)
            .hover(|style| style.bg(rgb(theme::PANEL_ALT)))
            .on_click(move |_, _, cx| {
                let _ = click_weak.update(cx, |this, cx| {
                    this.select_row(row);
                    cx.notify();
                });
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl(px(depth as f32 * 14.))
                    .child(
                        div()
                            .w(px(58.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(relative),
                    )
                    .child(
                        div()
                            .w(px(14.))
                            .flex_shrink_0()
                            .text_sm()
                            .text_color(rgb(color))
                            .child(event_glyph(event)),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(color))
                            .child(event.kind.label()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(rgb(if event.is_error() {
                                theme::RED
                            } else {
                                theme::TEXT_BRIGHT
                            }))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(event.title()),
                    )
                    .child(
                        div()
                            .w(px(60.))
                            .h(px(4.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(rgb(theme::PANEL_ALT))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(color))
                                    .w(px(60. * fraction)),
                            ),
                    )
                    .when_some(event.usage_badge(), |this, badge| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::ACCENT))
                                .child(format!("{badge} tok")),
                        )
                    })
                    .when_some(event.duration_ms, |this, ms| {
                        let fraction =
                            (ms as f32 / self.max_event_duration as f32).clamp(0.0, 1.0);
                        this.child(
                            div()
                                .w(px(40.))
                                .h(px(4.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(rgb(theme::PANEL_ALT))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .bg(rgb(theme::YELLOW))
                                        .w(px(40. * fraction)),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::MUTED))
                                .child(format_duration(ms)),
                        )
                    })
                    .when(event.is_error(), |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::RED))
                                .child("error"),
                        )
                    })
                    .child(
                        div()
                            .w(px(12.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .child(if expanded { "▾" } else { "▸" }),
                    ),
            )
            .when(expanded, |this| this.child(self.render_event_details(event)))
            .into_any_element()
    }

    fn render_event_details(&self, event: &TraceEvent) -> Div {
        let mut details = div()
            .flex()
            .flex_col()
            .gap_1()
            .pl(px(84.))
            .pr_2()
            .pb_1();
        match &event.kind {
            EventKind::ToolCall(call) => {
                let input = serde_json::to_string_pretty(&call.input).unwrap_or_default();
                details = details.child(text_preview(&input, 8, theme::TEXT, true));
                if call.kind.is_diff() {
                    if let Some(session) = &self.session {
                        for change in session
                            .file_changes
                            .iter()
                            .filter(|change| change.event_id == event.id)
                            .take(2)
                        {
                            details = details.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::GREEN))
                                    .child(format!(
                                        "{}  +{} −{}",
                                        sidebar::short_path(&change.path),
                                        change.additions,
                                        change.deletions
                                    )),
                            );
                            let diff: String = change
                                .unified_diff()
                                .lines()
                                .take(6)
                                .collect::<Vec<_>>()
                                .join("\n");
                            details = details.child(text_preview(&diff, 6, theme::MUTED, true));
                        }
                    }
                }
            }
            EventKind::ToolResult(result) => {
                details = details.child(text_preview(&result.output, 6, theme::MUTED, true));
            }
            _ => {
                if let Some(body) = event.body() {
                    details = details.child(text_preview(body, 8, theme::TEXT, false));
                }
            }
        }
        details
    }
}

fn text_preview(text: &str, max_lines: usize, color: u32, mono: bool) -> Div {
    let total = text.lines().count();
    let lines: Vec<&str> = text.lines().take(max_lines).collect();
    div()
        .flex()
        .flex_col()
        .text_xs()
        .text_color(rgb(color))
        .when(mono, |this| this.font_family("monospace"))
        .children(
            lines
                .into_iter()
                .map(|line| div().whitespace_nowrap().child(line.to_string())),
        )
        .when(total > max_lines, |this| {
            this.child(
                div()
                    .text_color(rgb(theme::MUTED))
                    .child(format!("… {} more lines", total - max_lines)),
            )
        })
}

pub(super) fn event_color(event: &TraceEvent) -> u32 {
    if event.is_error() {
        return theme::RED;
    }
    match &event.kind {
        EventKind::UserPrompt { .. } => theme::ACCENT,
        EventKind::AssistantMessage { .. } => theme::TEXT_BRIGHT,
        EventKind::AssistantThought { .. } => theme::PURPLE,
        EventKind::ToolCall(call) => match call.kind {
            ToolKind::Bash => theme::YELLOW,
            ToolKind::FileEdit | ToolKind::FileWrite | ToolKind::Patch => theme::GREEN,
            ToolKind::FileRead | ToolKind::Grep | ToolKind::Glob => theme::CYAN,
            ToolKind::SubagentSpawn => theme::ORANGE,
            ToolKind::WebFetch | ToolKind::WebSearch => theme::ACCENT,
            ToolKind::Todo => theme::PURPLE,
            ToolKind::Other => theme::TEXT,
        },
        EventKind::ToolResult(_) => theme::MUTED,
        EventKind::Error { .. } => theme::RED,
    }
}

fn event_glyph(event: &TraceEvent) -> &'static str {
    match &event.kind {
        EventKind::UserPrompt { .. } => "›",
        EventKind::AssistantMessage { .. } => "◆",
        EventKind::AssistantThought { .. } => "✻",
        EventKind::ToolCall(call) => call.kind.glyph(),
        EventKind::ToolResult(_) => "↳",
        EventKind::Error { .. } => "!",
    }
}
