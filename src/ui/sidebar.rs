//! Session overview and direct links into the trace.

use gpui::{Div, FontWeight, Stateful, relative};

use super::components::*;
use super::*;
use crate::model::pricing_for;
use crate::parsers::common::{format_duration, format_timestamp_utc};

impl TraceViewer {
    pub(super) fn render_sidebar(&self, layout: Layout, cx: &mut Context<Self>) -> Div {
        let Some(session) = &self.session else {
            return div();
        };
        let index = &self.index;
        let selected = self.selected_event_index();
        let current_prompt = selected.and_then(|ix| {
            let end = index.prompts.partition_point(|&prompt| prompt <= ix);
            index.prompts[..end].last().copied()
        });
        let sidebar = column()
            .w(px(layout.sidebar))
            .h_full()
            .flex_none()
            .bg(rgb(theme::PANEL))
            .border_r_1()
            .border_color(rgb(theme::BORDER))
            .child(
                pane_header("Session")
                    .justify_between()
                    .when(layout.timeline == 0., |el| {
                        el.child(
                            button("back-from-session", "Back to timeline")
                                .child("Timeline")
                                .child(Icon::Right.draw(14., theme::MUTED))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.panels.show_timeline();
                                    cx.notify();
                                })),
                        )
                    }),
            );
        let mut content = div()
            .id("sidebar-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb_3()
            .child(self.overview(session, layout));
        if !index.prompts.is_empty() {
            content = content.child(self.section("Prompts", index.prompts.len(), cx, || {
                column().children(index.prompts.iter().enumerate().map(|(n, &ix)| {
                    let title = session.events[ix].title();
                    let active = current_prompt == Some(ix);
                    nav_row(("prompt", ix), &title, active)
                        .child(
                            div()
                                .w(px(16.))
                                .flex_none()
                                .font_family(theme::MONO)
                                .text_size(px(11.))
                                .text_color(rgb(if active { theme::ACCENT } else { theme::MUTED }))
                                .child((n + 1).to_string()),
                        )
                        .child(div().min_w_0().truncate().child(title))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.reveal_event(ix);
                            cx.notify();
                        }))
                }))
            }));
        }
        if !index.agents.is_empty() {
            content = content.child(self.section("Subagents", index.agents.len(), cx, || {
                column().children(
                    index
                        .agents
                        .iter()
                        .map(|&ix| self.subagent(session, ix, cx)),
                )
            }));
        }
        if !index.files.is_empty() {
            content = content.child(self.section("File changes", index.files.len(), cx, || {
                column().children(index.files.iter().enumerate().map(|(n, &(ix, offset))| {
                    let change = &session.file_changes[index.changes[&ix][offset]];
                    let name = change
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy();
                    let path = change.path.display().to_string();
                    let active = selected == Some(ix) && self.change_ix == offset;
                    nav_row(("change", n), &path, active)
                        .tooltip(move |_, cx| cx.new(|_| Hint(path.clone().into())).into())
                        .child(
                            Icon::File.draw(15., if active { theme::ACCENT } else { theme::MUTED }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_ellipsis_middle()
                                .child(name.into_owned()),
                        )
                        .child(line_stats(change.additions, change.deletions))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.reveal_event(ix);
                            this.panels
                                .show_inspector(window.viewport_size().width.as_f32());
                            this.change_ix = offset;
                            this.inspector_tab = InspectorTab::Diff;
                            this.reset_inspector();
                            cx.notify();
                        }))
                }))
            }));
        }
        if !index.errors.is_empty() {
            content = content.child(self.section("Errors", index.errors.len(), cx, || {
                column().children(index.errors.iter().map(|&ix| {
                    let title = timeline::event_summary(&session.events[ix]);
                    nav_row(("error", ix), &title, selected == Some(ix))
                        .child(Icon::Alert.draw(15., theme::RED))
                        .child(
                            div()
                                .truncate()
                                .min_w_0()
                                .text_color(rgb(theme::RED))
                                .child(title),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.reveal_event(ix);
                            cx.notify();
                        }))
                }))
            }));
        }
        sidebar.child(content)
    }

    fn overview(&self, session: &Session, layout: Layout) -> Div {
        let usage = session.usage;
        let total = usage.total();
        let parts = [
            ("Input", usage.input, theme::BLUE),
            ("Output", usage.output, theme::PURPLE),
            ("Cache read", usage.cache_read, theme::ACCENT),
            ("Cache write", usage.cache_write, theme::YELLOW),
        ];
        let cost =
            if session.cost_reported || session.model.as_deref().and_then(pricing_for).is_some() {
                session.cost_label()
            } else {
                "—".to_string()
            };
        column()
            .px_4()
            .pb_4()
            .gap_2()
            .text_size(px(12.))
            .when(layout.width < 950., |el| {
                el.child(div().truncate().child(format!(
                    "{} · {}",
                    session.source.label(),
                    session.model.as_deref().unwrap_or("Unknown model")
                )))
            })
            .when_some(session.cwd.as_ref(), |el, cwd| {
                el.child(
                    row()
                        .gap_2()
                        .child(Icon::Folder.draw(15., theme::MUTED))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_ellipsis_start()
                                .child(cwd.display().to_string()),
                        ),
                )
            })
            .when_some(session.started_at_ms, |el, ts| {
                el.child(
                    row()
                        .gap_2()
                        .text_color(rgb(theme::MUTED))
                        .child(Icon::Clock.draw(15., theme::MUTED))
                        .child(format_timestamp_utc(ts)),
                )
            })
            .child(
                row().mt_3().justify_between().child("Tokens").child(
                    div()
                        .text_size(px(19.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_BRIGHT))
                        .child(usage.compact()),
                ),
            )
            .when(total > 0, |el| {
                el.child(
                    row()
                        .w_full()
                        .h(px(7.))
                        .mb_1()
                        .rounded_full()
                        .overflow_hidden()
                        .children(parts.into_iter().filter(|(_, n, _)| *n > 0).map(
                            |(_, n, color)| {
                                div()
                                    .h_full()
                                    .w(relative(n as f32 / total as f32))
                                    .bg(rgb(color))
                            },
                        )),
                )
                .children(parts.into_iter().map(|(label, n, color)| {
                    row()
                        .gap_2()
                        .child(dot(color))
                        .child(div().flex_1().text_color(rgb(theme::MUTED)).child(label))
                        .child(div().font_family(theme::MONO).child(compact_count(n)))
                }))
            })
            .child(
                row()
                    .mt_2()
                    .gap_3()
                    .child(metric(
                        "Cache hit",
                        if usage.prompt_tokens() > 0 {
                            format!("{:.1}%", session.cache_hit_rate() * 100.)
                        } else {
                            "—".into()
                        },
                    ))
                    .child(div().w(px(1.)).h(px(30.)).bg(rgb(theme::BORDER)))
                    .child(metric(
                        if session.cost_reported {
                            "Cost"
                        } else {
                            "Est. cost"
                        },
                        cost,
                    )),
            )
    }

    fn section(
        &self,
        label: &'static str,
        n: usize,
        cx: &Context<Self>,
        body: impl FnOnce() -> Div,
    ) -> Div {
        let open = !self.collapsed.contains(label);
        column()
            .border_t_1()
            .border_color(rgb(theme::BORDER))
            .px_2()
            .py_2()
            .child(
                button(label, label)
                    .aria_expanded(open)
                    .h(px(30.))
                    .gap_2()
                    .justify_start()
                    .child(Icon::from_open(open).draw(13., theme::MUTED))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .text_color(rgb(theme::TEXT_BRIGHT))
                            .child(label),
                    )
                    .child(count(
                        n,
                        if label == "Errors" {
                            theme::RED
                        } else {
                            theme::MUTED
                        },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed.remove(label) {
                            this.collapsed.insert(label);
                        }
                        cx.notify();
                    })),
            )
            .when(open, |el| el.child(body()))
    }

    fn subagent(&self, session: &Session, ix: usize, cx: &Context<Self>) -> Div {
        let event = &session.events[ix];
        let title = timeline::event_summary(event);
        let children = self
            .index
            .children
            .get(&ix)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let tokens: u64 = children
            .iter()
            .map(|&i| session.events[i].usage.total())
            .sum();
        let (status, color) = match self.index.results.get(&ix) {
            Some(&i) if session.events[i].is_error() => ("Failed", theme::RED),
            Some(_) => ("Done", theme::GREEN),
            None => ("Pending", theme::YELLOW),
        };
        column()
            .child(
                nav_row(
                    ("agent", ix),
                    &title,
                    self.selected_event_index() == Some(ix),
                )
                .child(Icon::Branch.draw(15., theme::PURPLE))
                .child(div().min_w_0().flex_1().truncate().child(title))
                .child(
                    div()
                        .flex_none()
                        .text_color(rgb(color))
                        .text_size(px(11.))
                        .child(status),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reveal_event(ix);
                    cx.notify();
                })),
            )
            .when(tokens > 0 || event.duration_ms.is_some(), |el| {
                el.child(
                    row()
                        .pl(px(31.))
                        .gap_2()
                        .text_size(px(11.))
                        .text_color(rgb(theme::MUTED))
                        .when_some(event.duration_ms, |el, ms| el.child(format_duration(ms)))
                        .when(tokens > 0, |el| {
                            el.child(format!("{} tokens", compact_count(tokens)))
                        }),
                )
            })
            .children(children.iter().take(8).map(|&child| {
                let title = timeline::event_summary(&session.events[child]);
                nav_row(
                    ("child", child),
                    &title,
                    self.selected_event_index() == Some(child),
                )
                .pl(px(30.))
                .text_color(rgb(theme::MUTED))
                .child(Icon::Result.draw(13., theme::MUTED))
                .child(div().min_w_0().truncate().child(title))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reveal_event(child);
                    cx.notify();
                }))
            }))
    }
}

fn metric(label: &'static str, value: String) -> Div {
    column()
        .flex_1()
        .gap_1()
        .child(div().text_color(rgb(theme::MUTED)).child(label))
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_BRIGHT))
                .child(value),
        )
}

fn nav_row(id: (&'static str, usize), label: &str, selected: bool) -> Stateful<Div> {
    button(id, label.to_string())
        .h(px(32.))
        .justify_start()
        .gap_2()
        .aria_selected(selected)
        .when(selected, |el| {
            el.bg(rgb(theme::SELECTION)).text_color(rgb(theme::ACCENT))
        })
}
