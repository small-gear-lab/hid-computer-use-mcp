use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::geometry::{Point, Rect};
use crate::health::Check;
use crate::key::KeyCombo;
use crate::monitor::{bounding_rect, desktop_to_logical, logical_bounding_rect, Monitor};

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
    /// The compositor's logical layout (GNOME/Mutter): the range covers the bounding rectangle of the monitors in
    /// *logical* pixels. Same as `VirtualDesktop` when every monitor has the same scale; with different scales
    /// (125 % next to 100 %) the desktop pixels are not proportional to the logical ones, and a click aimed with
    /// `VirtualDesktop` lands far from where it was aimed (measured: 100 px off).
    LogicalDesktop,
    Monitor(usize),
}

impl HidSpace {
    pub fn rect(&self, monitors: &[Monitor]) -> Option<Rect> {
        match self {
            HidSpace::Primary => monitors.iter().find(|m| m.primary).map(|m| m.rect),
            HidSpace::VirtualDesktop => bounding_rect(monitors),
            HidSpace::LogicalDesktop => logical_bounding_rect(monitors),
            HidSpace::Monitor(i) => monitors.iter().find(|m| m.index == *i).map(|m| m.rect),
        }
    }
}

impl HidSpace {
    /// A desktop pixel in the coordinates of [`HidSpace::rect`]: the same pixel for every space but
    /// `LogicalDesktop`, where `rect` is in logical pixels and so is the result.
    pub fn place(&self, monitors: &[Monitor], p: Point) -> Point {
        match self {
            HidSpace::LogicalDesktop => desktop_to_logical(monitors, p).unwrap_or(p),
            _ => p,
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

    /// Why this backend cannot be used at all right now, when it can say: a helper that could not start, a
    /// permission that was declined. `None` when it is usable or has nothing to say. The server gives this as
    /// the reason instead of "cannot reach monitor" (what a backend that reaches nothing makes of every click),
    /// and `doctor` shows it.
    fn unavailable(&self) -> Option<String> {
        None
    }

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
