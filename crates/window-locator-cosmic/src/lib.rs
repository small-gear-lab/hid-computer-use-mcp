//! The COSMIC counterpart of the GNOME Shell extension `window-locator`
//! (`gnome-shell-extension/window-locator@small-gear-lab.com`): tells the programs you have allowed where a
//! window is on the desktop, over the same D-Bus interface.
//!
//! The decisions (who is allowed, which window is meant) are plain code in `policy`, tested anywhere.

pub mod policy;

#[cfg(target_os = "linux")]
pub mod protocol;
#[cfg(target_os = "linux")]
pub mod service;
#[cfg(target_os = "linux")]
pub mod wayland;
