//! The accessibility backend's Linux helper: the AT-SPI tree of an application as the JSON that
//! `accessibility_command` expects (`crates/mcp-server/src/accessibility.rs`).
//!
//! The decisions (arguments, state names, where an element is on the desktop) are plain code and tested
//! anywhere; the D-Bus reading is `reader`, Linux only.

pub mod cli;
pub mod geometry;
pub mod names;
pub mod tree;

#[cfg(target_os = "linux")]
pub mod reader;
#[cfg(target_os = "linux")]
pub mod shell;
#[cfg(target_os = "linux")]
pub mod windows;
