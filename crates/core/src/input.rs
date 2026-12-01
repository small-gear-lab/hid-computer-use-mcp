use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::geometry::{Point, Rect};
use crate::health::Check;
use crate::key::KeyCombo;
use crate::monitor::{bounding_rect, Monitor};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Which monitors an input backend can reach.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MonitorReach {
    All,
    PrimaryOnly,
    /// Only these monitor indices.
    Only(Vec<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PointerKind {
    Absolute,
    Relative,
    Both,
}

/// The desktop rectangle that an absolute HID range (`0..=HID_MAX`) maps onto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HidSpace {
    Primary,
    VirtualDesktop,
    Monitor(usize),
}

impl HidSpace {
    pub fn rect(&self, monitors: &[Monitor]) -> Option<Rect> {
        match self {
            HidSpace::Primary => monitors.iter().find(|m| m.primary).map(|m| m.rect),
            HidSpace::VirtualDesktop => bounding_rect(monitors),
            HidSpace::Monitor(i) => monitors.iter().find(|m| m.index == *i).map(|m| m.rect),
        }
    }
}

/// What an input backend can do. Used to choose a backend and to refuse
/// operations it cannot perform, rather than guessing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub monitors: MonitorReach,
    pub pointer: PointerKind,
    /// Only meaningful for absolute HID backends.
    pub hid_space: Option<HidSpace>,
    /// Reaches UAC prompts and the sign-in screen.
    pub secure_desktop: bool,
    /// Reaches the BIOS and other pre-boot screens.
    pub pre_boot: bool,
    /// Needs a helper or resident program on the target machine.
    pub needs_target_software: bool,
}

impl Capabilities {
    pub fn can_reach(&self, monitor: &Monitor) -> bool {
        match &self.monitors {
            MonitorReach::All => true,
            MonitorReach::PrimaryOnly => monitor.primary,
            MonitorReach::Only(list) => list.contains(&monitor.index),
        }
    }

    /// Error out instead of sending input to the wrong place.
    pub fn ensure_reach(&self, monitor: &Monitor) -> Result<()> {
        if self.can_reach(monitor) {
            Ok(())
        } else {
            Err(Error::Unreachable(monitor.index))
        }
    }
}

/// Sends keyboard and mouse input to the target machine.
///
/// Positions are virtual-desktop pixels. A backend that speaks absolute HID
/// converts them itself with [`crate::desktop_to_hid`] and its `hid_space`.
pub trait InputBackend: Send + Sync {
    fn capabilities(&self) -> Capabilities;

    fn mouse_move(&self, to: Point) -> Result<()>;
    /// Click at the current pointer position.
    fn mouse_click(&self, button: MouseButton, count: u8) -> Result<()>;
    /// Press or release a button (for drags).
    fn mouse_button(&self, button: MouseButton, pressed: bool) -> Result<()>;
    fn scroll(&self, dx: i32, dy: i32) -> Result<()>;
    /// Presses a key combination such as `ctrl+c` (parsed by [`KeyCombo`]'s `FromStr`).
    fn key(&self, combo: &KeyCombo) -> Result<()>;
    fn type_text(&self, text: &str) -> Result<()>;

    /// What this backend (and anything wrapped around it) can find out about itself without
    /// sending any input, for the `doctor` tool: whether a device answers, whether a safeguard is
    /// engaged. Empty by default.
    fn checks(&self) -> Vec<Check> {
        Vec::new()
    }
}
