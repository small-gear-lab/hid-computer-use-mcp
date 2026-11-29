//! The settings menu, driven by the two front buttons.
//!
//! KEY1 moves the cursor to the next row (and round to the top), KEY2 chooses the row. Every screen
//! ends with a way out: `BACK` (one screen up, on every screen but the first) and `EXIT` (leave the
//! menu). A row that sets a value applies it at once, so the screen shows the effect; whether the
//! settings are written to flash is up to the caller, which is told on `EXIT` if they changed. The
//! brightness is one row that steps to the next level each time it is chosen (a screen of its own would
//! not fit its four levels, `BACK` and `EXIT` on the five lines the display holds).
//!
//! A pure state machine, tested on the host; the firmware feeds it button presses and draws it.

use core::fmt::Write;

use heapless::{String, Vec};

use crate::settings::{Rotation, Settings, BRIGHTNESS_LEVELS};

/// Most rows a screen has. With the title that is five lines, which is what the screen holds.
pub const MAX_ROWS: usize = 4;
/// The longest row text, cursor mark and check mark included.
pub const ROW_LEN: usize = 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Main,
    Rotation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    Rotation,
    /// Steps to the next brightness level each time it is chosen.
    Brightness,
    Normal,
    Flipped,
    Back,
    Exit,
}

impl Screen {
    fn title(self) -> &'static str {
        match self {
            Screen::Main => "SETTINGS",
            Screen::Rotation => "ROTATION",
        }
    }

    fn rows(self) -> &'static [Row] {
        match self {
            Screen::Main => &[Row::Rotation, Row::Brightness, Row::Exit],
            Screen::Rotation => &[Row::Normal, Row::Flipped, Row::Back, Row::Exit],
        }
    }
}

/// A button press the menu understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// KEY1: the cursor goes to the next row.
    Next,
    /// KEY2: choose the row under the cursor.
    Select,
}

/// What a press asks of the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Only the cursor or the screen changed.
    None,
    /// A setting changed: apply `Menu::settings` (the screen turns, say).
    Changed,
    /// The menu was left. `save` says the settings differ from what they were when it opened.
    Exit { save: bool },
}

/// One row as it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawnRow {
    pub text: String<ROW_LEN>,
    /// The cursor is on this row.
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Menu {
    screen: Screen,
    cursor: usize,
    settings: Settings,
    opened_with: Settings,
}

impl Menu {
    /// A menu on its first screen, for the settings in force now.
    pub const fn open(settings: Settings) -> Self {
        Self {
            screen: Screen::Main,
            cursor: 0,
            settings,
            opened_with: settings,
        }
    }

    /// The settings as the menu has them now (changed rows already applied).
    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn title(&self) -> &'static str {
        self.screen.title()
    }

    fn go(&mut self, screen: Screen, cursor: usize) {
        self.screen = screen;
        self.cursor = cursor;
    }

    fn set_rotation(&mut self, rotation: Rotation) -> Outcome {
        if self.settings.rotation == rotation {
            return Outcome::None;
        }
        self.settings.rotation = rotation;
        Outcome::Changed
    }

    pub fn press(&mut self, event: Event) -> Outcome {
        let rows = self.screen.rows();
        match event {
            Event::Next => {
                self.cursor = (self.cursor + 1) % rows.len();
                Outcome::None
            }
            Event::Select => match rows[self.cursor] {
                Row::Rotation => {
                    let at = match self.settings.rotation {
                        Rotation::Normal => 0,
                        Rotation::Flipped => 1,
                    };
                    self.go(Screen::Rotation, at);
                    Outcome::None
                }
                Row::Brightness => {
                    let next = match BRIGHTNESS_LEVELS
                        .iter()
                        .position(|level| *level == self.settings.brightness)
                    {
                        Some(i) => BRIGHTNESS_LEVELS[(i + 1) % BRIGHTNESS_LEVELS.len()],
                        None => BRIGHTNESS_LEVELS[0],
                    };
                    self.settings.brightness = next;
                    Outcome::Changed
                }
                Row::Normal => self.set_rotation(Rotation::Normal),
                Row::Flipped => self.set_rotation(Rotation::Flipped),
                Row::Back => {
                    // back to the row that led here
                    self.go(Screen::Main, 0);
                    Outcome::None
                }
                Row::Exit => Outcome::Exit {
                    save: self.settings != self.opened_with,
                },
            },
        }
    }

    fn row_text(&self, row: Row) -> &'static str {
        match row {
            Row::Rotation => "ROTATION",
            // the number follows (`rows`)
            Row::Brightness => "BRIGHT",
            Row::Normal => "0 DEG",
            Row::Flipped => "180 DEG",
            Row::Back => "< BACK",
            Row::Exit => "EXIT",
        }
    }

    fn is_current(&self, row: Row) -> bool {
        matches!(
            (row, self.settings.rotation),
            (Row::Normal, Rotation::Normal) | (Row::Flipped, Rotation::Flipped)
        )
    }

    /// The rows of the current screen, ready to draw: a `>` before the one under the cursor and a
    /// `*` after the value in force.
    pub fn rows(&self) -> Vec<DrawnRow, MAX_ROWS> {
        let mut out = Vec::new();
        for (i, row) in self.screen.rows().iter().enumerate() {
            let selected = i == self.cursor;
            let mut text = String::<ROW_LEN>::new();
            let mark = if selected { '>' } else { ' ' };
            let _ = match row {
                Row::Brightness => write!(
                    text,
                    "{mark} {} {}%",
                    self.row_text(*row),
                    self.settings.brightness
                ),
                _ => write!(
                    text,
                    "{mark} {}{}",
                    self.row_text(*row),
                    if self.is_current(*row) { " *" } else { "" }
                ),
            };
            let _ = out.push(DrawnRow { text, selected });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(menu: &Menu) -> std::vec::Vec<std::string::String> {
        menu.rows().iter().map(|r| r.text.as_str().into()).collect()
    }

    fn open() -> Menu {
        Menu::open(Settings::default())
    }

    #[test]
    fn the_first_screen_has_the_settings_and_a_way_out() {
        let menu = open();
        assert_eq!(menu.title(), "SETTINGS");
        assert_eq!(texts(&menu), ["> ROTATION", "  BRIGHT 100%", "  EXIT"]);
    }

    #[test]
    fn next_moves_the_cursor_and_wraps_round() {
        let mut menu = open();
        assert_eq!(menu.press(Event::Next), Outcome::None);
        assert_eq!(texts(&menu), ["  ROTATION", "> BRIGHT 100%", "  EXIT"]);
        menu.press(Event::Next);
        assert_eq!(texts(&menu), ["  ROTATION", "  BRIGHT 100%", "> EXIT"]);
        menu.press(Event::Next);
        assert_eq!(texts(&menu), ["> ROTATION", "  BRIGHT 100%", "  EXIT"]);
    }

    #[test]
    fn the_rotation_screen_marks_the_value_in_force_and_starts_on_it() {
        let mut menu = open();
        menu.press(Event::Select);
        assert_eq!(menu.title(), "ROTATION");
        assert_eq!(
            texts(&menu),
            ["> 0 DEG *", "  180 DEG", "  < BACK", "  EXIT"]
        );

        let mut flipped = Menu::open(Settings {
            rotation: Rotation::Flipped,
            ..Settings::default()
        });
        flipped.press(Event::Select);
        assert_eq!(
            texts(&flipped),
            ["  0 DEG", "> 180 DEG *", "  < BACK", "  EXIT"]
        );
    }

    #[test]
    fn choosing_a_value_applies_it_at_once_and_says_so_only_when_it_changes() {
        let mut menu = open();
        menu.press(Event::Select); // into ROTATION, cursor on "0 DEG"
        assert_eq!(menu.press(Event::Select), Outcome::None, "already 0");
        menu.press(Event::Next);
        assert_eq!(menu.press(Event::Select), Outcome::Changed);
        assert_eq!(menu.settings().rotation, Rotation::Flipped);
        assert_eq!(
            texts(&menu),
            ["  0 DEG", "> 180 DEG *", "  < BACK", "  EXIT"]
        );
        assert_eq!(menu.press(Event::Select), Outcome::None, "already 180");
    }

    #[test]
    fn back_goes_up_one_screen() {
        let mut menu = open();
        menu.press(Event::Select);
        menu.press(Event::Next);
        menu.press(Event::Next);
        assert_eq!(menu.press(Event::Select), Outcome::None); // BACK
        assert_eq!(menu.title(), "SETTINGS");
        assert_eq!(texts(&menu), ["> ROTATION", "  BRIGHT 100%", "  EXIT"]);
    }

    #[test]
    fn exit_works_from_every_screen_and_says_whether_to_save() {
        // from the first screen, nothing changed
        let mut menu = open();
        menu.press(Event::Next);
        menu.press(Event::Next); // EXIT (the brightness row comes before it)
        assert_eq!(menu.press(Event::Select), Outcome::Exit { save: false });

        // from the rotation screen, after a change
        let mut menu = open();
        menu.press(Event::Select);
        menu.press(Event::Next);
        menu.press(Event::Select); // 180
        menu.press(Event::Next);
        menu.press(Event::Next); // EXIT (BACK, then EXIT)
        assert_eq!(menu.press(Event::Select), Outcome::Exit { save: true });
    }

    #[test]
    fn changing_a_value_and_changing_it_back_needs_no_save() {
        let mut menu = open();
        menu.press(Event::Select);
        menu.press(Event::Next);
        menu.press(Event::Select); // 180
        menu.press(Event::Next);
        // wrap to the top, "0 DEG"
        menu.press(Event::Next);
        menu.press(Event::Next);
        assert_eq!(menu.press(Event::Select), Outcome::Changed);
        menu.press(Event::Next);
        menu.press(Event::Next);
        menu.press(Event::Next);
        assert_eq!(menu.press(Event::Select), Outcome::Exit { save: false });
    }

    #[test]
    fn every_screen_fits_the_display_and_ends_with_a_way_out() {
        for screen in [Screen::Main, Screen::Rotation] {
            let rows = screen.rows();
            assert!(rows.len() <= MAX_ROWS, "{screen:?} has too many rows");
            assert_eq!(*rows.last().unwrap(), Row::Exit, "{screen:?}");
            if screen != Screen::Main {
                assert!(rows.contains(&Row::Back), "{screen:?} has no BACK");
            }
        }
    }

    #[test]
    fn every_row_text_fits_a_line() {
        let all = [
            Row::Rotation,
            Row::Brightness,
            Row::Normal,
            Row::Flipped,
            Row::Back,
            Row::Exit,
        ];
        let menu = open();
        for row in all {
            // cursor mark, space, the text, and the check mark
            assert!(2 + menu.row_text(row).len() + 2 <= ROW_LEN, "{row:?}");
        }
        // the brightness row at its widest: cursor mark, space, "BRIGHT", space, "100", "%"
        let widest = Menu::open(Settings {
            brightness: 100,
            ..Settings::default()
        });
        assert!(widest.rows().iter().all(|r| r.text.len() <= ROW_LEN));
        assert_eq!(widest.rows()[1].text.as_str(), "  BRIGHT 100%");
    }

    #[test]
    fn the_brightness_row_steps_through_the_levels_and_wraps() {
        let mut menu = open(); // 100
        menu.press(Event::Next); // the cursor on the brightness row
        let mut seen = std::vec::Vec::new();
        for _ in 0..5 {
            assert_eq!(menu.press(Event::Select), Outcome::Changed);
            seen.push(menu.settings().brightness);
        }
        assert_eq!(seen, [25, 50, 75, 100, 25]);
        assert_eq!(texts(&menu)[1], "> BRIGHT 25%");
        // the screen stays on the first screen, the cursor where it was
        assert_eq!(menu.title(), "SETTINGS");
    }

    #[test]
    fn a_brightness_that_is_not_a_level_goes_to_the_first_level() {
        let mut menu = Menu::open(Settings {
            brightness: 60,
            ..Settings::default()
        });
        menu.press(Event::Next);
        assert_eq!(menu.press(Event::Select), Outcome::Changed);
        assert_eq!(menu.settings().brightness, BRIGHTNESS_LEVELS[0]);
    }

    #[test]
    fn a_changed_brightness_is_saved_on_exit_and_stepping_round_to_the_start_is_not() {
        let mut menu = open();
        menu.press(Event::Next);
        menu.press(Event::Select); // 25
        menu.press(Event::Next); // EXIT
        assert_eq!(menu.press(Event::Select), Outcome::Exit { save: true });

        // all four steps bring it back to where it was: nothing to save
        let mut menu = open();
        menu.press(Event::Next);
        for _ in 0..BRIGHTNESS_LEVELS.len() {
            menu.press(Event::Select);
        }
        assert_eq!(menu.settings().brightness, 100);
        menu.press(Event::Next); // EXIT
        assert_eq!(menu.press(Event::Select), Outcome::Exit { save: false });
    }
}
