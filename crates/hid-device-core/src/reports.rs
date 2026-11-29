//! Turns [`Hid`] operations into the sequence of USB reports (and pauses) that performs them.

use crate::report::{
    keyboard_report, mouse_report, rel_mouse_report, KEYBOARD_RELEASED, KEYBOARD_REPORT_LEN,
    MOUSE_REPORT_LEN, REL_MOUSE_REPORT_LEN,
};
use crate::{Button, Hid};

/// How long a key or a button is held down.
pub const HOLD_MS: u32 = 20;
/// Pause between the presses of a double or triple click and between typed keys.
pub const GAP_MS: u32 = 30;
/// Pause between a modifier going down and the key that goes with it.
pub const MODIFIER_LEAD_MS: u32 = 5;

/// Where reports go. The firmware writes them to the USB endpoints; tests record them.
pub trait UsbOut {
    fn keyboard(&mut self, report: [u8; KEYBOARD_REPORT_LEN]);
    fn mouse(&mut self, report: [u8; MOUSE_REPORT_LEN]);
    fn rel_mouse(&mut self, report: [u8; REL_MOUSE_REPORT_LEN]);
    fn delay_ms(&mut self, ms: u32);
}

/// An implementation of [`Hid`] on top of [`UsbOut`]. It remembers the pointer position and
/// the held buttons, because an absolute mouse report always carries both.
pub struct HidReports<U: UsbOut> {
    usb: U,
    buttons: u8,
    x: u16,
    y: u16,
}

fn bit(button: Button) -> u8 {
    match button {
        Button::Left => 1,
        Button::Right => 2,
        Button::Middle => 4,
    }
}

/// The largest wheel step one report carries.
const WHEEL_STEP: i32 = 127;

/// The most reports one `scroll` sends per direction. A value that is wildly too large (a
/// slip of a few digits) must not keep the device busy for hours, so anything beyond
/// `MAX_WHEEL_REPORTS * 127` notches is cut off.
pub const MAX_WHEEL_REPORTS: u32 = 10;

/// The largest movement one relative report carries, per axis.
const REL_STEP: i32 = 127;

/// The most reports one `mouse_move_rel` sends, so a slip of a few digits cannot keep the device
/// busy: beyond `MAX_REL_REPORTS * 127` counts per axis the move is cut off. The request parser
/// refuses larger values (`MAX_REL`) before they get here.
pub const MAX_REL_REPORTS: u32 = 64;
/// Pause between the reports of one relative move.
pub const REL_GAP_MS: u32 = 2;

impl<U: UsbOut> HidReports<U> {
    pub fn new(usb: U) -> Self {
        Self {
            usb,
            buttons: 0,
            x: 0,
            y: 0,
        }
    }

    pub fn usb(&mut self) -> &mut U {
        &mut self.usb
    }

    fn send_mouse(&mut self, wheel: i8, pan: i8) {
        self.usb
            .mouse(mouse_report(self.buttons, self.x, self.y, wheel, pan));
    }

    /// `amount` notches in steps a report can carry, `send` called with each step. At most
    /// [`MAX_WHEEL_REPORTS`] steps are sent; the rest is dropped.
    fn steps(amount: i32, mut send: impl FnMut(i8)) {
        let mut left = amount;
        for _ in 0..MAX_WHEEL_REPORTS {
            if left == 0 {
                break;
            }
            let step = left.clamp(-WHEEL_STEP, WHEEL_STEP);
            send(step as i8);
            left -= step;
        }
    }
}

impl<U: UsbOut> Hid for HidReports<U> {
    fn mouse_move(&mut self, x: u16, y: u16) {
        // A report that is all zeros (no button, (0, 0), no wheel) is ignored by Windows: the
        // pointer stays where it was (measured on a real unit). One step off the corner is
        // not visible (1/32768 of the range) and makes the report count.
        let y = if x == 0 && y == 0 && self.buttons == 0 {
            1
        } else {
            y
        };
        self.x = x;
        self.y = y;
        self.send_mouse(0, 0);
    }

    fn mouse_move_rel(&mut self, dx: i32, dy: i32) {
        let (mut x, mut y) = (dx, dy);
        for _ in 0..MAX_REL_REPORTS {
            if x == 0 && y == 0 {
                break;
            }
            let (step_x, step_y) = (x.clamp(-REL_STEP, REL_STEP), y.clamp(-REL_STEP, REL_STEP));
            self.usb.rel_mouse(rel_mouse_report(
                self.buttons,
                step_x as i8,
                step_y as i8,
                0,
            ));
            x -= step_x;
            y -= step_y;
            self.usb.delay_ms(REL_GAP_MS);
        }
    }

    fn mouse_button(&mut self, button: Button, pressed: bool) {
        if pressed {
            self.buttons |= bit(button);
        } else {
            self.buttons &= !bit(button);
        }
        self.send_mouse(0, 0);
    }

    fn mouse_click(&mut self, button: Button, count: u8) {
        for i in 0..count {
            if i > 0 {
                self.usb.delay_ms(GAP_MS);
            }
            self.mouse_button(button, true);
            self.usb.delay_ms(HOLD_MS);
            self.mouse_button(button, false);
        }
    }

    fn scroll(&mut self, dx: i32, dy: i32) {
        // The wheel is positive away from the user (up), but `dy > 0` means down.
        Self::steps(dy.saturating_neg(), |step| self.send_mouse(step, 0));
        Self::steps(dx, |step| self.send_mouse(0, step));
    }

    fn key_tap(&mut self, modifiers: u8, usage: u8) {
        // Modifiers go down first, then the key, as when a person types the shortcut.
        if modifiers != 0 {
            self.usb.keyboard(keyboard_report(modifiers, 0));
            if usage != 0 {
                self.usb.delay_ms(MODIFIER_LEAD_MS);
            }
        }
        if usage != 0 {
            self.usb.keyboard(keyboard_report(modifiers, usage));
        }
        self.usb.delay_ms(HOLD_MS);
        if usage != 0 && modifiers != 0 {
            self.usb.keyboard(keyboard_report(modifiers, 0));
        }
        self.usb.keyboard(KEYBOARD_RELEASED);
        self.usb.delay_ms(GAP_MS);
    }

    fn release_all(&mut self) {
        self.usb.keyboard(KEYBOARD_RELEASED);
        self.buttons = 0;
        self.send_mouse(0, 0);
    }
}

#[cfg(test)]
mod tests;
