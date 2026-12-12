//! Header: session identity, aggregate stats, search and filter controls.

use gpui::{CursorStyle, Div, FontWeight};

use super::*;
use crate::parsers::common::format_duration;

const TOOL_FILTERS: [(Option<ToolKind>, &str); 9] = [
    (None, "all"),
    (Some(ToolKind::Bash), "shell"),
    (Some(ToolKind::FileEdit), "edit"),
    (Some(ToolKind::FileRead), "read"),
    (Some(ToolKind::Grep), "grep"),
    (Some(ToolKind::SubagentSpawn), "agent"),
    (Some(ToolKind::WebFetch), "fetch"),
    (Some(ToolKind::Patch), "patch"),
    (Some(ToolKind::Todo), "plan"),
];

impl TraceViewer {
    pub(super) fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.session.as_ref();
        let title = session
            .and_then(|s| s.title.clone())
            .unwrap_or_else(|| {
                self.source
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("throughline")
                    .to_string()
            });
        let source_label = session.map(|s| s.source.label()).unwrap_or("detecting…");
        let source_color = match session.map(|s| s.source) {
            Some(crate::model::SessionSource::ClaudeCode) => theme::ORANGE,
            Some(crate::model::SessionSource::OpenCode) => theme::CYAN,
            Some(crate::model::SessionSource::Codex) => theme::GREEN,
            _ => theme::MUTED,
        };
        let model = session.and_then(|s| s.model.clone()).unwrap_or_default();
        let path = self.source.path.display().to_string();

        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(theme::PANEL))
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .pt_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_BRIGHT))
                                    .child("throughline"),
                            )
                            .child(badge(source_label, source_color))
                            .when(!model.is_empty(), |this| {
                                this.child(badge(model, theme::PURPLE))
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(theme::TEXT_BRIGHT))
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::MUTED))
                            .max_w(px(420.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(path),
                    ),
            )
            .child(match session {
                Some(session) => self.render_stats(session),
                None => div().px_3().py_1().text_sm().text_color(rgb(theme::MUTED)).child(
                    match &self.status {
                        Status::Failed(err) => format!("failed to load trace: {err}"),
                        _ => "loading trace…".to_string(),
                    },
                ),
            })
            .child(self.render_toolbar(cx))
    }

    fn render_stats(&self, session: &Session) -> Div {
        let cache = format!("{:.1}%", session.cache_hit_rate() * 100.0);
        let duration = session
            .duration_ms()
            .map(format_duration)
            .unwrap_or_else(|| "–".to_string());
        let errors = session.error_count();
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .flex_wrap()
            .child(stat_chip(
                "tokens",
                compact_count(session.usage.total()),
                theme::ACCENT,
            ))
            .child(stat_chip("cache hit", cache, theme::CYAN))
            .child(stat_chip("cost", session.cost_label(), theme::GREEN))
            .child(stat_chip("steps", session.step_count().to_string(), theme::TEXT_BRIGHT))
            .child(stat_chip(
                "errors",
                errors.to_string(),
                if errors > 0 { theme::RED } else { theme::MUTED },
            ))
            .child(stat_chip("duration", duration, theme::YELLOW))
            .child(stat_chip(
                "subagents",
                session.subagent_count().to_string(),
                theme::ORANGE,
            ))
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .pb_2()
            .child(self.render_search_box(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_wrap()
                    .children(TOOL_FILTERS.into_iter().map(|(tool, label)| {
                        let active = self.filter.tool == tool;
                        div()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .text_xs()
                            .cursor(CursorStyle::PointingHand)
                            .bg(if active {
                                rgb(theme::ACCENT)
                            } else {
                                rgb(theme::PANEL_ALT)
                            })
                            .text_color(if active {
                                rgb(theme::BG)
                            } else {
                                rgb(theme::TEXT)
                            })
                            .hover(|style| style.bg(rgb(theme::SELECTION)))
                            .id(format!("tool-filter-{label}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.filter.tool = if this.filter.tool == tool {
                                    None
                                } else {
                                    tool
                                };
                                this.refresh_visible();
                                cx.notify();
                            }))
                            .child(label)
                    })),
            )
            .child(chip_button(
                format!("errors {}", self.session.as_ref().map(|s| s.error_count()).unwrap_or(0)),
                self.filter.errors_only,
                theme::RED,
                cx.listener(|this, _, _, cx| {
                    this.filter.errors_only = !this.filter.errors_only;
                    this.refresh_visible();
                    cx.notify();
                }),
            ))
            .child(chip_button(
                "live follow".to_string(),
                self.live_follow,
                theme::GREEN,
                cx.listener(|this, _, _, cx| {
                    this.live_follow = !this.live_follow;
                    if this.live_follow {
                        this.selected = this.visible.len().saturating_sub(1);
                        this.list_state.scroll_to_end();
                    }
                    cx.notify();
                }),
            ))
    }

    fn render_search_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chars: Vec<char> = self.filter.query.chars().collect();
        let cursor = self.search_cursor.min(chars.len());
        let before: String = chars[..cursor].iter().collect();
        let after: String = chars[cursor..].iter().collect();
        let active = self.search_active;
        div()
            .flex_1()
            .min_w(px(220.))
            .h(px(28.))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(if active { theme::ACCENT } else { theme::BORDER }))
            .bg(rgb(theme::BG))
            .cursor(CursorStyle::IBeam)
            .id("search-box")
            .on_click(cx.listener(|this, _, _, cx| {
                this.search_active = true;
                this.search_cursor = this.filter.query.chars().count();
                cx.notify();
            }))
            .child(div().text_color(rgb(theme::ACCENT)).child("/"))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_sm()
                    .when(!active && self.filter.query.is_empty(), |this| {
                        this.child(div().text_color(rgb(theme::MUTED)).child("filter events…"))
                    })
                    .child(before)
                    .when(active, |this| {
                        this.child(div().text_color(rgb(theme::ACCENT)).child("▏"))
                    })
                    .child(after),
            )
            .when(self.filter.is_active(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::MUTED))
                        .child(format!("{} matches", self.visible.len())),
                )
            })
    }

    pub(super) fn render_status_bar(&self) -> impl IntoElement {
        let hints = [
            "q quit",
            "j/k move",
            "enter expand",
            "/ search",
            "esc reset",
            "l live",
            "tab inspector",
            "f diff mode",
        ];
        div()
            .h(px(24.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .bg(rgb(theme::PANEL_DEEP))
            .border_t_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .text_xs()
            .text_color(rgb(theme::MUTED))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .children(hints.into_iter().map(|hint| div().child(hint))),
            )
            .child(
                div().flex().items_center().gap_2().child(format!(
                    "{} / {} events",
                    self.visible.len(),
                    self.session.as_ref().map(|s| s.events.len()).unwrap_or(0)
                )),
            )
    }
}

pub(super) fn badge(text: impl Into<String>, color: u32) -> Div {
    div()
        .px_2()
        .py_1()
        .rounded_sm()
        .text_xs()
        .bg(rgb(color))
        .text_color(rgb(theme::BG))
        .child(text.into())
}

fn stat_chip(label: &str, value: String, color: u32) -> Div {
    div()
        .flex()
        .flex_col()
        .px_2()
        .py_1()
        .rounded_md()
        .bg(rgb(theme::PANEL_ALT))
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::MUTED))
                .child(label.to_string()),
        )
        .child(div().text_sm().text_color(rgb(color)).child(value))
}

fn chip_button(
    label: String,
    active: bool,
    color: u32,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let id = format!("chip-{label}");
    div()
        .px_2()
        .py_1()
        .rounded_sm()
        .text_xs()
        .cursor(CursorStyle::PointingHand)
        .bg(if active {
            rgb(color)
        } else {
            rgb(theme::PANEL_ALT)
        })
        .text_color(if active {
            rgb(theme::BG)
        } else {
            rgb(theme::TEXT)
        })
        .hover(|style| style.bg(rgb(theme::SELECTION)))
        .id(id)
        .on_click(on_click)
        .child(label)
}
