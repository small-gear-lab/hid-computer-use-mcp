//! The device's two front buttons as an emergency stop: debouncing and what each one does.
//!
//! This is plain logic fed with the pin levels and a clock, so it is tested on the host; the
//! firmware only reads the pins and passes the levels in.

/// A button must read the same for this long before the change is believed.
pub const DEBOUNCE_MS: u64 = 30;

/// What a press asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonAction {
    /// Engage the emergency stop.
    Stop,
    /// Release the emergency stop.
    Resume,
}

/// One debounced button.
#[derive(Clone, Copy, Debug)]
struct Debounced {
    /// The believed state: true = pressed.
    pressed: bool,
    /// The state the pin showed last time, and since when.
    raw: bool,
    since_ms: u64,
}

impl Debounced {
    const fn new() -> Self {
        Self {
            pressed: false,
            raw: false,
            since_ms: 0,
        }
    }

    /// Feeds a sample. Returns true on the moment a press is believed (a rising edge).
    fn update(&mut self, raw: bool, now_ms: u64) -> bool {
        if raw != self.raw {
            self.raw = raw;
            self.since_ms = now_ms;
            return false;
        }
        if raw != self.pressed && now_ms.saturating_sub(self.since_ms) >= DEBOUNCE_MS {
            self.pressed = raw;
            return raw;
        }
        false
    }
}

/// KEY1 stops, KEY2 resumes. Both only act when a press is believed, so holding a button or
/// bouncing contacts cannot repeat the action.
#[derive(Clone, Copy, Debug)]
pub struct StopButtons {
    key1: Debounced,
    key2: Debounced,
}

impl Default for StopButtons {
    fn default() -> Self {
        Self::new()
    }
}

impl StopButtons {
    pub const fn new() -> Self {
        Self {
            key1: Debounced::new(),
            key2: Debounced::new(),
        }
    }

    /// Feeds the two buttons' states (true = pressed) and the time. Call it every few
    /// milliseconds. If both are pressed at once the stop wins: stopping is the safe choice.
    pub fn update(&mut self, key1: bool, key2: bool, now_ms: u64) -> Option<ButtonAction> {
        let stop = self.key1.update(key1, now_ms);
        let resume = self.key2.update(key2, now_ms);
        if stop {
            Some(ButtonAction::Stop)
        } else if resume {
            Some(ButtonAction::Resume)
        } else {
            None
        }
    }

    /// Whether a button is currently believed to be held.
    pub fn any_held(&self) -> bool {
        self.key1.pressed || self.key2.pressed
    }

    /// Which buttons are believed to be held, as (KEY1, KEY2).
    pub fn held(&self) -> (bool, bool) {
        (self.key1.pressed, self.key2.pressed)
    }
}

/// Both buttons held this long open the settings menu. Long enough that it is never an accident.
pub const MENU_HOLD_MS: u64 = 2000;

/// Notices the two buttons being held together for [`MENU_HOLD_MS`].
#[derive(Clone, Copy, Debug, Default)]
pub struct MenuGesture {
    /// Since when both have been held; `None` while they are not.
    both_since_ms: Option<u64>,
    /// Already reported for this hold, so it is reported once.
    reported: bool,
}

impl MenuGesture {
    pub const fn new() -> Self {
        Self {
            both_since_ms: None,
            reported: false,
        }
    }

    /// Feeds the held states (from [`StopButtons::held`]) and the time. True once, at the moment
    /// the hold has lasted long enough; the buttons must both be let go before it can fire again.
    pub fn update(&mut self, key1: bool, key2: bool, now_ms: u64) -> bool {
        if !(key1 && key2) {
            self.both_since_ms = None;
            self.reported = false;
            return false;
        }
        let since = *self.both_since_ms.get_or_insert(now_ms);
        if !self.reported && now_ms.saturating_sub(since) >= MENU_HOLD_MS {
            self.reported = true;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests;
