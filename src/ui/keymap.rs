//! Actions and key bindings for the keyboard-first UI.

use gpui::{KeyBinding, actions};

actions!(
    throughline,
    [
        MoveDown,
        MoveUp,
        ToggleExpand,
        FirstEvent,
        LastEvent,
        FocusSearch,
        CommitSearch,
        ResetFilter,
        ToggleLiveFollow,
        ToggleSidebar,
        ToggleInspector,
        FocusInspector,
        NextInspectorTab,
        ToggleDiffMode,
        ToggleErrors,
        ToggleToolMenu,
        Quit,
    ]
);

pub fn bindings() -> Vec<KeyBinding> {
    vec![
        // Navigation works only while the timeline context owns the keyboard.
        KeyBinding::new("j", MoveDown, Some("Timeline")),
        KeyBinding::new("down", MoveDown, Some("Timeline")),
        KeyBinding::new("k", MoveUp, Some("Timeline")),
        KeyBinding::new("up", MoveUp, Some("Timeline")),
        KeyBinding::new("enter", ToggleExpand, Some("Timeline")),
        KeyBinding::new("g", FirstEvent, Some("Timeline")),
        KeyBinding::new("shift-g", LastEvent, Some("Timeline")),
        KeyBinding::new("/", FocusSearch, Some("Timeline")),
        KeyBinding::new("ctrl-f", FocusSearch, Some("Timeline")),
        KeyBinding::new("cmd-f", FocusSearch, Some("Timeline")),
        KeyBinding::new("b", ToggleSidebar, Some("Timeline")),
        KeyBinding::new("i", ToggleInspector, Some("Timeline")),
        KeyBinding::new("z", FocusInspector, Some("Timeline")),
        KeyBinding::new("e", ToggleErrors, Some("Timeline")),
        KeyBinding::new("t", ToggleToolMenu, Some("Timeline")),
        KeyBinding::new("l", ToggleLiveFollow, Some("Timeline")),
        KeyBinding::new("tab", NextInspectorTab, Some("Timeline")),
        KeyBinding::new("f", ToggleDiffMode, Some("Timeline")),
        KeyBinding::new("escape", ResetFilter, Some("Timeline")),
        KeyBinding::new("q", Quit, Some("Timeline")),
        // Search mode: text goes to the query, only these two are actions.
        KeyBinding::new("escape", ResetFilter, Some("Search")),
        KeyBinding::new("enter", CommitSearch, Some("Search")),
        // Always available.
        KeyBinding::new("ctrl-q", Quit, None),
    ]
}
