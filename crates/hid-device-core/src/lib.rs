//! The device side of `docs/protocol.md`.
//!
//! A [`Device`] is a pure state machine: feed it request lines, it writes the response line
//! and calls a [`Hid`] sink for what must happen on the USB side. It knows nothing about
//! USB stacks, timers or pins, so the same code runs on the chip and in host tests.

#![cfg_attr(not(test), no_std)]

pub mod buttons;
pub mod display;
mod line;
pub mod menu;
pub mod program;
pub mod report;
mod reports;
mod request;
pub mod settings;
pub mod watchdog;

use core::fmt::Write;

use heapless::String;

pub use line::{Line, LineReader, MAX_LINE_BYTES};
pub use reports::{HidReports, UsbOut, GAP_MS, HOLD_MS, MODIFIER_LEAD_MS};
use request::{parse, Command, Parsed};

pub const PROTOCOL_VERSION: u32 = 1;
/// Longest response or event line this crate writes.
pub const REPLY_MAX: usize = 256;
/// A held key or button is released after this long without any request.
pub const HOLD_TIMEOUT_MS: u64 = 10_000;
/// The device's absolute pointer range is `0..=MOUSE_MAX`.
pub const MOUSE_MAX: u16 = 32767;
pub const MAX_TAPS: usize = 32;

pub type Reply = String<REPLY_MAX>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl Button {
    fn bit(self) -> u8 {
        match self {
            Button::Left => 1,
            Button::Right => 2,
            Button::Middle => 4,
        }
    }
}

/// What the device does on the USB side. The firmware implements this with real HID
/// reports; tests record the calls.
pub trait Hid {
    fn mouse_move(&mut self, x: u16, y: u16);
    /// Moves the pointer by an amount through the relative mouse (positive `dx` right, positive
    /// `dy` down). Windows applies its pointer acceleration to it.
    fn mouse_move_rel(&mut self, dx: i32, dy: i32);
    fn mouse_button(&mut self, button: Button, pressed: bool);
    /// `count` press/release pairs in quick succession.
    fn mouse_click(&mut self, button: Button, count: u8);
    /// Wheel notches; positive `dy` scrolls down, positive `dx` scrolls right.
    fn scroll(&mut self, dx: i32, dy: i32);
    /// Presses the modifiers and the key together, then releases both.
    fn key_tap(&mut self, modifiers: u8, usage: u8);
    fn release_all(&mut self);
}

#[derive(Debug)]
pub struct Device {
    firmware: &'static str,
    device: &'static str,
    ready: bool,
    stopped: bool,
    /// Bit set of the mouse buttons currently held (see [`Button::bit`]).
    held: u8,
    last_request_ms: u64,
}

impl Device {
    /// `firmware` and `device` appear in the answer to `hello`; they must not contain
    /// quotes or backslashes (they are written into JSON as is).
    pub const fn new(firmware: &'static str, device: &'static str) -> Self {
        Self {
            firmware,
            device,
            ready: false,
            stopped: false,
            held: 0,
            last_request_ms: 0,
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    fn ok(out: &mut Reply, id: u32) {
        out.clear();
        let _ = write!(out, r#"{{"id":{id},"ok":true}}"#);
    }

    fn error(out: &mut Reply, id: u32, code: &str, message: &str) {
        out.clear();
        let _ = write!(
            out,
            r#"{{"id":{id},"ok":false,"error":{{"code":"{code}","message":"{message}"}}}}"#
        );
    }

    /// Handles one complete request line and writes the response (without a newline).
    pub fn handle_line(&mut self, line: &[u8], now_ms: u64, hid: &mut impl Hid, out: &mut Reply) {
        let (id, command) = match parse(line) {
            Parsed::BadJson => return Self::error(out, 0, "bad_json", "needs an id and a cmd"),
            Parsed::UnknownCommand(id) => {
                return Self::error(out, id, "unknown_cmd", "unknown command")
            }
            Parsed::BadArgs(id, message) => return Self::error(out, id, "bad_args", message),
            Parsed::Request(id, command) => (id, command),
        };
        self.last_request_ms = now_ms;

        match command {
            Command::Hello { protocol } => {
                if protocol != PROTOCOL_VERSION {
                    out.clear();
                    let _ = write!(
                        out,
                        r#"{{"id":{id},"ok":false,"error":{{"code":"unsupported_protocol","message":"this device speaks protocol {PROTOCOL_VERSION}"}},"protocol":{PROTOCOL_VERSION}}}"#
                    );
                    return;
                }
                // A new session starts from "nothing pressed".
                hid.release_all();
                self.held = 0;
                self.ready = true;
                out.clear();
                let _ = write!(
                    out,
                    r#"{{"id":{id},"ok":true,"protocol":{PROTOCOL_VERSION},"firmware":"{}","device":"{}","features":["mouse_abs","mouse_rel","keyboard"],"stopped":{}}}"#,
                    self.firmware, self.device, self.stopped
                );
                return;
            }
            Command::Ping => return Self::ok(out, id),
            _ if !self.ready => return Self::error(out, id, "not_ready", "say hello first"),
            _ if self.stopped => return Self::error(out, id, "stopped", "emergency stop"),
            _ => {}
        }

        match command {
            Command::MouseMove { x, y } => hid.mouse_move(x, y),
            Command::MouseButton { button, pressed } => {
                if pressed {
                    self.held |= button.bit();
                } else {
                    self.held &= !button.bit();
                }
                hid.mouse_button(button, pressed);
            }
            Command::MouseClick { button, count } => hid.mouse_click(button, count),
            Command::Scroll { dx, dy } => hid.scroll(dx, dy),
            Command::MouseMoveRel { dx, dy } => hid.mouse_move_rel(dx, dy),
            Command::KeyTap { modifiers, usage } => hid.key_tap(modifiers, usage),
            Command::KeyTaps(taps) => {
                for (modifiers, usage) in taps {
                    hid.key_tap(modifiers, usage);
                }
            }
            Command::ReleaseAll => {
                hid.release_all();
                self.held = 0;
            }
            Command::Hello { .. } | Command::Ping => unreachable!("handled above"),
        }
        Self::ok(out, id);
    }

    /// The answer to a line that exceeded [`MAX_LINE_BYTES`].
    pub fn line_too_long(&mut self, out: &mut Reply) {
        Self::error(out, 0, "line_too_long", "line exceeds 512 bytes");
    }

    /// The emergency-stop button was pressed: release everything and refuse commands.
    /// Writes the `stop` event.
    pub fn press_stop(&mut self, hid: &mut impl Hid, out: &mut Reply) {
        self.stopped = true;
        self.held = 0;
        hid.release_all();
        out.clear();
        let _ = out.push_str(r#"{"event":"stop"}"#);
    }

    /// The emergency stop was released. Writes the `resume` event.
    pub fn release_stop(&mut self, out: &mut Reply) {
        self.stopped = false;
        out.clear();
        let _ = out.push_str(r#"{"event":"resume"}"#);
    }

    /// Call regularly with the current time. Releases everything if a button is held and no
    /// request arrived for [`HOLD_TIMEOUT_MS`]. Returns whether it did.
    pub fn tick(&mut self, now_ms: u64, hid: &mut impl Hid) -> bool {
        if self.held != 0 && now_ms.saturating_sub(self.last_request_ms) >= HOLD_TIMEOUT_MS {
            hid.release_all();
            self.held = 0;
            return true;
        }
        false
    }

    /// The host went away (serial port closed): release everything and start over.
    pub fn on_disconnect(&mut self, hid: &mut impl Hid) {
        hid.release_all();
        self.held = 0;
        self.ready = false;
    }
}

#[cfg(test)]
mod tests;
