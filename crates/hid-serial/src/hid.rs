use std::sync::{Arc, Mutex};

use computer_use_core::{
    desktop_to_hid, Capabilities, CaptureBackend, Check, Error, HidSpace, InputBackend, KeyCombo,
    MonitorReach, MouseButton, Point, PointerKind, Result, HID_MAX,
};

use crate::client::HidClient;
use crate::protocol::{Button, Command, MAX_REL, MAX_TAPS};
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
    /// The absolute position this backend sent last (the device keeps it across runs of the server, so a
    /// fresh backend does not know it).
    last_abs: Mutex<Option<(u16, u16)>>,
}

impl HidInput {
    /// `monitors` supplies the monitor layout that `hid_space` refers to.
    pub fn new(client: HidClient, monitors: Arc<dyn CaptureBackend>, hid_space: HidSpace) -> Self {
        Self {
            client,
            monitors,
            hid_space,
            layout: Layout::default(),
            last_abs: Mutex::new(None),
        }
    }

    /// The keyboard layout the target is set to (US unless told otherwise). It decides which
    /// key and whether Shift types a character, so a wrong choice types the wrong symbols.
    pub fn with_layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    /// Moves the pointer by an amount through the device's **relative** mouse (positive `dx` is
    /// right, positive `dy` down). Unlike the absolute mouse this is not tied to the primary monitor,
    /// so the pointer can cross onto the others, but where it ends up depends on where it was and on
    /// the target's pointer acceleration. Not part of [`InputBackend`], which speaks positions.
    pub fn move_relative(&self, dx: i32, dy: i32) -> Result<()> {
        if dx.abs() > MAX_REL || dy.abs() > MAX_REL {
            return Err(Error::InvalidArgument(format!(
                "a relative move is at most {MAX_REL} counts per axis (got {dx}, {dy})"
            )));
        }
        if dx == 0 && dy == 0 {
            return Ok(());
        }
        self.send(Command::MouseMoveRel { dx, dy })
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

const STOPPED_DETAIL: &str = "the emergency stop is engaged on the device: every input is refused until it is released (KEY2)";

impl HidInput {
    /// Whether the device's emergency stop is engaged. A device that says it in `hello` (and in its
    /// `stop` / `resume` events afterwards) is simply asked. Firmware that predates the field is not
    /// told apart by a `ping`, which is answered during a stop, so a relative move of zero is sent:
    /// the stop gate refuses it like any movement and, when the gate is open, it sends nothing to the
    /// target (the firmware's loop does not run for 0, 0).
    fn stop_check(&self) -> Check {
        if self
            .client
            .device_info()
            .is_some_and(|i| i.stopped.is_some())
        {
            return if self.client.is_stopped() {
                Check::fail("hid.stop", STOPPED_DETAIL)
            } else {
                Check::ok("hid.stop", "the emergency stop is not engaged")
            };
        }
        match self.client.call(Command::MouseMoveRel { dx: 0, dy: 0 }) {
            Ok(_) => Check::ok("hid.stop", "the emergency stop is not engaged"),
            Err(e) if e.to_string().contains("emergency stop") => {
                Check::fail("hid.stop", STOPPED_DETAIL)
            }
            Err(e) => Check::warn(
                "hid.stop",
                format!("could not tell whether the emergency stop is engaged: {e}"),
            ),
        }
    }
}

impl InputBackend for HidInput {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            monitors: match self.hid_space {
                HidSpace::Primary => MonitorReach::PrimaryOnly,
                HidSpace::VirtualDesktop | HidSpace::LogicalDesktop => MonitorReach::All,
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
        let (x, y) = desktop_to_hid(&space, self.hid_space.place(&monitors, to));
        // The target's pointer moves only when the absolute value it is given **changes**: the host's input
        // layer drops a position equal to the last one, so a pointer that something else has moved since (a real
        // mouse, the compositor, a relative move) would stay where it was put (measured on GNOME: a click aimed at
        // the position the device had last been sent landed 21 px away, where the pointer had been left). So when
        // the target equals the last position sent, or nothing was sent yet (the device may hold the same value
        // from an earlier run), go through a position one count away first.
        let mut last = self.last_abs.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_none_or(|l| l == (x, y)) {
            self.send(Command::MouseMove {
                x: if x < HID_MAX { x + 1 } else { x - 1 },
                y,
            })?;
        }
        self.send(Command::MouseMove { x, y })?;
        *last = Some((x, y));
        Ok(())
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

    fn checks(&self) -> Vec<Check> {
        let mut checks = Vec::new();
        match self.monitors.monitors() {
            Ok(monitors) if self.hid_space.rect(&monitors).is_none() => checks.push(Check::fail(
                "hid.space",
                format!(
                    "hid_space {:?} does not match any monitor, so a click cannot be placed",
                    self.hid_space
                ),
            )),
            Ok(_) => checks.push(Check::ok(
                "hid.space",
                format!("hid_space {:?} matches a monitor", self.hid_space),
            )),
            Err(e) => checks.push(Check::warn(
                "hid.space",
                format!("cannot read the monitors to check hid_space: {e}"),
            )),
        }
        // A ping opens the connection (and says hello) if it is not open yet: nothing is typed or moved.
        match self.client.call(Command::Ping) {
            Ok(_) => {
                let detail = match self.client.device_info() {
                    Some(info) => format!(
                        "answers; device {:?}, firmware {:?}, protocol {}, features [{}]",
                        info.device,
                        info.firmware,
                        info.protocol,
                        info.features.join(", ")
                    ),
                    None => "answers".to_string(),
                };
                checks.push(Check::ok("hid.device", detail));
                checks.push(self.stop_check());
            }
            Err(e) => checks.push(Check::fail("hid.device", e.to_string())),
        }
        checks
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
