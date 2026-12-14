//! The GPUI desktop UI: a three-pane trace inspector.
//!
//! Layout:
//! * header - session identity and workspace controls
//! * left   - session / subagent tree and changed files
//! * center - virtualized event timeline
//! * right  - inspector with diffs, tool output and raw JSON

mod components;
mod filters;
mod header;
mod highlight;
mod index;
mod inspector;
mod keymap;
mod layout;
mod sidebar;
mod theme;
mod timeline;

use std::time::Duration;

use gpui::{
    App, Bounds, Context, FocusHandle, KeyDownEvent, ListAlignment, ListState, Render,
    ScrollHandle, Task, TitlebarOptions, Window, WindowBounds, WindowOptions, div, point,
    prelude::*, px, rgb, size,
};
use gpui_platform::application;

use crate::model::{EventKind, FileChange, Session, ToolKind, TraceEvent, compact_count};
use crate::parsers::TraceSource;
use crate::watcher::{LoadUpdate, SessionStream};

use highlight::Highlighter;
use index::TraceIndex;
use keymap::*;
use layout::{Layout, Pane, Panels};

pub fn run(source: TraceSource) -> anyhow::Result<()> {
    application().run(move |cx: &mut App| {
        cx.bind_keys(bindings());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(480.), px(380.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("throughline".into()),
                    ..Default::default()
                }),
                focus: true,
                show: true,
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| TraceViewer::new(source.clone(), window, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
enum Status {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    Diff,
    Output,
    Raw,
}

impl InspectorTab {
    fn next(self, has_diff: bool) -> Self {
        match self {
            Self::Output if has_diff => Self::Diff,
            Self::Output | Self::Diff => Self::Raw,
            Self::Raw => Self::Output,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Diff => "Diff",
            Self::Output => "Output",
            Self::Raw => "Raw JSON",
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Filter {
    query: String,
    tool: Option<ToolKind>,
    errors_only: bool,
}

impl Filter {
    fn is_active(&self) -> bool {
        !self.query.is_empty() || self.tool.is_some() || self.errors_only
    }
}

pub struct TraceViewer {
    source: TraceSource,
    session: Option<Session>,
    stream: Option<SessionStream>,
    _poll_task: Option<Task<()>>,
    status: Status,

    /// Indices into `session.events` that pass the current filter.
    visible: Vec<usize>,
    index: TraceIndex,
    selected: usize,
    expanded: std::collections::HashSet<String>,
    collapsed: std::collections::HashSet<&'static str>,
    panels: Panels,
    /// Highlighted menu item (zero is All tools), or None when closed.
    tool_menu: Option<usize>,
    tool_scroll: ScrollHandle,

    filter: Filter,
    search_active: bool,
    search_cursor: usize,
    inspector_tab: InspectorTab,
    change_ix: usize,
    copy_feedback: Option<Task<()>>,
    diff_split: bool,
    live_follow: bool,

    list_state: ListState,
    focus_handle: FocusHandle,
    inspector_scroll: ScrollHandle,
    highlighter: Highlighter,
}

impl TraceViewer {
    fn new(source: TraceSource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let stream = SessionStream::spawn(source.clone());
        let mut viewer = Self {
            source,
            session: None,
            stream: Some(stream),
            _poll_task: None,
            status: Status::Loading,
            visible: Vec::new(),
            index: TraceIndex::default(),
            selected: 0,
            expanded: Default::default(),
            collapsed: Default::default(),
            panels: Panels::default(),
            tool_menu: None,
            tool_scroll: ScrollHandle::new(),
            filter: Filter::default(),
            search_active: false,
            search_cursor: 0,
            inspector_tab: InspectorTab::Output,
            change_ix: 0,
            copy_feedback: None,
            diff_split: false,
            live_follow: false,
            list_state: ListState::new(0, ListAlignment::Top, px(600.)),
            focus_handle,
            inspector_scroll: ScrollHandle::new(),
            highlighter: Highlighter::new(),
        };
        viewer._poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let outcome = this.update(cx, |this, cx| {
                    let updates = this
                        .stream
                        .as_ref()
                        .map(SessionStream::drain)
                        .unwrap_or_default();
                    if updates.is_empty() {
                        return;
                    }
                    this.apply_updates(updates);
                    cx.notify();
                });
                if outcome.is_err() {
                    break;
                }
            }
        }));
        viewer
    }

    fn apply_updates(&mut self, updates: Vec<LoadUpdate>) {
        for update in updates {
            match update {
                LoadUpdate::Loading => {
                    if self.session.is_none() {
                        self.status = Status::Loading;
                    }
                }
                LoadUpdate::Failed(err) => self.status = Status::Failed(err),
                LoadUpdate::Loaded(session) => {
                    let previous_event_id = self.selected_event().map(|event| event.id.clone());
                    let anchor = self.list_state.logical_scroll_top();
                    self.index = TraceIndex::new(&session);
                    self.session = Some(*session);
                    self.status = Status::Ready;
                    self.rebuild_rows();
                    let previous = previous_event_id
                        .as_deref()
                        .and_then(|id| self.row_of_event_id(id));
                    if self.live_follow {
                        self.selected = self.visible.len().saturating_sub(1);
                        self.list_state.scroll_to_end();
                    } else if let Some(row) = previous {
                        self.selected = row;
                        self.list_state.scroll_to(anchor);
                    }
                    if previous != Some(self.selected) {
                        self.event_changed();
                    } else {
                        self.change_ix = self.change_ix.min(self.change_count().saturating_sub(1));
                        self.ensure_inspector_tab();
                    }
                }
            }
        }
    }

    fn row_of_event_id(&self, id: &str) -> Option<usize> {
        let session = self.session.as_ref()?;
        self.visible
            .iter()
            .position(|&event_ix| session.events.get(event_ix).map(|e| e.id.as_str()) == Some(id))
    }

    fn rebuild_rows(&mut self) {
        let query_lower = self.filter.query.to_lowercase();
        self.visible.clear();
        if let Some(session) = &self.session {
            self.visible
                .extend(session.events.iter().enumerate().filter_map(|(ix, event)| {
                    let matches = (!self.filter.errors_only || event.is_error())
                        && (self.filter.tool.is_none() || self.index.tools[ix] == self.filter.tool)
                        && event.matches_query(&query_lower);
                    matches.then_some(ix)
                }));
        }
        self.selected = 0;
        self.list_state
            .reset_with_uniform_height(self.visible.len(), px(theme::ROW_HEIGHT));
    }

    fn refresh_visible(&mut self) {
        let previous = self.selected_event_index();
        self.rebuild_rows();
        if self.live_follow {
            self.selected = self.visible.len().saturating_sub(1);
            self.list_state.scroll_to_end();
        } else if let Some(ix) = previous
            && let Ok(row) = self.visible.binary_search(&ix)
        {
            self.selected = row;
            self.list_state.scroll_to_reveal_item(row);
        }
        if previous != self.selected_event_index() {
            self.event_changed();
        }
    }

    fn clear_filters(&mut self) {
        self.search_active = false;
        self.search_cursor = 0;
        self.tool_menu = None;
        self.filter = Filter::default();
        self.refresh_visible();
    }

    fn selected_event_index(&self) -> Option<usize> {
        self.visible.get(self.selected).copied()
    }

    fn selected_event(&self) -> Option<&TraceEvent> {
        self.session
            .as_ref()?
            .events
            .get(self.selected_event_index()?)
    }

    fn move_selection(&mut self, delta: isize) {
        if self.visible.is_empty() {
            return;
        }
        let last = self.visible.len() as isize - 1;
        let next = (self.selected as isize + delta).clamp(0, last) as usize;
        self.go_to_row(next);
    }

    fn go_to_row(&mut self, row: usize) {
        if row >= self.visible.len() {
            return;
        }
        if row != self.selected {
            self.selected = row;
            self.event_changed();
        }
        self.list_state.scroll_to_reveal_item(row);
    }

    fn reset_inspector(&mut self) {
        self.copy_feedback = None;
        self.inspector_scroll.set_offset(point(px(0.), px(0.)));
    }

    fn event_changed(&mut self) {
        self.change_ix = 0;
        self.ensure_inspector_tab();
        self.reset_inspector();
    }

    fn toggle_selected(&mut self) {
        let Some(event_id) = self.selected_event().map(|event| event.id.clone()) else {
            return;
        };
        if !self.expanded.remove(&event_id) {
            self.expanded.insert(event_id);
        }
        self.list_state
            .remeasure_items(self.selected..self.selected + 1);
    }

    fn ensure_inspector_tab(&mut self) {
        if self.inspector_tab == InspectorTab::Diff && self.change_count() == 0 {
            self.inspector_tab = InspectorTab::Output;
        }
    }

    fn change_count(&self) -> usize {
        self.selected_event_index()
            .and_then(|ix| self.index.changes.get(&ix))
            .map_or(0, Vec::len)
    }

    fn selected_change(&self) -> Option<&FileChange> {
        let changes = self.index.changes.get(&self.selected_event_index()?)?;
        self.session
            .as_ref()?
            .file_changes
            .get(*changes.get(self.change_ix)?)
    }

    fn reveal_event(&mut self, event_ix: usize) {
        self.panels.show_timeline();
        if self.visible.binary_search(&event_ix).is_err() {
            self.clear_filters();
        }
        if let Ok(row) = self.visible.binary_search(&event_ix) {
            self.go_to_row(row);
        }
    }

    fn select_row(&mut self, row: usize) {
        if row >= self.visible.len() {
            return;
        }
        if self.selected == row {
            self.toggle_selected();
        } else {
            self.go_to_row(row);
        }
    }

    fn insert_search_text(&mut self, text: &str) {
        let at = self
            .filter
            .query
            .char_indices()
            .nth(self.search_cursor)
            .map_or(self.filter.query.len(), |(ix, _)| ix);
        self.filter.query.insert_str(at, text);
        self.search_cursor += text.chars().count();
    }

    fn delete_search_char(&mut self, forward: bool) {
        let mut chars: Vec<char> = self.filter.query.chars().collect();
        if forward {
            if self.search_cursor < chars.len() {
                chars.remove(self.search_cursor);
            }
        } else if self.search_cursor > 0 {
            self.search_cursor -= 1;
            chars.remove(self.search_cursor);
        }
        self.filter.query = chars.into_iter().collect();
    }

    // ---- actions ---------------------------------------------------------

    fn move_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(1);
        cx.notify();
    }

    fn move_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(-1);
        cx.notify();
    }

    fn toggle_expand(&mut self, _: &ToggleExpand, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_selected();
        cx.notify();
    }

    fn first_event(&mut self, _: &FirstEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to_row(0);
        cx.notify();
    }

    fn last_event(&mut self, _: &LastEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.go_to_row(self.visible.len().saturating_sub(1));
        self.list_state.scroll_to_end();
        cx.notify();
    }

    fn focus_search(&mut self, _: &FocusSearch, _: &mut Window, cx: &mut Context<Self>) {
        self.panels.show_timeline();
        self.tool_menu = None;
        self.search_active = true;
        self.search_cursor = self.filter.query.chars().count();
        cx.notify();
    }

    fn commit_search(&mut self, _: &CommitSearch, _: &mut Window, cx: &mut Context<Self>) {
        self.search_active = false;
        cx.notify();
    }

    fn reset_filter(&mut self, _: &ResetFilter, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .panels
            .layout(window.viewport_size().width.as_f32())
            .timeline
            == 0.
        {
            self.panels.show_timeline();
        } else {
            self.clear_filters();
        }
        cx.notify();
    }

    fn toggle_errors(&mut self, _: &ToggleErrors, _: &mut Window, cx: &mut Context<Self>) {
        self.filter.errors_only = !self.filter.errors_only;
        self.refresh_visible();
        cx.notify();
    }

    fn toggle_live_follow(&mut self, _: &ToggleLiveFollow, _: &mut Window, cx: &mut Context<Self>) {
        self.live_follow = !self.live_follow;
        if self.live_follow {
            self.go_to_row(self.visible.len().saturating_sub(1));
            self.list_state.scroll_to_end();
        }
        cx.notify();
    }

    fn next_inspector_tab(
        &mut self,
        _: &NextInspectorTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = window.viewport_size().width.as_f32();
        if self.panels.layout(width).inspector == 0. {
            self.panels.show_inspector(width);
        } else {
            self.inspector_tab = self.inspector_tab.next(self.change_count() > 0);
            self.reset_inspector();
        }
        cx.notify();
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, window: &mut Window, cx: &mut Context<Self>) {
        self.panels
            .toggle(Pane::Sidebar, window.viewport_size().width.as_f32());
        cx.notify();
    }

    fn toggle_inspector(
        &mut self,
        _: &ToggleInspector,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panels
            .toggle(Pane::Inspector, window.viewport_size().width.as_f32());
        cx.notify();
    }

    fn focus_inspector(&mut self, _: &FocusInspector, _: &mut Window, cx: &mut Context<Self>) {
        self.panels.focused = !self.panels.focused;
        self.tool_menu = None;
        cx.notify();
    }

    fn toggle_diff_mode(&mut self, _: &ToggleDiffMode, _: &mut Window, cx: &mut Context<Self>) {
        self.diff_split = !self.diff_split;
        self.reset_inspector();
        cx.notify();
    }

    fn quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tool_menu {
            self.tool_menu_key(ix, &event.keystroke.key, cx);
            return;
        }
        if !self.search_active {
            return;
        }
        let keystroke = &event.keystroke;
        if keystroke.key == "v" && (keystroke.modifiers.control || keystroke.modifiers.platform) {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.insert_search_text(&text.lines().next().unwrap_or("").replace('\t', " "));
                self.refresh_visible();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if keystroke.modifiers.control || keystroke.modifiers.alt || keystroke.modifiers.platform {
            return;
        }
        let old_query = self.filter.query.clone();
        match keystroke.key.as_str() {
            "backspace" => self.delete_search_char(false),
            "delete" => self.delete_search_char(true),
            "left" => self.search_cursor = self.search_cursor.saturating_sub(1),
            "right" => {
                self.search_cursor =
                    (self.search_cursor + 1).min(self.filter.query.chars().count());
            }
            "home" => self.search_cursor = 0,
            "end" => self.search_cursor = self.filter.query.chars().count(),
            _ => {
                if let Some(text) = &keystroke.key_char
                    && !text.is_empty()
                    && text.chars().all(|ch| !ch.is_control())
                {
                    self.insert_search_text(text);
                }
            }
        }
        if old_query != self.filter.query {
            self.refresh_visible();
        }
        cx.notify();
        cx.stop_propagation();
    }
}

impl Render for TraceViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = self.panels.layout(window.viewport_size().width.as_f32());
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .text_size(px(13.))
            .text_color(rgb(theme::TEXT))
            .key_context(if self.search_active {
                "Search"
            } else if self.tool_menu.is_some() {
                "ToolMenu"
            } else {
                "Timeline"
            })
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::toggle_expand))
            .on_action(cx.listener(Self::first_event))
            .on_action(cx.listener(Self::last_event))
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(Self::commit_search))
            .on_action(cx.listener(Self::reset_filter))
            .on_action(cx.listener(Self::toggle_errors))
            .on_action(cx.listener(Self::toggle_tool_menu))
            .on_action(cx.listener(Self::toggle_live_follow))
            .on_action(cx.listener(Self::next_inspector_tab))
            .on_action(cx.listener(Self::toggle_diff_mode))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_inspector))
            .on_action(cx.listener(Self::focus_inspector))
            .on_action(cx.listener(Self::quit))
            .child(self.render_header(layout, cx))
            .when(self.session.is_some(), |el| {
                el.when(matches!(self.status, Status::Failed(_)), |el| {
                    el.child(self.render_warning(cx))
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .when(layout.sidebar > 0., |el| {
                            el.child(self.render_sidebar(layout, cx))
                        })
                        .when(layout.timeline > 0., |el| {
                            el.child(self.render_timeline(layout, cx))
                        })
                        .when(layout.inspector > 0., |el| {
                            el.child(self.render_inspector(layout, cx))
                        }),
                )
            })
            .when(self.session.is_none(), |el| {
                el.child(self.render_load_state(cx))
            })
            .child(self.render_status_bar(layout))
    }
}
