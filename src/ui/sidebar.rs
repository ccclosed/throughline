//! Left pane: the session / subagent tree and the changed-file index.

use std::path::Path;

use gpui::{CursorStyle, Div, FontWeight};

use super::*;
use crate::parsers::common::format_duration;

impl TraceViewer {
    pub(super) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(300.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(theme::PANEL))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .h(px(28.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px_3()
                    .border_b_1()
                    .border_color(rgb(theme::BORDER_SUBTLE))
                    .text_xs()
                    .text_color(rgb(theme::MUTED))
                    .child("SESSIONS & SUBAGENTS"),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .id("sidebar-scroll")
                    .overflow_y_scroll()
                    .p_2()
                    .child(match &self.session {
                        Some(session) => self.render_session_node(session, cx),
                        None => div().p_2().text_sm().text_color(rgb(theme::MUTED)).child(
                            match &self.status {
                                Status::Failed(err) => format!("Failed: {err}"),
                                _ => "Loading session…".to_string(),
                            },
                        ),
                    }),
            )
    }

    fn render_session_node(&self, session: &Session, cx: &mut Context<Self>) -> Div {
        let collapse_key = session.id.clone();
        let collapsed = self.collapsed.contains(&collapse_key);
        let title = session
            .title
            .clone()
            .unwrap_or_else(|| "(untitled session)".to_string());

        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_1()
                    .py_1()
                    .rounded_sm()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(rgb(theme::PANEL_ALT)))
                    .id("session-node")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed.remove(&collapse_key) {
                            this.collapsed.insert(collapse_key.clone());
                        }
                        cx.notify();
                    }))
                    .child(chevron(collapsed))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_BRIGHT))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title),
                    ),
            )
            .when(!collapsed, |this| {
                this.child(meta_row("source", session.source.label().to_string()))
                    .child(meta_row(
                        "model",
                        session.model.clone().unwrap_or_else(|| "unknown".into()),
                    ))
                    .child(meta_row(
                        "tokens",
                        format!(
                            "{} · cache {:.0}%",
                            compact_count(session.usage.total()),
                            session.cache_hit_rate() * 100.0
                        ),
                    ))
                    .child(meta_row("cost", session.cost_label()))
                    .child(meta_row(
                        "steps",
                        format!(
                            "{}{}",
                            session.step_count(),
                            session
                                .duration_ms()
                                .map(|d| format!(" · {}", format_duration(d)))
                                .unwrap_or_default()
                        ),
                    ))
                    .when_some(session.cwd.clone(), |this, cwd| {
                        this.child(meta_row("cwd", cwd.display().to_string()))
                    })
                    .child(self.render_subagent_section(session, cx))
                    .child(self.render_error_section(session, cx))
                    .child(self.render_file_section(session, cx))
            })
    }

    fn render_subagent_section(&self, session: &Session, cx: &mut Context<Self>) -> Div {
        let subagents: Vec<(usize, &TraceEvent)> = session
            .events
            .iter()
            .enumerate()
            .filter(|(_, event)| event.tool_kind() == Some(ToolKind::SubagentSpawn))
            .collect();
        if subagents.is_empty() {
            return div();
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap_1()
            .mt_2()
            .child(section_label(format!("SUBAGENTS ({})", subagents.len())));
        for (event_ix, event) in subagents {
            let EventKind::ToolCall(call) = &event.kind else {
                continue;
            };
            let children = session.children_of(Some(&event.id));
            let tokens: u64 = children
                .iter()
                .map(|&ix| session.events[ix].usage.total())
                .sum();
            let result = session.events.iter().find_map(|e| match &e.kind {
                EventKind::ToolResult(result) if result.call_id == call.call_id => Some(result),
                _ => None,
            });
            let (status, status_color) = match result {
                Some(result) if result.is_error => ("error", theme::RED),
                Some(_) => ("done", theme::GREEN),
                None => ("running", theme::YELLOW),
            };
            let duration = event
                .duration_ms
                .map(format_duration)
                .unwrap_or_else(|| "–".to_string());
            let child_rows: Vec<(usize, String)> = children
                .iter()
                .take(8)
                .map(|&ix| (ix, session.events[ix].title()))
                .collect();

            section = section.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .pl_2()
                            .py_1()
                            .rounded_sm()
                            .cursor(CursorStyle::PointingHand)
                            .hover(|style| style.bg(rgb(theme::PANEL_ALT)))
                            .id(format!("subagent-{event_ix}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.reveal_event(event_ix);
                                cx.notify();
                            }))
                            .child(status_dot(status_color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(call.summary.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .child(duration),
                            )
                            .when(tokens > 0, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::ACCENT))
                                        .child(format!("{} tok", compact_count(tokens))),
                                )
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(status_color))
                                    .child(status),
                            ),
                    )
                    .children(child_rows.into_iter().map(|(child_ix, title)| {
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .pl(px(30.))
                            .py_1()
                            .rounded_sm()
                            .cursor(CursorStyle::PointingHand)
                            .hover(|style| style.bg(rgb(theme::PANEL_ALT)))
                            .id(format!("subagent-child-{child_ix}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.reveal_event(child_ix);
                                cx.notify();
                            }))
                            .child(div().text_xs().text_color(rgb(theme::MUTED)).child("·"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::MUTED))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(title),
                            )
                    })),
            );
        }
        section
    }

    fn render_error_section(&self, session: &Session, cx: &mut Context<Self>) -> Div {
        let errors: Vec<(usize, &TraceEvent)> = session
            .events
            .iter()
            .enumerate()
            .filter(|(_, event)| event.is_error())
            .collect();
        if errors.is_empty() {
            return div();
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .mt_2()
            .child(section_label(format!("ERRORS ({})", errors.len())))
            .children(errors.into_iter().take(20).map(|(event_ix, event)| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(rgb(theme::PANEL_ALT)))
                    .id(format!("error-{event_ix}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.reveal_event(event_ix);
                        cx.notify();
                    }))
                    .child(status_dot(theme::RED))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::RED))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(event.title()),
                    )
            }))
    }

    fn render_file_section(&self, session: &Session, cx: &mut Context<Self>) -> Div {
        if session.file_changes.is_empty() {
            return div();
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .mt_2()
            .child(section_label(format!("FILES ({})", session.file_changes.len())))
            .children(session.file_changes.iter().take(60).map(|change| {
                let event_ix = session.event_index(&change.event_id);
                let path = short_path(&change.path);
                let stats = format!("+{} −{}", change.additions, change.deletions);
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(rgb(theme::PANEL_ALT)))
                    .id(format!("file-{}", change.event_id))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(event_ix) = event_ix {
                            this.reveal_event(event_ix);
                            this.inspector_tab = InspectorTab::Diff;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(rgb(theme::TEXT))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(path),
                    )
                    .child(div().text_xs().text_color(rgb(theme::GREEN)).child(stats))
            }))
    }
}

pub(super) fn chevron(collapsed: bool) -> Div {
    div()
        .w(px(12.))
        .flex_shrink_0()
        .text_xs()
        .text_color(rgb(theme::MUTED))
        .child(if collapsed { "▸" } else { "▾" })
}

fn status_dot(color: u32) -> Div {
    div().size(px(6.)).flex_shrink_0().rounded_full().bg(rgb(color))
}

fn meta_row(label: &str, value: String) -> Div {
    div()
        .flex()
        .items_start()
        .gap_1()
        .pl_2()
        .text_xs()
        .child(
            div()
                .w(px(46.))
                .flex_shrink_0()
                .text_color(rgb(theme::MUTED))
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(rgb(theme::TEXT))
                .child(value),
        )
}

fn section_label(label: String) -> Div {
    div()
        .px_2()
        .pt_1()
        .text_xs()
        .text_color(rgb(theme::MUTED))
        .child(label)
}

pub(super) fn short_path(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .rev()
        .take(3)
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    parts.into_iter().rev().collect::<Vec<_>>().join("/")
}
