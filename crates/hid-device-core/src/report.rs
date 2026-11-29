//! USB HID reports and report descriptors, byte for byte, with no USB stack involved.
//!
//! A firmware hands these descriptors to its USB stack and writes the reports it gets from
//! [`crate::HidReports`]. They are checked on the host by a small descriptor parser (see the
//! tests), so a malformed descriptor is caught without the device.

use crate::MOUSE_MAX;

pub const KEYBOARD_REPORT_LEN: usize = 8;
pub const MOUSE_REPORT_LEN: usize = 7;
/// Both mice share one HID interface (one USB endpoint: the ESP32-S3 does not have enough for a
/// separate one), told apart by a report ID that is the first byte of what goes over the wire. The
/// reports built here do not carry it; whoever writes them to the endpoint puts it in front.
pub const MOUSE_REPORT_ID: u8 = 1;
pub const REL_MOUSE_REPORT_ID: u8 = 2;
/// The longest thing written to the pointer endpoint: the absolute mouse's report and its ID.
pub const POINTER_REPORT_MAX: usize = 1 + MOUSE_REPORT_LEN;

/// The relative mouse's report: buttons, X, Y, wheel.
pub const REL_MOUSE_REPORT_LEN: usize = 4;

/// The highest keyboard usage the descriptor declares: Lang2 (0x91). That covers F24 (0x73) and the
/// Japanese keyboard's keys (International1-5, 0x87-0x8B): a host ignores a usage the descriptor
/// does not declare. It is above 127, so the Logical Maximum below needs the two-byte form (the
/// one-byte form is signed).
pub const KEYBOARD_MAX_USAGE: u8 = 0x91;

/// A plain three-button relative mouse with a wheel: the report is buttons (3 bits and padding),
/// then X, Y and the wheel as signed bytes. It moves the pointer by amounts, not to positions, and
/// unlike the absolute mouse it is not tied to the primary monitor: the pointer can cross onto
/// the others.
#[rustfmt::skip]
pub const REL_MOUSE_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, // Usage Page (Generic Desktop)
    0x09, 0x02, // Usage (Mouse)
    0xA1, 0x01, // Collection (Application)
    0x85, REL_MOUSE_REPORT_ID, //   Report ID (2)
    0x09, 0x01, //   Usage (Pointer)
    0xA1, 0x00, //   Collection (Physical)
    0x05, 0x09, //     Usage Page (Buttons)
    0x19, 0x01, //     Usage Minimum (Button 1)
    0x29, 0x03, //     Usage Maximum (Button 3)
    0x15, 0x00, //     Logical Minimum (0)
    0x25, 0x01, //     Logical Maximum (1)
    0x95, 0x03, //     Report Count (3)
    0x75, 0x01, //     Report Size (1)
    0x81, 0x02, //     Input (Data, Variable, Absolute): buttons
    0x95, 0x01, //     Report Count (1)
    0x75, 0x05, //     Report Size (5)
    0x81, 0x01, //     Input (Constant): padding
    0x05, 0x01, //     Usage Page (Generic Desktop)
    0x09, 0x30, //     Usage (X)
    0x09, 0x31, //     Usage (Y)
    0x09, 0x38, //     Usage (Wheel)
    0x15, 0x81, //     Logical Minimum (-127)
    0x25, 0x7F, //     Logical Maximum (127)
    0x75, 0x08, //     Report Size (8)
    0x95, 0x03, //     Report Count (3)
    0x81, 0x06, //     Input (Data, Variable, Relative): X, Y, wheel
    0xC0,       //   End Collection
    0xC0,       // End Collection
];

/// A standard boot-protocol keyboard: modifier byte, a reserved byte, six key slots, and
/// the LED output report that hosts expect from a keyboard.
pub const KEYBOARD_DESCRIPTOR: &[u8] = &[
    0x05,
    0x01, // Usage Page (Generic Desktop)
    0x09,
    0x06, // Usage (Keyboard)
    0xA1,
    0x01, // Collection (Application)
    0x05,
    0x07, //   Usage Page (Keyboard/Keypad)
    0x19,
    0xE0, //   Usage Minimum (Left Control)
    0x29,
    0xE7, //   Usage Maximum (Right GUI)
    0x15,
    0x00, //   Logical Minimum (0)
    0x25,
    0x01, //   Logical Maximum (1)
    0x75,
    0x01, //   Report Size (1)
    0x95,
    0x08, //   Report Count (8)
    0x81,
    0x02, //   Input (Data, Variable, Absolute): modifier byte
    0x95,
    0x01, //   Report Count (1)
    0x75,
    0x08, //   Report Size (8)
    0x81,
    0x01, //   Input (Constant): reserved byte
    0x95,
    0x05, //   Report Count (5)
    0x75,
    0x01, //   Report Size (1)
    0x05,
    0x08, //   Usage Page (LEDs)
    0x19,
    0x01, //   Usage Minimum (Num Lock)
    0x29,
    0x05, //   Usage Maximum (Kana)
    0x91,
    0x02, //   Output (Data, Variable, Absolute): LEDs
    0x95,
    0x01, //   Report Count (1)
    0x75,
    0x03, //   Report Size (3)
    0x91,
    0x01, //   Output (Constant): padding
    0x95,
    0x06, //   Report Count (6)
    0x75,
    0x08, //   Report Size (8)
    0x15,
    0x00, //   Logical Minimum (0)
    0x26,
    KEYBOARD_MAX_USAGE,
    0x00, // Logical Maximum (two bytes: the value is above 127)
    0x05,
    0x07, //   Usage Page (Keyboard/Keypad)
    0x19,
    0x00, //   Usage Minimum (0)
    0x29,
    KEYBOARD_MAX_USAGE, // Usage Maximum
    0x81,
    0x00, //   Input (Data, Array): six key slots
    0xC0, // End Collection
];

/// A mouse with three buttons, absolute X and Y over `0..=MOUSE_MAX`, a vertical wheel and
/// a horizontal wheel (AC Pan).
pub const MOUSE_DESCRIPTOR: &[u8] = &[
    0x05,
    0x01, // Usage Page (Generic Desktop)
    0x09,
    0x02, // Usage (Mouse)
    0xA1,
    0x01, // Collection (Application)
    0x85,
    MOUSE_REPORT_ID, //   Report ID (1)
    0x09,
    0x01, //   Usage (Pointer)
    0xA1,
    0x00, //   Collection (Physical)
    0x05,
    0x09, //     Usage Page (Buttons)
    0x19,
    0x01, //     Usage Minimum (Button 1)
    0x29,
    0x03, //     Usage Maximum (Button 3)
    0x15,
    0x00, //     Logical Minimum (0)
    0x25,
    0x01, //     Logical Maximum (1)
    0x95,
    0x03, //     Report Count (3)
    0x75,
    0x01, //     Report Size (1)
    0x81,
    0x02, //     Input (Data, Variable, Absolute): buttons
    0x95,
    0x01, //     Report Count (1)
    0x75,
    0x05, //     Report Size (5)
    0x81,
    0x01, //     Input (Constant): padding
    0x05,
    0x01, //     Usage Page (Generic Desktop)
    0x09,
    0x30, //     Usage (X)
    0x09,
    0x31, //     Usage (Y)
    0x15,
    0x00, //     Logical Minimum (0)
    0x26,
    (MOUSE_MAX & 0xFF) as u8,
    (MOUSE_MAX >> 8) as u8, // Logical Maximum (32767)
    0x75,
    0x10, //     Report Size (16)
    0x95,
    0x02, //     Report Count (2)
    0x81,
    0x02, //     Input (Data, Variable, Absolute): X and Y
    0x09,
    0x38, //     Usage (Wheel)
    0x15,
    0x81, //     Logical Minimum (-127)
    0x25,
    0x7F, //     Logical Maximum (127)
    0x75,
    0x08, //     Report Size (8)
    0x95,
    0x01, //     Report Count (1)
    0x81,
    0x06, //     Input (Data, Variable, Relative): vertical wheel
    0x05,
    0x0C, //     Usage Page (Consumer)
    0x0A,
    0x38,
    0x02, // Usage (AC Pan)
    0x15,
    0x81, //     Logical Minimum (-127)
    0x25,
    0x7F, //     Logical Maximum (127)
    0x75,
    0x08, //     Report Size (8)
    0x95,
    0x01, //     Report Count (1)
    0x81,
    0x06, //     Input (Data, Variable, Relative): horizontal wheel
    0xC0, //   End Collection
    0xC0, // End Collection
];

pub const KEYBOARD_RELEASED: [u8; KEYBOARD_REPORT_LEN] = [0; KEYBOARD_REPORT_LEN];

/// `modifiers` is the HID modifier byte; one key (`usage` 0 means none) goes in the first slot.
pub fn keyboard_report(modifiers: u8, usage: u8) -> [u8; KEYBOARD_REPORT_LEN] {
    [modifiers, 0, usage, 0, 0, 0, 0, 0]
}

/// `buttons` bits 0-2 are left, right, middle. `wheel` is positive away from the user
/// (scroll up) and `pan` positive to the right, as in HID.
const POINTER_DESCRIPTOR_LEN: usize = MOUSE_DESCRIPTOR.len() + REL_MOUSE_DESCRIPTOR.len();

const fn join_pointer_descriptors() -> [u8; POINTER_DESCRIPTOR_LEN] {
    let mut out = [0u8; POINTER_DESCRIPTOR_LEN];
    let mut i = 0;
    while i < MOUSE_DESCRIPTOR.len() {
        out[i] = MOUSE_DESCRIPTOR[i];
        i += 1;
    }
    let mut j = 0;
    while j < REL_MOUSE_DESCRIPTOR.len() {
        out[i + j] = REL_MOUSE_DESCRIPTOR[j];
        j += 1;
    }
    out
}

/// The descriptor of the pointer interface: the absolute mouse (report ID 1) and the relative mouse
/// (report ID 2) as two top-level collections of one interface.
pub static POINTER_DESCRIPTOR: [u8; POINTER_DESCRIPTOR_LEN] = join_pointer_descriptors();

/// A report of the relative mouse.
pub fn rel_mouse_report(buttons: u8, dx: i8, dy: i8, wheel: i8) -> [u8; REL_MOUSE_REPORT_LEN] {
    [buttons & 0x07, dx as u8, dy as u8, wheel as u8]
}

pub fn mouse_report(buttons: u8, x: u16, y: u16, wheel: i8, pan: i8) -> [u8; MOUSE_REPORT_LEN] {
    let (x, y) = (
        x.min(MOUSE_MAX).to_le_bytes(),
        y.min(MOUSE_MAX).to_le_bytes(),
    );
    [
        buttons & 0x07,
        x[0],
        x[1],
        y[0],
        y[1],
        wheel as u8,
        pan as u8,
    ]
}

#[cfg(test)]
mod tests;
