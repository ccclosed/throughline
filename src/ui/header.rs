//! Session identity, view controls, and window-level feedback.

use gpui::{Div, FontWeight};

use super::components::*;
use super::*;
use crate::model::SessionSource;

impl TraceViewer {
    pub(super) fn render_header(&self, layout: Layout, cx: &mut Context<Self>) -> Div {
        let session = self.session.as_ref();
        let title = session.and_then(|s| s.title.clone()).unwrap_or_else(|| {
            self.source
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
        let follow_color = if self.live_follow {
            theme::ACCENT
        } else {
            theme::TEXT
        };
        row()
            .h(px(58.))
            .px_4()
            .gap_3()
            .flex_none()
            .bg(rgb(theme::PANEL_DEEP))
            .border_b_1()
            .border_color(rgb(theme::BORDER))
            .child(
                row()
                    .gap_2()
                    .flex_none()
                    .child(Icon::Trace.draw(26., theme::ACCENT))
                    .when(layout.width >= 660., |el| {
                        el.child(
                            div()
                                .text_size(px(18.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_BRIGHT))
                                .child("throughline"),
                        )
                    }),
            )
            .child(div().text_color(rgb(theme::MUTED)).child("/"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(15.))
                    .text_color(rgb(theme::TEXT_BRIGHT))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .when_some(session, |el, session| {
                let color = match session.source {
                    SessionSource::ClaudeCode => theme::ORANGE,
                    SessionSource::OpenCode => theme::BLUE,
                    SessionSource::Codex => theme::GREEN,
                    SessionSource::Generic => theme::MUTED,
                };
                el.when(layout.width >= 750., |el| {
                    el.child(
                        row()
                            .gap(px(6.))
                            .flex_none()
                            .text_size(px(12.))
                            .child(dot(color))
                            .child(session.source.label())
                            .when(layout.width >= 950., |el| {
                                el.when_some(session.model.clone(), |el, model| {
                                    el.child(div().text_color(rgb(theme::MUTED)).child("·"))
                                        .child(
                                            div()
                                                .max_w(px(220.))
                                                .truncate()
                                                .text_color(rgb(theme::MUTED))
                                                .child(model),
                                        )
                                })
                            }),
                    )
                })
                .child(
                    button("follow", "Follow latest event (L)")
                        .h(px(30.))
                        .px_3()
                        .border_1()
                        .border_color(rgb(if self.live_follow {
                            theme::ACCENT
                        } else {
                            theme::BORDER
                        }))
                        .bg(rgb(if self.live_follow {
                            theme::SELECTION
                        } else {
                            theme::PANEL
                        }))
                        .text_color(rgb(follow_color))
                        .font_weight(FontWeight::MEDIUM)
                        .child(Icon::Follow.draw(16., follow_color))
                        .child(if self.live_follow {
                            "Following"
                        } else {
                            "Follow"
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_live_follow(&ToggleLiveFollow, window, cx)
                        })),
                )
                .child(div().w(px(1.)).h(px(20.)).bg(rgb(theme::BORDER)))
                .child(
                    row()
                        .gap_1()
                        .child(
                            icon_button(
                                "sidebar-toggle",
                                "Toggle session sidebar (B)",
                                Icon::PanelLeft,
                                layout.sidebar > 0.,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.toggle_sidebar(&ToggleSidebar, window, cx)
                                },
                            )),
                        )
                        .child(
                            icon_button(
                                "inspector-toggle",
                                "Toggle inspector (I)",
                                Icon::PanelRight,
                                layout.inspector > 0.,
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.toggle_inspector(&ToggleInspector, window, cx)
                                },
                            )),
                        ),
                )
            })
    }

    fn retry(&self, cx: &mut Context<Self>) -> impl IntoElement {
        button("retry", "Retry loading trace")
            .bg(rgb(theme::PANEL_ALT))
            .child("Retry")
            .on_click(cx.listener(|this, _, _, cx| {
                this.status = Status::Loading;
                this.stream = Some(SessionStream::spawn(this.source.clone()));
                cx.notify();
            }))
    }

    pub(super) fn render_warning(&self, cx: &mut Context<Self>) -> Div {
        let Status::Failed(error) = &self.status else {
            return div();
        };
        row()
            .flex_none()
            .gap_2()
            .px_4()
            .py_1()
            .bg(rgb(theme::DIFF_DEL_BG))
            .child(Icon::Alert.draw(16., theme::RED))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("Showing last snapshot · {error}")),
            )
            .child(self.retry(cx))
    }

    pub(super) fn render_load_state(&self, cx: &mut Context<Self>) -> Div {
        let block = column()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap_3()
            .p_4();
        if let Status::Failed(error) = &self.status {
            block
                .child(Icon::Alert.draw(32., theme::RED))
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Could not open trace"),
                )
                .child(
                    div()
                        .max_w(px(560.))
                        .text_center()
                        .text_color(rgb(theme::MUTED))
                        .child(error.clone()),
                )
                .child(self.retry(cx))
        } else {
            block
                .child(Icon::Trace.draw(38., theme::ACCENT))
                .child("Loading trace…")
        }
    }

    pub(super) fn render_status_bar(&self, layout: Layout) -> Div {
        let hints: &[(&str, &str)] = if self.tool_menu.is_some() {
            &[("J K", "Move"), ("Enter", "Select tool"), ("Esc", "Cancel")]
        } else if self.search_active {
            &[("Enter", "Apply"), ("Esc", "Clear filters")]
        } else if layout.timeline == 0. {
            &[
                ("Esc", "Timeline"),
                ("J K", "Move"),
                ("Tab", "Inspector tab"),
                ("F", "Diff view"),
            ]
        } else {
            &[
                ("J K", "Move"),
                ("Enter", "Expand"),
                ("/", "Search"),
                ("T", "Tools"),
                ("E", "Errors"),
                ("Tab", "Inspector"),
                ("Z", "Focus"),
                ("B", "Sidebar"),
            ]
        };
        let limit = (layout.width / 150.) as usize;
        let path = self
            .session
            .as_ref()
            .and_then(|s| s.source_path.as_ref())
            .unwrap_or(&self.source.path);
        row()
            .h(px(33.))
            .flex_none()
            .px_3()
            .gap_3()
            .bg(rgb(theme::PANEL_DEEP))
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .text_size(px(11.))
            .text_color(rgb(theme::MUTED))
            .children(hints.iter().take(limit).map(|&(key, action)| {
                row()
                    .gap(px(5.))
                    .flex_none()
                    .child(keycap(key))
                    .child(action)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .child(path.display().to_string()),
            )
            .when_some(self.selected_event_index(), |el, ix| {
                el.child(
                    div()
                        .flex_none()
                        .text_color(rgb(theme::TEXT))
                        .child(format!(
                            "Event {} of {}",
                            ix + 1,
                            self.session.as_ref().map_or(0, Session::step_count)
                        )),
                )
            })
    }
}

pub(super) fn keycap(key: &'static str) -> Div {
    div()
        .flex_none()
        .text_center()
        .min_w(px(18.))
        .px_1()
        .line_height(px(16.))
        .text_size(px(10.))
        .text_color(rgb(theme::TEXT))
        .bg(rgb(theme::PANEL_ALT))
        .border_1()
        .border_color(rgb(theme::BORDER))
        .rounded_sm()
        .child(key)
}
