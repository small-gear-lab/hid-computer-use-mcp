//! Backend traits, geometry and coordinate conversion shared by capture and
//! input backends.
//!
//! Coordinate spaces, from the model's point of view down to the wire:
//!
//! 1. **image**: pixels of the screenshot returned to the model
//! 2. **desktop**: physical pixels of the virtual desktop (may be negative)
//! 3. **hid**: absolute HID logical units, `0..=HID_MAX`
//!
//! Only the integer sizes in [`ScreenshotMeta`] are authoritative. Every
//! conversion goes through [`image_to_desktop`] and [`desktop_to_hid`], so the
//! rounding rule is defined in exactly one place: **pixel centre, then floor**.

pub mod accessibility;
pub mod capture;
pub mod error;
pub mod geometry;
pub mod health;
pub mod input;
pub mod key;
pub mod mock;
pub mod monitor;

pub use accessibility::{AccessibilityBackend, UiNode, UiRequest, UiTree};
pub use capture::{Capture, CaptureBackend};
pub use error::{Error, Result};
pub use geometry::{
    desktop_to_hid, fit_long_edge, image_rect_to_source, image_to_desktop, normalize_axis, Point,
    Rect, ScreenshotMeta, Size, HID_MAX,
};
pub use health::{Check, Health};
pub use input::{Capabilities, HidSpace, InputBackend, MonitorReach, MouseButton, PointerKind};
pub use key::{Key, KeyCombo, KeyParseError, Modifier, NamedKey};
pub use monitor::{
    bounding_rect, desktop_to_logical, largest_scale, logical_bounding_rect,
    logical_origin_to_desktop, logical_origin_to_desktop_f, Monitor,
};
