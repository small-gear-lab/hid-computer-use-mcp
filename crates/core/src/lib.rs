//! Geometry and coordinate conversion shared by capture and HID backends.
//!
//! Coordinate spaces, from the model's point of view down to the wire:
//!
//! 1. **image**: pixels of the screenshot returned to the model
//! 2. **desktop**: physical pixels of the virtual desktop (may be negative)
//! 3. **hid**: absolute HID logical units, `0..=HID_MAX`
//!
//! Only the integer sizes in [`ScreenshotMeta`] are authoritative. Every
//! conversion goes through the two functions below, so the rounding rule is
//! defined in exactly one place: **pixel centre, then floor**.

pub mod geometry;

pub use geometry::{
    desktop_to_hid, image_to_desktop, Point, Rect, ScreenshotMeta, Size, HID_MAX,
};
