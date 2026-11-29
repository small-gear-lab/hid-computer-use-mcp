//! What the device's screen shows, as pixels. Free of any HAL, so it is tested on the host; the
//! firmware only sends the frame to the panel (`firmware/src/display.rs`).
//!
//! The screen is landscape, 240x135 pixels, RGB565. It shows the state of the device: is a host
//! talking to it, is the emergency stop engaged (the whole screen turns red), and how many commands
//! it has handled, and the battery (voltage, whether USB power is present, whether it is charging).
//! The text is a 5x7 font drawn at twice the size.

use core::fmt::Write;

use heapless::String;

use crate::menu::Menu;

pub const WIDTH: usize = 240;
pub const HEIGHT: usize = 135;
/// Pixels in a frame.
pub const PIXELS: usize = WIDTH * HEIGHT;

const SCALE: usize = 2;
/// A character cell: 5 columns of glyph and one of space, scaled.
const CELL_W: usize = 6 * SCALE;
const LINE_H: usize = 26;
const MARGIN: usize = 8;

pub const BLACK: u16 = 0x0000;
pub const WHITE: u16 = 0xFFFF;
pub const RED: u16 = 0xF800;
pub const GREEN: u16 = 0x07E0;
pub const CYAN: u16 = 0x07FF;
pub const YELLOW: u16 = 0xFFE0;
/// Dark blue, the settings menu's background.
pub const MENU_BACKGROUND: u16 = 0x0008;

/// What the screen reflects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// A program has the serial port open.
    pub host: bool,
    /// The emergency stop is engaged.
    pub stopped: bool,
    /// Requests handled since power-up.
    pub commands: u32,
    /// The battery as the power-management chip reports it; `None` until it has answered.
    pub power: Option<Power>,
    /// The settings menu, when it is open: it takes the whole screen.
    pub menu: Option<Menu>,
}

/// The battery and its charger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Power {
    /// Battery voltage in units of 10 mV (395 is 3.95 V), so the screen is not redrawn for noise.
    pub battery_cv: u16,
    /// A battery is connected.
    pub battery: bool,
    /// USB (5 V in) power is present.
    pub usb: bool,
    /// The charger says it is charging.
    pub charging: bool,
}

/// A single lithium-polymer cell: voltage in units of 10 mV against the charge left, in percent.
/// A typical resting discharge curve; it is read at load and while charging, so it is only a guide
/// (it reads high while charging).
const CURVE: [(u16, u8); 21] = [
    (420, 100),
    (415, 95),
    (411, 90),
    (408, 85),
    (402, 80),
    (398, 75),
    (395, 70),
    (391, 65),
    (387, 60),
    (385, 55),
    (384, 50),
    (382, 45),
    (380, 40),
    (379, 35),
    (377, 30),
    (375, 25),
    (373, 20),
    (371, 15),
    (369, 10),
    (361, 5),
    (327, 0),
];

/// The charge left in percent for a voltage in units of 10 mV, interpolated between the points of
/// [`CURVE`] and clamped to 0..=100.
pub fn percent(battery_cv: u16) -> u8 {
    if battery_cv >= CURVE[0].0 {
        return 100;
    }
    for pair in CURVE.windows(2) {
        let ((high_v, high_p), (low_v, low_p)) = (pair[0], pair[1]);
        if battery_cv >= low_v {
            let span = (high_v - low_v) as u32;
            let into = (battery_cv - low_v) as u32;
            return (low_p as u32 + (high_p - low_p) as u32 * into / span) as u8;
        }
    }
    0
}

impl Power {
    fn text(&self) -> String<20> {
        let mut out = String::<20>::new();
        if !self.battery {
            let _ = out.push_str("BAT: NONE");
            return out;
        }
        let state = if self.charging {
            "CHARGING"
        } else if self.usb {
            "FULL"
        } else {
            "BATTERY"
        };
        let _ = write!(
            out,
            "{}% {}.{:02}V {}",
            percent(self.battery_cv),
            self.battery_cv / 100,
            self.battery_cv % 100,
            state
        );
        out
    }
}

/// The columns of a glyph, least significant bit at the top (the classic 5x7 table, with the
/// descenders of `g j p q y` and the comma in the eighth bit). Every printable ASCII character
/// has one; anything else, and the space, is blank.
fn glyph(c: char) -> [u8; 5] {
    match c {
        '!' => [0x00, 0x00, 0x5F, 0x00, 0x00],
        '"' => [0x00, 0x07, 0x00, 0x07, 0x00],
        '#' => [0x14, 0x7F, 0x14, 0x7F, 0x14],
        '$' => [0x24, 0x2A, 0x7F, 0x2A, 0x12],
        '&' => [0x36, 0x49, 0x56, 0x20, 0x50],
        '\'' => [0x00, 0x08, 0x07, 0x03, 0x00],
        '(' => [0x00, 0x1C, 0x22, 0x41, 0x00],
        ')' => [0x00, 0x41, 0x22, 0x1C, 0x00],
        '*' => [0x14, 0x08, 0x3E, 0x08, 0x14],
        '+' => [0x08, 0x08, 0x3E, 0x08, 0x08],
        ',' => [0x00, 0x80, 0x70, 0x30, 0x00],
        ';' => [0x00, 0x56, 0x36, 0x00, 0x00],
        '=' => [0x14, 0x14, 0x14, 0x14, 0x14],
        '?' => [0x02, 0x01, 0x51, 0x09, 0x06],
        '@' => [0x32, 0x49, 0x79, 0x41, 0x3E],
        '[' => [0x00, 0x7F, 0x41, 0x41, 0x00],
        '\\' => [0x02, 0x04, 0x08, 0x10, 0x20],
        ']' => [0x00, 0x41, 0x41, 0x7F, 0x00],
        '^' => [0x04, 0x02, 0x01, 0x02, 0x04],
        '_' => [0x40, 0x40, 0x40, 0x40, 0x40],
        '`' => [0x00, 0x01, 0x02, 0x04, 0x00],
        '{' => [0x00, 0x08, 0x36, 0x41, 0x00],
        '|' => [0x00, 0x00, 0x7F, 0x00, 0x00],
        '}' => [0x00, 0x41, 0x36, 0x08, 0x00],
        '~' => [0x10, 0x08, 0x08, 0x10, 0x08],
        // Lower case; g, j, p, q and y reach down into the eighth row.
        'a' => [0x20, 0x54, 0x54, 0x54, 0x78],
        'b' => [0x7F, 0x48, 0x44, 0x44, 0x38],
        'c' => [0x38, 0x44, 0x44, 0x44, 0x20],
        'd' => [0x38, 0x44, 0x44, 0x48, 0x7F],
        'e' => [0x38, 0x54, 0x54, 0x54, 0x18],
        'f' => [0x08, 0x7E, 0x09, 0x01, 0x02],
        'g' => [0x18, 0xA4, 0xA4, 0x9C, 0x78],
        'h' => [0x7F, 0x08, 0x04, 0x04, 0x78],
        'i' => [0x00, 0x44, 0x7D, 0x40, 0x00],
        'j' => [0x20, 0x40, 0x44, 0x3D, 0x00],
        'k' => [0x7F, 0x10, 0x28, 0x44, 0x00],
        'l' => [0x00, 0x41, 0x7F, 0x40, 0x00],
        'm' => [0x7C, 0x04, 0x18, 0x04, 0x78],
        'n' => [0x7C, 0x08, 0x04, 0x04, 0x78],
        'o' => [0x38, 0x44, 0x44, 0x44, 0x38],
        'p' => [0xFC, 0x18, 0x24, 0x24, 0x18],
        'q' => [0x18, 0x24, 0x24, 0x18, 0xFC],
        'r' => [0x7C, 0x08, 0x04, 0x04, 0x08],
        's' => [0x48, 0x54, 0x54, 0x54, 0x20],
        't' => [0x04, 0x3F, 0x44, 0x40, 0x20],
        'u' => [0x3C, 0x40, 0x40, 0x20, 0x7C],
        'v' => [0x1C, 0x20, 0x40, 0x20, 0x1C],
        'w' => [0x3C, 0x40, 0x30, 0x40, 0x3C],
        'x' => [0x44, 0x28, 0x10, 0x28, 0x44],
        'y' => [0x4C, 0x90, 0x90, 0x90, 0x7C],
        'z' => [0x44, 0x64, 0x54, 0x4C, 0x44],
        '<' => [0x08, 0x14, 0x22, 0x41, 0x00],
        '>' => [0x41, 0x22, 0x14, 0x08, 0x00],
        '%' => [0x23, 0x13, 0x08, 0x64, 0x62],
        '-' => [0x08, 0x08, 0x08, 0x08, 0x08],
        '.' => [0x00, 0x60, 0x60, 0x00, 0x00],
        '/' => [0x20, 0x10, 0x08, 0x04, 0x02],
        '0' => [0x3E, 0x51, 0x49, 0x45, 0x3E],
        '1' => [0x00, 0x42, 0x7F, 0x40, 0x00],
        '2' => [0x42, 0x61, 0x51, 0x49, 0x46],
        '3' => [0x21, 0x41, 0x45, 0x4B, 0x31],
        '4' => [0x18, 0x14, 0x12, 0x7F, 0x10],
        '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
        '6' => [0x3C, 0x4A, 0x49, 0x49, 0x30],
        '7' => [0x01, 0x71, 0x09, 0x05, 0x03],
        '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
        '9' => [0x06, 0x49, 0x49, 0x29, 0x1E],
        ':' => [0x00, 0x36, 0x36, 0x00, 0x00],
        'A' => [0x7E, 0x11, 0x11, 0x11, 0x7E],
        'B' => [0x7F, 0x49, 0x49, 0x49, 0x36],
        'C' => [0x3E, 0x41, 0x41, 0x41, 0x22],
        'D' => [0x7F, 0x41, 0x41, 0x22, 0x1C],
        'E' => [0x7F, 0x49, 0x49, 0x49, 0x41],
        'F' => [0x7F, 0x09, 0x09, 0x09, 0x01],
        'G' => [0x3E, 0x41, 0x49, 0x49, 0x7A],
        'H' => [0x7F, 0x08, 0x08, 0x08, 0x7F],
        'I' => [0x00, 0x41, 0x7F, 0x41, 0x00],
        'J' => [0x20, 0x40, 0x41, 0x3F, 0x01],
        'K' => [0x7F, 0x08, 0x14, 0x22, 0x41],
        'L' => [0x7F, 0x40, 0x40, 0x40, 0x40],
        'M' => [0x7F, 0x02, 0x0C, 0x02, 0x7F],
        'N' => [0x7F, 0x04, 0x08, 0x10, 0x7F],
        'O' => [0x3E, 0x41, 0x41, 0x41, 0x3E],
        'P' => [0x7F, 0x09, 0x09, 0x09, 0x06],
        'Q' => [0x3E, 0x41, 0x51, 0x21, 0x5E],
        'R' => [0x7F, 0x09, 0x19, 0x29, 0x46],
        'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
        'T' => [0x01, 0x01, 0x7F, 0x01, 0x01],
        'U' => [0x3F, 0x40, 0x40, 0x40, 0x3F],
        'V' => [0x1F, 0x20, 0x40, 0x20, 0x1F],
        'W' => [0x3F, 0x40, 0x38, 0x40, 0x3F],
        'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
        'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
        _ => [0; 5],
    }
}

fn fill(frame: &mut [u16], x: usize, y: usize, w: usize, h: usize, color: u16) {
    for row in y..(y + h).min(HEIGHT) {
        for col in x..(x + w).min(WIDTH) {
            frame[row * WIDTH + col] = color;
        }
    }
}

/// Draws `text` with its top-left corner at (x, y). What does not fit is cut off at the edges.
pub fn draw_text(frame: &mut [u16], x: usize, y: usize, text: &str, color: u16) {
    for (i, c) in text.chars().enumerate() {
        let left = x + i * CELL_W;
        for (column, bits) in glyph(c).into_iter().enumerate() {
            for row in 0..8 {
                if bits >> row & 1 == 1 {
                    fill(
                        frame,
                        left + column * SCALE,
                        y + row * SCALE,
                        SCALE,
                        SCALE,
                        color,
                    );
                }
            }
        }
    }
}

impl Status {
    /// Red while stopped, so it cannot be missed; black otherwise.
    pub fn background(&self) -> u16 {
        if self.stopped {
            RED
        } else {
            BLACK
        }
    }

    /// The lines of text, with the colour each is drawn in.
    pub fn lines(&self) -> [(String<20>, u16); 5] {
        let mut commands = String::<20>::new();
        let _ = write!(commands, "CMDS: {}", self.commands);
        let text = |s: &str| {
            let mut out = String::<20>::new();
            let _ = out.push_str(s);
            out
        };
        [
            (text("HID DEVICE"), CYAN),
            if self.host {
                (text("USB: HOST OK"), GREEN)
            } else {
                (text("USB: WAITING"), YELLOW)
            },
            if self.stopped {
                (text("STOPPED!"), WHITE)
            } else {
                (text("READY"), WHITE)
            },
            (commands, WHITE),
            match &self.power {
                Some(power) => (power.text(), if power.charging { GREEN } else { WHITE }),
                None => (text("BAT: ..."), WHITE),
            },
        ]
    }

    /// Draws the whole screen into `frame` (`PIXELS` long).
    pub fn render(&self, frame: &mut [u16]) {
        assert!(frame.len() >= PIXELS, "the frame is {PIXELS} pixels");
        if let Some(menu) = &self.menu {
            return render_menu(menu, frame);
        }
        frame[..PIXELS].fill(self.background());
        for (i, (line, color)) in self.lines().iter().enumerate() {
            draw_text(frame, MARGIN, MARGIN + i * LINE_H, line, *color);
        }
    }
}

/// The settings menu: a title, then the rows of the screen, the one under the cursor in yellow. The
/// background is blue-ish dark so it cannot be taken for the status screen (black or red).
fn render_menu(menu: &Menu, frame: &mut [u16]) {
    frame[..PIXELS].fill(MENU_BACKGROUND);
    draw_text(frame, MARGIN, MARGIN, menu.title(), CYAN);
    for (i, row) in menu.rows().iter().enumerate() {
        let color = if row.selected { YELLOW } else { WHITE };
        draw_text(frame, MARGIN, MARGIN + (i + 1) * LINE_H, &row.text, color);
    }
}

/// The frame as the panel wants it: two bytes per pixel, high byte first.
pub fn to_panel_bytes(pixels: &[u16], out: &mut [u8]) {
    let (pairs, _) = out.as_chunks_mut::<2>();
    for (pixel, bytes) in pixels.iter().zip(pairs) {
        *bytes = pixel.to_be_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(status: Status) -> std::vec::Vec<u16> {
        let mut f = std::vec![0u16; PIXELS];
        status.render(&mut f);
        f
    }

    fn pixel(f: &[u16], x: usize, y: usize) -> u16 {
        f[y * WIDTH + x]
    }

    /// Rows `y0..y1` contain a pixel that is not `background`.
    fn has_ink(f: &[u16], y0: usize, y1: usize, background: u16) -> bool {
        (y0 * WIDTH..y1 * WIDTH).any(|i| f[i] != background)
    }

    #[test]
    fn the_background_is_black_and_turns_red_when_stopped() {
        let calm = frame(Status::default());
        assert_eq!(pixel(&calm, WIDTH - 1, HEIGHT - 1), BLACK);
        let stopped = frame(Status {
            stopped: true,
            ..Status::default()
        });
        assert_eq!(pixel(&stopped, WIDTH - 1, HEIGHT - 1), RED);
        assert_eq!(pixel(&stopped, 0, 0), RED);
    }

    #[test]
    fn the_letter_h_is_drawn_where_the_font_says() {
        // The first line starts with an H: two vertical bars joined by a middle bar, at twice size.
        let f = frame(Status::default());
        let (x0, y0) = (MARGIN, MARGIN);
        assert_eq!(pixel(&f, x0, y0), CYAN, "top of the left bar");
        assert_eq!(
            pixel(&f, x0 + 1, y0 + 1),
            CYAN,
            "the bar is two pixels wide and tall"
        );
        assert_eq!(pixel(&f, x0 + 4 * SCALE, y0), CYAN, "top of the right bar");
        assert_eq!(
            pixel(&f, x0 + 2 * SCALE, y0),
            BLACK,
            "between the bars at the top"
        );
        assert_eq!(
            pixel(&f, x0 + 2 * SCALE, y0 + 3 * SCALE),
            CYAN,
            "the middle bar"
        );
    }

    #[test]
    fn the_lines_follow_the_state() {
        let waiting = Status::default().lines();
        assert_eq!(waiting[1].0.as_str(), "USB: WAITING");
        assert_eq!(waiting[2].0.as_str(), "READY");
        let busy = Status {
            host: true,
            stopped: true,
            commands: 1234,
            power: None,
            menu: None,
        }
        .lines();
        assert_eq!(busy[1].0.as_str(), "USB: HOST OK");
        assert_eq!(busy[2].0.as_str(), "STOPPED!");
        assert_eq!(busy[3].0.as_str(), "CMDS: 1234");
        let max = Status {
            commands: u32::MAX,
            ..Status::default()
        }
        .lines();
        assert_eq!(max[3].0.as_str(), "CMDS: 4294967295");
    }

    #[test]
    fn five_lines_fit_and_the_bottom_stays_empty() {
        let f = frame(Status {
            host: true,
            stopped: false,
            commands: u32::MAX,
            power: Some(Power {
                battery_cv: 419,
                battery: true,
                usb: true,
                charging: true,
            }),
            menu: None,
        });
        let last_line_bottom = MARGIN + 4 * LINE_H + 7 * SCALE;
        assert!(last_line_bottom < HEIGHT);
        assert!(has_ink(&f, MARGIN + 4 * LINE_H, last_line_bottom, BLACK));
        assert!(!has_ink(&f, last_line_bottom, HEIGHT, BLACK));
    }

    fn power(battery: bool, usb: bool, charging: bool, cv: u16) -> Status {
        Status {
            power: Some(Power {
                battery_cv: cv,
                battery,
                usb,
                charging,
            }),
            ..Status::default()
        }
    }

    #[test]
    fn the_battery_line_says_what_the_chip_says() {
        let text = |s: Status| s.lines()[4].0.clone();
        assert_eq!(text(Status::default()).as_str(), "BAT: ...");
        let cases = [
            (power(true, true, true, 395), "70% 3.95V CHARGING"),
            (power(true, true, false, 420), "100% 4.20V FULL"),
            (power(true, false, false, 371), "15% 3.71V BATTERY"),
            (power(true, false, false, 305), "0% 3.05V BATTERY"),
            (power(false, true, false, 0), "BAT: NONE"),
            // The widest text still fits the 20 characters of a line.
            (power(true, true, true, 999), "100% 9.99V CHARGING"),
        ];
        for (status, expected) in cases {
            assert_eq!(text(status).as_str(), expected);
        }
    }

    #[test]
    fn the_percentage_follows_the_curve() {
        assert_eq!(percent(430), 100);
        assert_eq!(percent(420), 100);
        assert_eq!(percent(419), 99);
        assert_eq!(percent(411), 90);
        assert_eq!(percent(384), 50);
        assert_eq!(percent(327), 0);
        assert_eq!(percent(300), 0);
        assert_eq!(percent(0), 0);
        // Never goes up when the voltage goes down.
        let mut last = 100;
        for cv in (250..=450).rev() {
            let p = percent(cv);
            assert!(p <= last, "{cv}: {p} after {last}");
            last = p;
        }
    }

    #[test]
    fn charging_is_drawn_in_green() {
        assert_eq!(power(true, true, true, 400).lines()[4].1, GREEN);
        assert_eq!(power(true, true, false, 420).lines()[4].1, WHITE);
    }

    #[test]
    fn text_that_does_not_fit_is_cut_not_a_crash() {
        let mut f = std::vec![BLACK; PIXELS];
        draw_text(
            &mut f,
            WIDTH - 5,
            HEIGHT - 3,
            "WIDE TEXT AT THE CORNER",
            WHITE,
        );
        draw_text(&mut f, 1000, 1000, "OFF SCREEN", WHITE);
        assert!(has_ink(&f, 0, HEIGHT, BLACK));
    }

    #[test]
    fn only_the_space_and_what_is_not_ascii_is_blank() {
        assert_eq!(glyph(' '), [0; 5]);
        assert_eq!(glyph('\u{7f}'), [0; 5]);
        assert_eq!(glyph('é'), [0; 5]);
        assert_eq!(glyph('あ'), [0; 5]);
        assert_ne!(glyph('a'), glyph('A'), "lower case has its own shapes");
    }

    /// Every printable ASCII character is drawn, and no two are drawn alike (a slip while typing the
    /// table in would show up as a pair of equal columns).
    #[test]
    fn every_printable_ascii_character_has_its_own_glyph() {
        let all: Vec<char> = (0x21u8..=0x7E).map(char::from).collect();
        assert_eq!(all.len(), 94);
        for (i, a) in all.iter().enumerate() {
            assert_ne!(glyph(*a), [0; 5], "no glyph for {a:?}");
            for b in &all[i + 1..] {
                assert_ne!(glyph(*a), glyph(*b), "{a:?} and {b:?} look the same");
            }
        }
    }

    /// Only the characters that hang below the line use the eighth row.
    #[test]
    fn only_the_descenders_use_the_eighth_row() {
        let low: Vec<char> = (0x21u8..=0x7E)
            .map(char::from)
            .filter(|c| glyph(*c).iter().any(|column| column & 0x80 != 0))
            .collect();
        assert_eq!(low, [',', 'g', 'p', 'q', 'y']);
    }

    /// Every character of every line the screen can show has a glyph: a character without one is
    /// drawn blank (the percent sign once was), and the text-building tests cannot see that.
    #[test]
    fn every_character_the_screen_shows_can_be_drawn() {
        let lines = [
            "HID DEVICE",
            "USB: HOST OK",
            "USB: WAITING",
            "READY",
            "STOPPED!",
            "CMDS: 4294967295",
            "BAT: ...",
            "BAT: NONE",
            "70% 3.95V CHARGING",
            "100% 4.20V FULL",
            "15% 3.71V BATTERY",
            // the settings menu
            "SETTINGS",
            "> ROTATION",
            "  BRIGHT 100%",
            "> BRIGHT 25%",
            "  180 DEG *",
            "  < BACK",
            "  EXIT",
        ];
        for line in lines {
            for c in line.chars().filter(|c| *c != ' ') {
                assert_ne!(glyph(c), [0; 5], "no glyph for {c:?} in {line:?}");
            }
        }
    }

    #[test]
    fn the_menu_takes_the_whole_screen_and_marks_the_cursor_row() {
        use crate::menu::Event;
        use crate::settings::Settings;
        let mut menu = Menu::open(Settings::default());
        menu.press(Event::Next); // the cursor is on the second row
        let f = frame(Status {
            menu: Some(menu),
            // a stopped device still shows the menu, not the red screen
            stopped: true,
            ..Status::default()
        });
        assert_eq!(pixel(&f, WIDTH - 1, HEIGHT - 1), MENU_BACKGROUND);
        assert_eq!(pixel(&f, 0, 0), MENU_BACKGROUND);
        let title = (MARGIN, MARGIN);
        assert!(has_ink(&f, title.1, title.1 + 7 * SCALE, MENU_BACKGROUND));
        // the cursor row (the third line down) is yellow, the first row white
        let colours = |line: usize| {
            (line * LINE_H..(line + 1) * LINE_H)
                .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
                .map(|(x, y)| pixel(&f, x, y))
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert!(colours(2).contains(&YELLOW) && !colours(2).contains(&WHITE));
        assert!(colours(1).contains(&WHITE) && !colours(1).contains(&YELLOW));
    }

    #[test]
    fn the_panel_wants_the_high_byte_first() {
        let mut out = [0u8; 4];
        to_panel_bytes(&[0xF800, 0x07E0], &mut out);
        assert_eq!(out, [0xF8, 0x00, 0x07, 0xE0]);
    }
}
