//! Timeline search and tool picker.

use gpui::{CursorStyle, Div, Role, anchored, deferred};

use super::components::*;
use super::*;

impl TraceViewer {
    pub(super) fn toggle_tool_menu(
        &mut self,
        _: &ToggleToolMenu,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.index.counts.is_empty() && self.filter.tool.is_none() {
            return;
        }
        self.panels.show_timeline();
        self.search_active = false;
        let selected = self
            .index
            .counts
            .iter()
            .position(|&(tool, _)| Some(tool) == self.filter.tool)
            .map_or(0, |ix| ix + 1);
        self.tool_menu = Some(selected);
        self.tool_scroll.scroll_to_item(selected);
        cx.notify();
    }

    pub(super) fn tool_menu_key(&mut self, ix: usize, key: &str, cx: &mut Context<Self>) {
        let last = self.index.counts.len();
        self.tool_menu = match key {
            "escape" | "t" => None,
            "down" | "j" => Some((ix + 1).min(last)),
            "up" | "k" => Some(ix.saturating_sub(1).min(last)),
            "enter" => {
                self.filter.tool = ix
                    .checked_sub(1)
                    .and_then(|ix| self.index.counts.get(ix))
                    .map(|&(kind, _)| kind);
                self.refresh_visible();
                None
            }
            _ => return,
        };
        if let Some(cursor) = self.tool_menu {
            self.tool_scroll.scroll_to_item(cursor);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn render_filters(&self, cx: &mut Context<Self>) -> Div {
        let error_color = if self.filter.errors_only || !self.index.errors.is_empty() {
            theme::RED
        } else {
            theme::MUTED
        };
        row()
            .flex_none()
            .gap_2()
            .px_4()
            .pb_3()
            .child(self.search_box(cx))
            .when(
                !self.index.counts.is_empty() || self.filter.tool.is_some(),
                |el| el.child(self.tool_picker(cx)),
            )
            .child(
                button("errors-only", "Show only errors (E)")
                    .h(px(32.))
                    .border_1()
                    .border_color(rgb(if self.filter.errors_only {
                        theme::RED
                    } else {
                        theme::BORDER
                    }))
                    .bg(rgb(if self.filter.errors_only {
                        theme::DIFF_DEL_BG
                    } else {
                        theme::PANEL
                    }))
                    .aria_selected(self.filter.errors_only)
                    .child(Icon::Alert.draw(15., error_color))
                    .child("Errors")
                    .child(
                        div()
                            .text_color(rgb(error_color))
                            .child(self.index.errors.len().to_string()),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_errors(&ToggleErrors, window, cx)
                    })),
            )
    }

    fn search_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.search_active;
        let query = &self.filter.query;
        let at = query
            .char_indices()
            .nth(self.search_cursor)
            .map_or(query.len(), |(ix, _)| ix);
        let (before, after) = query.split_at(at);
        row()
            .id("search")
            .role(Role::SearchInput)
            .aria_label("Search events")
            .aria_value(query.clone())
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .px_2()
            .gap_2()
            .rounded_md()
            .bg(rgb(theme::PANEL_DEEP))
            .border_1()
            .border_color(rgb(if active { theme::ACCENT } else { theme::BORDER }))
            .cursor(CursorStyle::IBeam)
            .on_click(
                cx.listener(|this, _, window, cx| this.focus_search(&FocusSearch, window, cx)),
            )
            .when(active, |el| {
                el.on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.search_active = false;
                    cx.notify();
                }))
            })
            .child(Icon::Find.draw(16., if active { theme::ACCENT } else { theme::MUTED }))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(px(12.))
                    .whitespace_nowrap()
                    .when(!active && query.is_empty(), |el| {
                        el.child(
                            div()
                                .truncate()
                                .text_color(rgb(theme::MUTED))
                                .child("Search events…"),
                        )
                    })
                    .when(!active && !query.is_empty(), |el| {
                        el.child(div().truncate().child(query.clone()))
                    })
                    .when(active, |el| {
                        el.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_ellipsis_start()
                                .child(before.to_string()),
                        )
                        .child(
                            div()
                                .w(px(1.))
                                .h(px(16.))
                                .flex_none()
                                .bg(rgb(theme::ACCENT)),
                        )
                        .child(div().min_w_0().truncate().child(after.to_string()))
                    }),
            )
            .when(!active && query.is_empty(), |el| {
                el.child(header::keycap("/"))
            })
            .when(!query.is_empty(), |el| {
                el.child(
                    icon_button("clear-query", "Clear search", Icon::Close, false)
                        .size(px(22.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.search_cursor = 0;
                            this.filter.query.clear();
                            this.refresh_visible();
                            cx.notify();
                        })),
                )
            })
    }

    fn tool_picker(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.filter.tool;
        let color = if selected.is_some() {
            theme::ACCENT
        } else {
            theme::MUTED
        };
        let open = self.tool_menu.is_some();
        div()
            .relative()
            .flex_none()
            .child(
                button("tool-picker", "Filter by tool")
                    .aria_expanded(open)
                    .h(px(32.))
                    .border_1()
                    .border_color(rgb(if open || selected.is_some() {
                        theme::ACCENT
                    } else {
                        theme::BORDER
                    }))
                    .bg(rgb(if selected.is_some() {
                        theme::SELECTION
                    } else {
                        theme::PANEL
                    }))
                    .child(Icon::Filter.draw(16., color))
                    .child(selected.map(ToolKind::label).unwrap_or("All tools"))
                    .child(Icon::Down.draw(13., color))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if open {
                            this.tool_menu = None;
                            cx.notify();
                        } else {
                            this.toggle_tool_menu(&ToggleToolMenu, window, cx);
                        }
                    })),
            )
            .when(open, |el| {
                let all =
                    std::iter::once((None, self.session.as_ref().map_or(0, Session::step_count)));
                let tools = self.index.counts.iter().map(|&(tool, n)| (Some(tool), n));
                let menu = column()
                    .id("tool-menu")
                    .w(px(202.))
                    .max_h(px(250.))
                    .overflow_y_scroll()
                    .track_scroll(&self.tool_scroll)
                    .occlude()
                    .p_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(theme::BORDER))
                    .bg(rgb(theme::PANEL))
                    .shadow_lg()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.tool_menu = None;
                        cx.notify();
                    }))
                    .children(all.chain(tools).enumerate().map(|(ix, (kind, n))| {
                        let label = kind.map(ToolKind::label).unwrap_or("All tools");
                        button(format!("filter-{label}"), label)
                            .aria_selected(kind == selected)
                            .h(px(30.))
                            .justify_start()
                            .when(Some(ix) == self.tool_menu, |el| {
                                el.bg(rgb(theme::SELECTION))
                            })
                            .when(kind == selected, |el| el.text_color(rgb(theme::ACCENT)))
                            .child(
                                kind.map(timeline::tool_icon)
                                    .unwrap_or(Icon::Filter)
                                    .draw(15., theme::MUTED),
                            )
                            .child(div().flex_1().child(label))
                            .child(count(n, theme::TEXT))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.filter.tool = kind;
                                this.tool_menu = None;
                                this.refresh_visible();
                                cx.notify();
                            }))
                    }));
                el.child(div().absolute().top(px(36.)).left_0().child(
                    deferred(anchored().snap_to_window_with_margin(px(8.)).child(menu)).priority(1),
                ))
            })
    }

    pub(super) fn clear_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        button(id, "Clear filters (Esc)")
            .text_color(rgb(theme::ACCENT))
            .child("Clear filters")
            .on_click(cx.listener(|this, _, _, cx| {
                this.clear_filters();
                cx.notify();
            }))
    }
}
