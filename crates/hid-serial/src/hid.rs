use std::sync::Arc;

use computer_use_core::{
    desktop_to_hid, Capabilities, CaptureBackend, Error, HidSpace, InputBackend, KeyCombo,
    MonitorReach, MouseButton, Point, PointerKind, Result,
};

use crate::client::HidClient;
use crate::protocol::{Button, Command, MAX_TAPS};
use crate::usage::{combo_tap, text_taps, Layout};

/// An [`InputBackend`] that drives the USB HID device.
///
/// The device only knows its own absolute range, so this backend converts desktop pixels
/// with `hid_space`: the rectangle the target maps that range onto. On Windows and GNOME that
/// is the primary monitor unless the target is configured otherwise, so the default
/// (`HidSpace::Primary`) reaches only the primary monitor, and a click aimed anywhere else is
/// refused instead of landing in the wrong place.
pub struct HidInput {
    client: HidClient,
    monitors: Arc<dyn CaptureBackend>,
    hid_space: HidSpace,
    layout: Layout,
}

impl HidInput {
    /// `monitors` supplies the monitor layout that `hid_space` refers to.
    pub fn new(client: HidClient, monitors: Arc<dyn CaptureBackend>, hid_space: HidSpace) -> Self {
        Self {
            client,
            monitors,
            hid_space,
            layout: Layout::default(),
        }
    }

    /// The keyboard layout the target is set to (US unless told otherwise). It decides which
    /// key and whether Shift types a character, so a wrong choice types the wrong symbols.
    pub fn with_layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    fn send(&self, command: Command) -> Result<()> {
        self.client.call(command).map(|_| ())
    }
}

fn button(b: MouseButton) -> Button {
    match b {
        MouseButton::Left => Button::Left,
        MouseButton::Right => Button::Right,
        MouseButton::Middle => Button::Middle,
    }
}

impl InputBackend for HidInput {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            monitors: match self.hid_space {
                HidSpace::Primary => MonitorReach::PrimaryOnly,
                HidSpace::VirtualDesktop => MonitorReach::All,
                HidSpace::Monitor(i) => MonitorReach::Only(vec![i]),
            },
            pointer: PointerKind::Absolute,
            hid_space: Some(self.hid_space),
            // A real keyboard and mouse: these are what software injection cannot reach.
            secure_desktop: true,
            pre_boot: true,
            needs_target_software: false,
        }
    }

    fn mouse_move(&self, to: Point) -> Result<()> {
        let monitors = self.monitors.monitors()?;
        let space = self.hid_space.rect(&monitors).ok_or_else(|| {
            Error::Backend(format!(
                "hid_space {:?} does not match any monitor",
                self.hid_space
            ))
        })?;
        let (x, y) = desktop_to_hid(&space, to);
        self.send(Command::MouseMove { x, y })
    }

    fn mouse_click(&self, b: MouseButton, count: u8) -> Result<()> {
        self.send(Command::MouseClick {
            button: button(b),
            count,
        })
    }

    fn mouse_button(&self, b: MouseButton, pressed: bool) -> Result<()> {
        self.send(Command::MouseButton {
            button: button(b),
            pressed,
        })
    }

    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        if dx == 0 && dy == 0 {
            return Ok(());
        }
        self.send(Command::Scroll { dx, dy })
    }

    fn key(&self, combo: &KeyCombo) -> Result<()> {
        let (modifiers, usage) = combo_tap(self.layout, combo).map_err(Error::InvalidArgument)?;
        self.send(Command::KeyTap { modifiers, usage })
    }

    fn type_text(&self, text: &str) -> Result<()> {
        // Check everything first, so nothing is typed if part of the text cannot be.
        let taps = text_taps(self.layout, text).map_err(|c| {
            Error::InvalidArgument(format!(
                "cannot type {c:?} through the HID device (printable ASCII only, on a {:?} layout)",
                self.layout
            ))
        })?;
        for chunk in taps.chunks(MAX_TAPS) {
            self.send(Command::KeyTaps {
                taps: chunk.to_vec(),
            })?;
        }
        Ok(())
    }
}
