//! Shared colors and dimensions for the trace workspace.

pub const BG: u32 = 0x101317;
pub const PANEL: u32 = 0x161a20;
pub const PANEL_ALT: u32 = 0x1e242c;
pub const PANEL_DEEP: u32 = 0x0e1115;
pub const BORDER: u32 = 0x303740;
pub const BORDER_SUBTLE: u32 = 0x242a32;
pub const HOVER: u32 = 0x212831;
pub const SELECTION: u32 = 0x183332;
pub const TEXT: u32 = 0xcbd2dc;
pub const TEXT_BRIGHT: u32 = 0xf4f6fa;
pub const MUTED: u32 = 0x94a0b0;

pub const ACCENT: u32 = 0x66e2c5;
pub const GREEN: u32 = 0x84d99e;
pub const RED: u32 = 0xff8890;
pub const YELLOW: u32 = 0xeec280;
pub const PURPLE: u32 = 0xc5a8ff;
pub const BLUE: u32 = 0x8db8ff;
pub const ORANGE: u32 = 0xf4a681;

pub const DIFF_ADD_BG: u32 = 0x193329;
pub const DIFF_DEL_BG: u32 = 0x39242c;
pub const DIFF_HUNK: u32 = 0x1b2b3f;
pub const ROW_HEIGHT: f32 = 44.;
pub const PANE_HEADER: f32 = 52.;

#[cfg(target_os = "macos")]
pub const MONO: &str = "Menlo";
#[cfg(target_os = "windows")]
pub const MONO: &str = "Consolas";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const MONO: &str = "monospace";
