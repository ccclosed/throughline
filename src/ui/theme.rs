//! One Dark inspired palette (the theme Zed ships with).
//!
//! Colors are plain hex constants so they can be passed to `rgb()`/`rgba()`
//! anywhere, including inside `'static` closures.

pub const BG: u32 = 0x282c34;
pub const PANEL: u32 = 0x21252b;
pub const PANEL_ALT: u32 = 0x2c313a;
pub const PANEL_DEEP: u32 = 0x1b1f24;
pub const BORDER: u32 = 0x3b4048;
pub const BORDER_SUBTLE: u32 = 0x323842;

pub const TEXT: u32 = 0xabb2bf;
pub const TEXT_BRIGHT: u32 = 0xd7dae0;
pub const MUTED: u32 = 0x5c6370;

pub const ACCENT: u32 = 0x61afef;
pub const GREEN: u32 = 0x98c379;
pub const RED: u32 = 0xe06c75;
pub const YELLOW: u32 = 0xe5c07b;
pub const PURPLE: u32 = 0xc678dd;
pub const CYAN: u32 = 0x56b6c2;
pub const ORANGE: u32 = 0xd19a66;

pub const SELECTION: u32 = 0x3e4451;
pub const DIFF_ADD_BG: u32 = 0x27342a;
pub const DIFF_DEL_BG: u32 = 0x3a282c;
pub const DIFF_HUNK: u32 = 0x2c3a4a;
