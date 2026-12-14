//! Keep the timeline usable at laptop and split-window widths.

const THREE_PANES: f32 = 1120.;
const TWO_PANES: f32 = 820.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Pane {
    Sidebar,
    Inspector,
}

#[derive(Default)]
pub(super) struct Panels {
    hide_sidebar: bool,
    hide_inspector: bool,
    compact: Option<Pane>,
    pub focused: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub width: f32,
    pub sidebar: f32,
    pub timeline: f32,
    pub inspector: f32,
}

impl Panels {
    pub fn layout(&self, width: f32) -> Layout {
        let single = width < TWO_PANES;
        let sidebar = if self.focused {
            false
        } else if width >= THREE_PANES {
            !self.hide_sidebar
        } else {
            self.compact == Some(Pane::Sidebar)
        };
        let inspector = self.focused
            || if single {
                self.compact == Some(Pane::Inspector)
            } else {
                !self.hide_inspector && (!sidebar || width >= THREE_PANES)
            };
        let sidebar = if !sidebar {
            0.
        } else if single {
            width
        } else {
            (width * 0.19).clamp(236., 300.)
        };
        let inspector = if !inspector {
            0.
        } else if single || self.focused {
            width
        } else {
            ((width - sidebar) * 0.41).clamp(356., 760.)
        };
        Layout {
            width,
            sidebar,
            timeline: width - sidebar - inspector,
            inspector,
        }
    }

    pub fn toggle(&mut self, pane: Pane, width: f32) {
        if self.focused {
            self.show_timeline();
            if pane == Pane::Inspector {
                return;
            }
            if width >= THREE_PANES {
                self.hide_sidebar = false;
                return;
            }
        }
        match pane {
            Pane::Sidebar if width >= THREE_PANES => self.hide_sidebar = !self.hide_sidebar,
            Pane::Inspector if width >= TWO_PANES => {
                self.hide_inspector = self.layout(width).inspector > 0.;
                self.compact = None;
            }
            _ => self.compact = (self.compact != Some(pane)).then_some(pane),
        }
    }

    pub fn show_timeline(&mut self) {
        self.focused = false;
        self.compact = None;
    }

    pub fn show_inspector(&mut self, width: f32) {
        self.hide_inspector = false;
        self.compact = (width < TWO_PANES).then_some(Pane::Inspector);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panes_leave_room_for_the_trace_and_return_from_focus() {
        let mut panes = Panels::default();
        for width in [480., 819., 820., 1119., 1120., 1440., 2200.] {
            let initial = panes.layout(width);
            assert!(initial.timeline >= 450.);
            panes.toggle(Pane::Sidebar, width);
            panes.show_inspector(width);
            assert!(panes.layout(width).inspector >= 350.);
            panes.focused = true;
            assert_eq!(panes.layout(width).inspector, width);
            panes.show_timeline();
            assert!(panes.layout(width).timeline >= 450.);
            panes = Panels::default();
        }
    }
}
