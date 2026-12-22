//! Throughline core library: model, parsers and the live watcher.
//!
//! The GPUI desktop UI lives in [`ui`] and is only compiled on desktop
//! platforms; everything else is portable and unit-tested.

pub mod headless;
pub mod mcp;
pub mod model;
pub mod parsers;
pub mod watcher;

#[cfg(desktop)]
pub mod ui;
