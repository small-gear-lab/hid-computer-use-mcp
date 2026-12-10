//! Resident helpers for GNOME/Wayland (see docs/helper-session.md): `capture-portal` and
//! `input-portal`. The arithmetic and tables (`display`, `keys`, `mapping`, `state`) are tested
//! anywhere; the D-Bus parts are Linux only and need a GNOME session to try.

pub mod desktop;
pub mod display;
pub mod keys;
pub mod mapping;
pub mod state;
pub mod wayland_outputs;

#[cfg(target_os = "linux")]
pub mod capture_portal;
#[cfg(target_os = "linux")]
pub mod frame;
#[cfg(target_os = "linux")]
pub mod input_portal;
#[cfg(target_os = "linux")]
pub mod mutter;
#[cfg(all(target_os = "linux", feature = "screencast"))]
pub mod screencast;
