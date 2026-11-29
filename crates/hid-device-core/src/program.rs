//! A recorded sequence of reports and pauses, so a command can be worked out synchronously
//! and then played out asynchronously, with the chance to stop in between.
//!
//! [`Recorder`] is a [`UsbOut`] that writes into a [`Program`]. The firmware plays a program
//! step by step, asking [`Program::next_step`] with the current emergency-stop state, which
//! cuts the rest off the moment a stop is engaged.

use heapless::Vec;

use crate::report::{KEYBOARD_REPORT_LEN, MOUSE_REPORT_LEN, REL_MOUSE_REPORT_LEN};
use crate::reports::UsbOut;

/// One thing to do on the USB side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Keyboard([u8; KEYBOARD_REPORT_LEN]),
    Mouse([u8; MOUSE_REPORT_LEN]),
    /// A report of the relative mouse (a movement: dropped, not played, during a stop).
    RelMouse([u8; REL_MOUSE_REPORT_LEN]),
    /// Wait this many milliseconds.
    Wait(u32),
}

/// The most steps one command can record. The largest is `key_taps` with 32 taps of up to
/// seven steps each (a shortcut), plus a margin; a scroll is capped at twenty.
pub const PROGRAM_CAPACITY: usize = 256;

/// The steps of one command, in order, with a cursor for playing them.
#[derive(Debug, Default)]
pub struct Program {
    steps: Vec<Step, PROGRAM_CAPACITY>,
    next: usize,
    /// Set if a step did not fit; the program is then incomplete.
    overflowed: bool,
}

impl Program {
    pub const fn new() -> Self {
        Self {
            steps: Vec::new(),
            next: 0,
            overflowed: false,
        }
    }

    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn overflowed(&self) -> bool {
        self.overflowed
    }

    pub fn clear(&mut self) {
        self.steps.clear();
        self.next = 0;
        self.overflowed = false;
    }

    fn push(&mut self, step: Step) {
        if self.steps.push(step).is_err() {
            self.overflowed = true;
        }
    }

    /// The next step to play, or `None` when the program is finished or has to be cut off.
    ///
    /// While `stopped` is true only a step that *releases* things may be played; everything
    /// else is dropped, along with the rest of the program. A release is a keyboard report with
    /// nothing held, or a mouse report with no buttons and no wheel movement. That way a stop
    /// that arrives in the middle of a shortcut still lets go of the keys it has pressed.
    pub fn next_step(&mut self, stopped: bool) -> Option<Step> {
        while let Some(step) = self.steps.get(self.next).copied() {
            self.next += 1;
            if !stopped || is_release(&step) {
                return Some(step);
            }
            if matches!(step, Step::Wait(_)) {
                continue; // a pause is skipped too; waiting during a stop only delays the release
            }
        }
        None
    }
}

fn is_release(step: &Step) -> bool {
    match step {
        Step::Keyboard(r) => r.iter().all(|b| *b == 0),
        Step::Mouse(r) => r[0] == 0 && r[5] == 0 && r[6] == 0,
        // A movement is never a release; the buttons of the relative mouse are let go through
        // the absolute mouse's report, which carries the same button state.
        Step::RelMouse(_) => false,
        Step::Wait(_) => false,
    }
}

/// A [`UsbOut`] that records into a [`Program`].
#[derive(Debug, Default)]
pub struct Recorder {
    program: Program,
}

impl Recorder {
    pub const fn new() -> Self {
        Self {
            program: Program::new(),
        }
    }

    /// Takes what was recorded since the last call.
    pub fn take(&mut self) -> Program {
        core::mem::take(&mut self.program)
    }
}

impl UsbOut for Recorder {
    fn keyboard(&mut self, report: [u8; KEYBOARD_REPORT_LEN]) {
        self.program.push(Step::Keyboard(report));
    }
    fn mouse(&mut self, report: [u8; MOUSE_REPORT_LEN]) {
        self.program.push(Step::Mouse(report));
    }
    fn rel_mouse(&mut self, report: [u8; REL_MOUSE_REPORT_LEN]) {
        self.program.push(Step::RelMouse(report));
    }
    fn delay_ms(&mut self, ms: u32) {
        self.program.push(Step::Wait(ms));
    }
}

#[cfg(test)]
mod tests;
