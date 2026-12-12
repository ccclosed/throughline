//! The GPUI desktop UI: a three-pane trace inspector.
//!
//! Layout:
//! * header - session stats, search and filters
//! * left   - session / subagent tree and changed files
//! * center - virtualized event timeline
//! * right  - inspector with diffs, tool output and raw JSON

mod header;
mod highlight;
mod inspector;
mod keymap;
mod sidebar;
mod theme;
mod timeline;

use std::time::Duration;

use gpui::{
    App, Bounds, Context, FocusHandle, KeyDownEvent, ListAlignment, ListState, Render, ScrollHandle,
    Task, TitlebarOptions, Window, WindowBounds, WindowOptions, div, point, prelude::*, px, rgb,
    size,
};
use gpui_platform::application;

use crate::model::{EventKind, FileChange, Session, ToolKind, TraceEvent, compact_count};
use crate::parsers::TraceSource;
use crate::watcher::{LoadUpdate, SessionStream};

use highlight::Highlighter;
use keymap::*;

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
    fn next(self) -> Self {
        match self {
            Self::Diff => Self::Output,
            Self::Output => Self::Raw,
            Self::Raw => Self::Diff,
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

    fn matches(&self, session: &Session, event: &TraceEvent, query_lower: &str) -> bool {
        if self.errors_only && !event.is_error() {
            return false;
        }
        if let Some(tool) = self.tool {
            // Tool results inherit the kind of the call they answer.
            let kind = event.tool_kind().or_else(|| {
                event
                    .parent_id
                    .as_ref()
                    .and_then(|parent| session.event_by_id(parent))
                    .and_then(TraceEvent::tool_kind)
            });
            if kind != Some(tool) {
                return false;
            }
        }
        event.matches_query(query_lower)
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
    /// Cached nesting depths, parallel to `session.events`.
    depths: Vec<usize>,
    /// Largest per-event token count, used to scale the waterfall bars.
    max_event_tokens: u64,
    /// Largest per-event duration, used to scale the latency bars.
    max_event_duration: u64,
    selected: usize,
    expanded: std::collections::HashSet<String>,
    collapsed: std::collections::HashSet<String>,

    filter: Filter,
    search_active: bool,
    search_cursor: usize,
    inspector_tab: InspectorTab,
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
            depths: Vec::new(),
            max_event_tokens: 1,
            max_event_duration: 1,
            selected: 0,
            expanded: Default::default(),
            collapsed: Default::default(),
            filter: Filter::default(),
            search_active: false,
            search_cursor: 0,
            inspector_tab: InspectorTab::Output,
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
                    let first_load = self.session.is_none();
                    self.session = Some(*session);
                    self.status = Status::Ready;
                    self.depths = self
                        .session
                        .as_ref()
                        .map(Session::depths)
                        .unwrap_or_default();
                    self.refresh_visible();
                    if self.live_follow {
                        self.selected = self.visible.len().saturating_sub(1);
                        self.list_state.scroll_to_end();
                    } else if let Some(id) = previous_event_id {
                        if let Some(row) = self.row_of_event_id(&id) {
                            self.selected = row;
                        }
                    } else if first_load {
                        self.selected = 0;
                    }
                    self.ensure_inspector_tab();
                    self.inspector_scroll
                        .set_offset(point(px(0.), px(0.)));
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

    fn refresh_visible(&mut self) {
        let query_lower = self.filter.query.to_lowercase();
        let visible: Vec<usize> = match &self.session {
            Some(session) => session
                .events
                .iter()
                .enumerate()
                .filter(|(_, event)| self.filter.matches(session, event, &query_lower))
                .map(|(ix, _)| ix)
                .collect(),
            None => Vec::new(),
        };
        self.visible = visible;
        self.max_event_tokens = self
            .session
            .as_ref()
            .map(|session| {
                session
                    .events
                    .iter()
                    .map(|event| event.usage.total())
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0)
            .max(1);
        self.max_event_duration = self
            .session
            .as_ref()
            .map(|session| {
                session
                    .events
                    .iter()
                    .filter_map(|event| event.duration_ms)
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0)
            .max(1);
        if self.selected >= self.visible.len() {
            self.selected = self.visible.len().saturating_sub(1);
        }
        self.list_state.reset(self.visible.len());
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
        self.selected = next;
        self.list_state.scroll_to_reveal_item(next);
        self.ensure_inspector_tab();
    }

    fn toggle_selected(&mut self) {
        let Some(event_id) = self.selected_event().map(|event| event.id.clone()) else {
            return;
        };
        if !self.expanded.remove(&event_id) {
            self.expanded.insert(event_id);
        }
        if let Some(row) = self.selected_event_index().and_then(|event_ix| {
            self.visible.iter().position(|&ix| ix == event_ix)
        }) {
            self.list_state.remeasure_items(row..row + 1);
        }
    }

    fn ensure_inspector_tab(&mut self) {
        let switch = match self.selected_event() {
            Some(event) => {
                self.inspector_tab == InspectorTab::Diff
                    && self.changes_for_event(event).is_empty()
            }
            None => false,
        };
        if switch {
            self.inspector_tab = InspectorTab::Output;
        }
    }

    fn changes_for_event(&self, event: &TraceEvent) -> Vec<&FileChange> {
        self.session
            .as_ref()
            .map(|session| {
                session
                    .file_changes
                    .iter()
                    .filter(|change| change.event_id == event.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn reveal_event(&mut self, event_ix: usize) {
        if let Some(row) = self.visible.iter().position(|&ix| ix == event_ix) {
            self.selected = row;
        } else {
            self.filter = Filter::default();
            self.search_active = false;
            self.refresh_visible();
            if let Some(row) = self.visible.iter().position(|&ix| ix == event_ix) {
                self.selected = row;
            }
        }
        self.list_state.scroll_to_reveal_item(self.selected);
        self.ensure_inspector_tab();
        self.inspector_scroll
            .set_offset(point(px(0.), px(0.)));
    }

    fn select_row(&mut self, row: usize) {
        if row >= self.visible.len() {
            return;
        }
        if self.selected == row {
            self.toggle_selected();
        } else {
            self.selected = row;
            self.ensure_inspector_tab();
            self.inspector_scroll
                .set_offset(point(px(0.), px(0.)));
        }
    }

    fn insert_search_text(&mut self, text: &str) {
        let mut chars: Vec<char> = self.filter.query.chars().collect();
        let at = self.search_cursor.min(chars.len());
        for (offset, ch) in text.chars().enumerate() {
            chars.insert(at + offset, ch);
        }
        self.search_cursor = at + text.chars().count();
        self.filter.query = chars.into_iter().collect();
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
        self.selected = 0;
        self.list_state.scroll_to_reveal_item(0);
        self.ensure_inspector_tab();
        cx.notify();
    }

    fn last_event(&mut self, _: &LastEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.visible.len().saturating_sub(1);
        self.list_state.scroll_to_end();
        self.ensure_inspector_tab();
        cx.notify();
    }

    fn focus_search(&mut self, _: &FocusSearch, _: &mut Window, cx: &mut Context<Self>) {
        self.search_active = true;
        self.search_cursor = self.filter.query.chars().count();
        cx.notify();
    }

    fn commit_search(&mut self, _: &CommitSearch, _: &mut Window, cx: &mut Context<Self>) {
        self.search_active = false;
        cx.notify();
    }

    fn reset_filter(&mut self, _: &ResetFilter, _: &mut Window, cx: &mut Context<Self>) {
        self.search_active = false;
        self.filter = Filter::default();
        self.refresh_visible();
        cx.notify();
    }

    fn toggle_errors(&mut self, _: &ToggleErrors, _: &mut Window, cx: &mut Context<Self>) {
        self.filter.errors_only = !self.filter.errors_only;
        self.refresh_visible();
        cx.notify();
    }

    fn toggle_live_follow(
        &mut self,
        _: &ToggleLiveFollow,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.live_follow = !self.live_follow;
        if self.live_follow {
            self.selected = self.visible.len().saturating_sub(1);
            self.list_state.scroll_to_end();
        }
        cx.notify();
    }

    fn next_inspector_tab(
        &mut self,
        _: &NextInspectorTab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.inspector_tab = self.inspector_tab.next();
        cx.notify();
    }

    fn toggle_diff_mode(&mut self, _: &ToggleDiffMode, _: &mut Window, cx: &mut Context<Self>) {
        self.diff_split = !self.diff_split;
        cx.notify();
    }

    fn quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.search_active {
            return;
        }
        let keystroke = &event.keystroke;
        if keystroke.modifiers.control
            || keystroke.modifiers.alt
            || keystroke.modifiers.platform
        {
            return;
        }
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
                if let Some(text) = &keystroke.key_char {
                    if !text.is_empty() && text.chars().all(|ch| !ch.is_control()) {
                        self.insert_search_text(text);
                    }
                }
            }
        }
        self.refresh_visible();
        cx.notify();
        cx.stop_propagation();
    }
}

impl Render for TraceViewer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::TEXT))
            .key_context(if self.search_active { "Search" } else { "Timeline" })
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
            .on_action(cx.listener(Self::toggle_live_follow))
            .on_action(cx.listener(Self::next_inspector_tab))
            .on_action(cx.listener(Self::toggle_diff_mode))
            .on_action(cx.listener(Self::quit))
            .child(self.render_header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .child(self.render_sidebar(cx))
                    .child(self.render_timeline(cx))
                    .child(self.render_inspector(cx)),
            )
            .child(self.render_status_bar())
    }
}
