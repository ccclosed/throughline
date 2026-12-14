//! Shared controls. Inline, monochrome paths keep icons independent of installed fonts.

use gpui::{
    Context, CursorStyle, Div, ElementId, FontWeight, Role, SharedString, Stateful, Svg, Window,
    div, prelude::*, px, rgb, svg,
};

use super::theme;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Trace,
    PanelLeft,
    PanelRight,
    Expand,
    Restore,
    Follow,
    Find,
    Filter,
    Close,
    Down,
    Right,
    Copy,
    Check,
    Alert,
    Clock,
    Folder,
    File,
    Branch,
    Diff,
    Split,
    Prompt,
    Message,
    Thought,
    Terminal,
    Read,
    Write,
    Web,
    Plan,
    Result,
    Tool,
}

impl Icon {
    pub(super) fn from_open(open: bool) -> Self {
        if open { Self::Down } else { Self::Right }
    }

    pub(super) fn draw(self, size: f32, color: u32) -> Svg {
        let path = match self {
            Self::Trace => "M2 8h5l4-5h5M2 16h5L17 8h5M8 21h5l4-5h5",
            Self::PanelLeft => "M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM9 4v16",
            Self::PanelRight => "M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2Zm10 0v16",
            Self::Expand => "M9 4H4v5m11-5h5v5M4 15v5h5m6 0h5v-5",
            Self::Restore => "M4 9h5V4m6 0v5h5M4 15h5v5m6 0v-5h5",
            Self::Follow => "M2 12h4l4-8 4 16 4-8h4",
            Self::Find => "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0Zm-2 5 6 6",
            Self::Filter => "M3 6h18M6 12h12m-9 6h6",
            Self::Close => "m6 6 12 12M18 6 6 18",
            Self::Down => "m6 9 6 6 6-6",
            Self::Right => "m9 6 6 6-6 6",
            Self::Copy => {
                "M11 9h8q2 0 2 2v8q0 2-2 2h-8q-2 0-2-2v-8q0-2 2-2ZM5 15q-2 0-2-2V5q0-2 2-2h8q2 0 2 2"
            }
            Self::Check => "m4 12 5 5L20 6",
            Self::Alert => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 7.5v5m0 4v.1",
            Self::Clock => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 7v5l3 2",
            Self::Folder => "M2 7q0-2 2-2h5l2 2h9q2 0 2 2v9q0 2-2 2H4q-2 0-2-2ZM2 10h20",
            Self::File => "M5 3h9l5 5v13H5ZM14 3v6h5M9 13h6m-6 4h4",
            Self::Branch => {
                "M6 7v10m2-3c7 0 10-1 10-7M8 5a2 2 0 1 1-4 0 2 2 0 0 1 4 0Zm12 0a2 2 0 1 1-4 0 2 2 0 0 1 4 0ZM8 19a2 2 0 1 1-4 0 2 2 0 0 1 4 0Z"
            }
            Self::Diff => "M5 8h14m-7-5v10M5 19h14",
            Self::Split => "M3 5h7v14H3Zm11 0h7v14h-7Z",
            Self::Prompt => "M16 8a4 4 0 1 1-8 0 4 4 0 0 1 8 0ZM5 20q0-5 7-5t7 5",
            Self::Message => "M5 4h14q2 0 2 2v10q0 2-2 2H9l-6 3V6q0-2 2-2Zm3 6h8m-8 4h5",
            Self::Thought => "M10 3q0 8 8 9-8 1-8 9-1-8-8-9 7-1 8-9Zm9 0v5m-2.5-2.5h5",
            Self::Terminal => "m4 6 6 6-6 6m9 0h7",
            Self::Read => "M12 6Q7 3 2 5v14q5-2 10 1 5-3 10-1V5q-5-2-10 1Zm0 0v14",
            Self::Write => "m4 16 12-12q1-1 2 0l2 2q1 1 0 2L8 20l-5 1Zm10-10 4 4",
            Self::Web => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM3 12h18M12 3q-8 9 0 18 8-9 0-18Z",
            Self::Plan => "m3 7 2 2 4-4m-6 11 2 2 4-4m4-7h8m-8 9h8",
            Self::Result => "M5 5v6q0 4 4 4h11m-5-5 5 5-5 5",
            Self::Tool => "m9 7-6 5 6 5m6-10 6 5-6 5",
        };
        let data = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><path d="{path}" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none"/></svg>"#
        );
        svg()
            .data(data.as_bytes())
            .size(px(size))
            .flex_none()
            .text_color(rgb(color))
    }
}

pub(super) fn row() -> Div {
    div().flex().items_center()
}

pub(super) fn column() -> Div {
    div().flex().flex_col()
}

pub(super) fn pane_header(label: &'static str) -> Div {
    row()
        .h(px(theme::PANE_HEADER))
        .flex_none()
        .px_4()
        .gap_2()
        .child(
            div()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_BRIGHT))
                .child(label),
        )
}

pub(super) fn button(
    id: impl Into<ElementId>,
    label: impl Into<gpui::SharedString>,
) -> Stateful<Div> {
    row()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex_none()
        .justify_center()
        .gap(px(6.))
        .rounded_md()
        .h(px(28.))
        .px_2()
        .text_size(px(12.))
        .whitespace_nowrap()
        .cursor(CursorStyle::PointingHand)
        .hover(|s| s.bg(rgb(theme::HOVER)).text_color(rgb(theme::TEXT_BRIGHT)))
}

pub(super) fn icon_button(
    id: &'static str,
    label: &'static str,
    icon: Icon,
    active: bool,
) -> Stateful<Div> {
    button(id, label)
        .w(px(30.))
        .px_0()
        .tooltip(move |_, cx| cx.new(|_| Hint(label.into())).into())
        .when(active, |el| el.bg(rgb(theme::PANEL_ALT)))
        .child(icon.draw(
            17.,
            if active {
                theme::TEXT_BRIGHT
            } else {
                theme::MUTED
            },
        ))
}

pub(super) struct Hint(pub SharedString);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .rounded_md()
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::PANEL_ALT))
            .text_color(rgb(theme::TEXT_BRIGHT))
            .text_size(px(12.))
            .px_2()
            .py_1()
            .max_w(px(420.))
            .shadow_md()
            .child(self.0.clone())
    }
}

pub(super) fn count(text: impl ToString, color: u32) -> Div {
    div()
        .flex_none()
        .rounded_md()
        .px(px(6.))
        .text_size(px(11.))
        .line_height(px(18.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(color))
        .bg(rgb(color).alpha(0.11))
        .child(text.to_string())
}

pub(super) fn line_stats(additions: usize, deletions: usize) -> Div {
    row()
        .gap(px(6.))
        .flex_none()
        .font_family(theme::MONO)
        .text_size(px(11.))
        .child(
            div()
                .text_color(rgb(theme::GREEN))
                .child(format!("+{additions}")),
        )
        .child(
            div()
                .text_color(rgb(theme::RED))
                .child(format!("−{deletions}")),
        )
}

pub(super) fn dot(color: u32) -> Div {
    div().size(px(7.)).flex_none().rounded_full().bg(rgb(color))
}
