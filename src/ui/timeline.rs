//! Virtualized event rows. Timing and usage stay aligned across nesting levels.

use gpui::{
    AnyElement, CursorStyle, Div, FontWeight, HighlightStyle, Role, StyledText, WeakEntity, list,
};

use super::components::*;
use super::*;
use crate::model::first_line;
use crate::parsers::common::format_duration;

#[derive(Clone, Copy)]
struct Columns {
    tokens: bool,
    latency: bool,
}

impl TraceViewer {
    pub(super) fn render_timeline(&self, layout: Layout, cx: &mut Context<Self>) -> Div {
        let Some(session) = &self.session else {
            return div();
        };
        let columns = Columns {
            tokens: self.index.max_tokens > 0,
            latency: self.index.max_duration > 0
                && (layout.timeline >= 580. || self.index.max_tokens == 0),
        };
        let filtered = self.filter.is_active();
        let total = session.step_count();
        let shown = if filtered {
            format!("{} / {total}", self.visible.len())
        } else {
            total.to_string()
        };
        let mut pane = column()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(
                pane_header("Timeline")
                    .child(count(shown, theme::TEXT))
                    .when(filtered, |el| el.child(self.clear_button("reset", cx)))
                    .child(div().flex_1())
                    .when_some(session.duration_ms(), |el, ms| {
                        el.child(
                            row()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .text_color(rgb(theme::MUTED))
                                .child(Icon::Clock.draw(14., theme::MUTED))
                                .child(format_duration(ms)),
                        )
                    }),
            )
            .child(self.render_filters(cx));
        if self.visible.is_empty() {
            return pane.child(
                column()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .gap_2()
                    .child(Icon::Find.draw(26., theme::MUTED))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if filtered {
                                "No matching events"
                            } else {
                                "No events yet"
                            }),
                    )
                    .child(div().text_color(rgb(theme::MUTED)).child(if filtered {
                        "Try a different search or tool."
                    } else {
                        "New events will appear here."
                    }))
                    .when(filtered, |el| {
                        el.child(self.clear_button("empty-reset", cx))
                    }),
            );
        }
        let weak = cx.weak_entity();
        pane = pane.child(
            row()
                .flex_none()
                .h(px(30.))
                .gap_2()
                .px_4()
                .bg(rgb(theme::PANEL))
                .border_y_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .text_size(px(11.))
                .text_color(rgb(theme::MUTED))
                .child(div().w(px(61.)).child("Elapsed"))
                .child(div().flex_1().child("Event"))
                .when(columns.tokens, |el| el.child(metric_label("Tokens")))
                .when(columns.latency, |el| el.child(metric_label("Duration")))
                .child(div().w(px(14.))),
        );
        pane.child(
            list(self.list_state.clone(), move |ix, _, cx| {
                let Some(entity) = weak.upgrade() else {
                    return div().into_any_element();
                };
                entity
                    .read(cx)
                    .render_timeline_row(ix, columns, weak.clone())
            })
            .flex_1()
            .min_h_0()
            .w_full(),
        )
    }

    fn render_timeline_row(
        &self,
        row_ix: usize,
        columns: Columns,
        weak: WeakEntity<Self>,
    ) -> AnyElement {
        let (Some(session), Some(&ix)) = (&self.session, self.visible.get(row_ix)) else {
            return div().into_any_element();
        };
        let event = &session.events[ix];
        let selected = row_ix == self.selected;
        let expanded = self.expanded.contains(&event.id);
        let indent = self.index.depths[ix].min(4) as f32 * 12.;
        let color = event_color(event);
        let title = event_summary(event);
        let error = event.is_error();
        let background = if selected {
            theme::SELECTION
        } else if error {
            theme::DIFF_DEL_BG
        } else {
            theme::BG
        };
        let elapsed = event
            .timestamp_ms
            .zip(session.started_at_ms)
            .map(|(ts, start)| format_duration(ts.saturating_sub(start).max(0) as u64))
            .unwrap_or_else(|| "—".into());
        let mut line = row()
            .gap_2()
            .pl(px(13.))
            .pr_4()
            .h(px(theme::ROW_HEIGHT - 1.))
            .flex_none()
            .child(
                div()
                    .w(px(61.))
                    .flex_none()
                    .font_family(theme::MONO)
                    .text_size(px(11.))
                    .text_color(rgb(theme::MUTED))
                    .child(elapsed),
            )
            .child(
                row()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .pl(px(indent))
                    .child(event_badge(event))
                    .child(
                        div()
                            .w(px(57.))
                            .flex_none()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(color))
                            .child(event_label(event)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(if error {
                                theme::RED
                            } else if selected {
                                theme::TEXT_BRIGHT
                            } else {
                                theme::TEXT
                            }))
                            .child(matched_text(title.clone(), &self.filter.query)),
                    ),
            );
        if columns.tokens {
            line = line.child(metric(
                event.usage_badge(),
                event.usage.total(),
                self.index.max_tokens,
                theme::BLUE,
            ));
        }
        if columns.latency {
            line = line.child(metric(
                event.duration_ms.map(format_duration),
                event.duration_ms.unwrap_or_default(),
                self.index.max_duration,
                theme::YELLOW,
            ));
        }
        line = line.child(Icon::from_open(expanded).draw(
            14.,
            if selected {
                theme::ACCENT
            } else {
                theme::MUTED
            },
        ));
        column()
            .id(("timeline-row", ix))
            .role(Role::Button)
            .aria_label(format!("{} {title}", event_label(event)))
            .aria_selected(selected)
            .aria_expanded(expanded)
            .w_full()
            .overflow_hidden()
            .bg(rgb(background))
            .border_b_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .cursor(CursorStyle::PointingHand)
            .when(!selected && !error, |el| {
                el.hover(|s| s.bg(rgb(theme::HOVER)))
            })
            .on_click(move |_, _, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.select_row(row_ix);
                    cx.notify();
                });
            })
            .child(
                column()
                    .border_l(px(3.))
                    .border_color(rgb(if selected {
                        theme::ACCENT
                    } else if error {
                        theme::RED
                    } else {
                        background
                    }))
                    .child(line)
                    .when(expanded, |el| {
                        el.child(self.render_event_details(event, ix))
                    }),
            )
            .into_any_element()
    }

    fn render_event_details(&self, event: &TraceEvent, ix: usize) -> Div {
        let mut details = column()
            .gap_2()
            .ml(px(82.))
            .mr_4()
            .mb_3()
            .p_3()
            .rounded_md()
            .bg(rgb(theme::PANEL_DEEP))
            .text_size(px(12.))
            .line_height(px(19.));
        let input;
        let body = match &event.kind {
            EventKind::ToolCall(call) => {
                input = serde_json::to_string_pretty(&call.input).unwrap_or_default();
                input.as_str()
            }
            _ => event.body().unwrap_or_default(),
        };
        details = details.child(text_preview(body));
        if let Some(session) = &self.session
            && let Some(changes) = self.index.changes.get(&ix)
        {
            for &change_ix in changes.iter().take(2) {
                let change = &session.file_changes[change_ix];
                details = details
                    .child(
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_ellipsis_start()
                                    .child(change.path.display().to_string()),
                            )
                            .child(line_stats(change.additions, change.deletions)),
                    )
                    .child(text_preview(&change.unified_diff()));
            }
        }
        details
    }
}

fn metric_label(label: &'static str) -> Div {
    div().w(px(60.)).text_right().child(label)
}

fn metric(value: Option<String>, n: u64, max: u64, color: u32) -> Div {
    column()
        .w(px(60.))
        .flex_none()
        .items_end()
        .gap(px(3.))
        .when_some(value, |el, value| {
            el.child(
                div()
                    .text_size(px(11.))
                    .font_family(theme::MONO)
                    .text_color(rgb(theme::TEXT))
                    .child(value),
            )
            .child(
                row()
                    .w(px(48.))
                    .h(px(3.))
                    .rounded_full()
                    .bg(rgb(theme::BORDER))
                    .when(n > 0, |el| {
                        el.child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(color))
                                .w(px((48. * n as f32 / max.max(1) as f32).max(2.))),
                        )
                    }),
            )
        })
}

fn text_preview(text: &str) -> Div {
    let lines = text.lines().count();
    column()
        .font_family(theme::MONO)
        .children(
            text.lines()
                .take(6)
                .map(|line| div().truncate().child(line.to_string())),
        )
        .when(lines > 6, |el| {
            el.child(
                div()
                    .text_color(rgb(theme::MUTED))
                    .child(format!("{} more lines", lines - 6)),
            )
        })
}

fn matched_text(title: String, query: &str) -> StyledText {
    let mut highlights = Vec::new();
    if !query.is_empty() {
        // Keep offsets in the original UTF-8 string, including for case folds of different lengths.
        let target = query.to_lowercase();
        let mut next = 0;
        for (start, _) in title.char_indices() {
            if start < next {
                continue;
            }
            let mut end = start;
            let mut candidate = title[start..].chars().flat_map(|ch| {
                end += ch.len_utf8();
                ch.to_lowercase()
            });
            if target.chars().all(|ch| candidate.next() == Some(ch)) {
                next = end;
                highlights.push((
                    start..end,
                    HighlightStyle {
                        color: Some(rgb(theme::BG).into()),
                        background_color: Some(rgb(theme::YELLOW).into()),
                        ..Default::default()
                    },
                ));
            }
        }
    }
    StyledText::new(title).with_highlights(highlights)
}

pub(super) fn event_summary(event: &TraceEvent) -> String {
    match &event.kind {
        EventKind::ToolCall(call) if !call.summary.is_empty() => first_line(&call.summary, 160),
        EventKind::ToolResult(result) if result.output.trim().is_empty() => "No output".into(),
        EventKind::ToolResult(result) => first_line(&result.output, 160),
        _ => event.title(),
    }
}

pub(super) fn event_label(event: &TraceEvent) -> &'static str {
    if event.is_error() {
        "error"
    } else {
        event.kind.label()
    }
}

pub(super) fn event_badge(event: &TraceEvent) -> Div {
    let icon = match &event.kind {
        _ if event.is_error() => Icon::Alert,
        EventKind::UserPrompt { .. } => Icon::Prompt,
        EventKind::AssistantMessage { .. } => Icon::Message,
        EventKind::AssistantThought { .. } => Icon::Thought,
        EventKind::ToolCall(call) => tool_icon(call.kind),
        EventKind::ToolResult(_) => Icon::Result,
        EventKind::Error { .. } => Icon::Alert,
    };
    let color = event_color(event);
    row()
        .size(px(24.))
        .flex_none()
        .justify_center()
        .rounded_md()
        .bg(rgb(color).alpha(0.1))
        .child(icon.draw(15., color))
}

pub(super) fn tool_icon(tool: ToolKind) -> Icon {
    match tool {
        ToolKind::Bash => Icon::Terminal,
        ToolKind::FileEdit | ToolKind::FileWrite => Icon::Write,
        ToolKind::Patch => Icon::Diff,
        ToolKind::FileRead => Icon::Read,
        ToolKind::Grep | ToolKind::Glob => Icon::Find,
        ToolKind::SubagentSpawn => Icon::Branch,
        ToolKind::WebFetch | ToolKind::WebSearch => Icon::Web,
        ToolKind::Todo => Icon::Plan,
        ToolKind::Other => Icon::Tool,
    }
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
            ToolKind::FileRead | ToolKind::Grep | ToolKind::Glob => theme::BLUE,
            ToolKind::SubagentSpawn => theme::ORANGE,
            ToolKind::WebFetch | ToolKind::WebSearch => theme::ACCENT,
            ToolKind::Todo => theme::PURPLE,
            ToolKind::Other => theme::TEXT,
        },
        EventKind::ToolResult(_) => theme::MUTED,
        EventKind::Error { .. } => theme::RED,
    }
}
