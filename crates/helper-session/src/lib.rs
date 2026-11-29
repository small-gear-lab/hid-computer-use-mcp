//! Backends for a **resident helper**: one process that is started once and then answers many
//! requests over stdin/stdout. It exists for sessions that need a one-time permission (the GNOME
//! RemoteDesktop and Screenshot portals), where starting a process per operation, as
//! `input-command` and `capture-command` do, would ask again every time.
//!
//! * [`SessionInput`] and [`SessionCapture`] are the server's backends.
//! * [`serve`] and [`Handler`] are for writing a helper.
//! * The format is in [`protocol`] and docs/helper-session.md.

mod capture;
pub mod client;
mod input;
pub mod protocol;
mod server;

pub use capture::SessionCapture;
pub use input::SessionInput;
pub use server::{serve, Handler};

#[cfg(test)]
mod tests;
