//! Internal trace model shared by every parser and the UI.

pub mod event;
pub mod file_change;
pub mod pricing;
pub mod session;
pub mod tokens;

pub use event::{
    EventId, EventKind, ToolCall, ToolKind, ToolResult, TraceEvent, first_line, summarize_tool_input,
    truncate_chars,
};
pub use file_change::{FileChange, SideBySideRow, diff_stats, patch_stats};
pub use pricing::{ModelPricing, estimate_cost, format_usd, pricing_for};
pub use session::{Session, SessionSource};
pub use tokens::{TokenUsage, compact_count};
