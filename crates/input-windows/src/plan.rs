//! Turns operations into the low-level events handed to `SendInput`.
//! Pure functions, no Windows API, so they are tested everywhere.

use computer_use_core::{
    normalize_axis, Key, KeyCombo, Modifier, MouseButton, NamedKey, Point, Rect,
};

/// `SendInput` normalizes absolute positions to this range.
pub const ABSOLUTE_MAX: u32 = 65535;

/// One wheel notch.
pub const WHEEL_DELTA: i32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Absolute position, `0..=ABSOLUTE_MAX` over the whole virtual desktop.
    MoveAbsolute {
        x: u32,
        y: u32,
    },
    Button {
        button: MouseButton,
        down: bool,
    },
    /// Vertical wheel; positive is away from the user (scroll up).
    WheelVertical(i32),
    /// Horizontal wheel; positive is to the right.
    WheelHorizontal(i32),
    Key {
        vk: u16,
        extended: bool,
        down: bool,
    },
    /// A UTF-16 code unit typed as text, independent of the keyboard layout.
    Unicode {
        unit: u16,
        down: bool,
    },
}

pub fn move_to(virtual_desktop: &Rect, to: Point) -> Vec<Event> {
    vec![Event::MoveAbsolute {
        x: normalize_axis(to.x, virtual_desktop.x, virtual_desktop.width, ABSOLUTE_MAX),
        y: normalize_axis(
            to.y,
            virtual_desktop.y,
            virtual_desktop.height,
            ABSOLUTE_MAX,
        ),
    }]
}

pub fn button(button: MouseButton, down: bool) -> Vec<Event> {
    vec![Event::Button { button, down }]
}

/// `count` presses in a row, in one batch so they fall inside the double-click time.
pub fn click(button: MouseButton, count: u8) -> Vec<Event> {
    (0..count)
        .flat_map(|_| {
            [
                Event::Button { button, down: true },
                Event::Button {
                    button,
                    down: false,
                },
            ]
        })
        .collect()
}

/// `dy > 0` scrolls down and `dx > 0` scrolls right, in wheel notches.
pub fn scroll(dx: i32, dy: i32) -> Vec<Event> {
    let mut events = Vec::new();
    if dy != 0 {
        events.push(Event::WheelVertical(-dy.saturating_mul(WHEEL_DELTA)));
    }
    if dx != 0 {
        events.push(Event::WheelHorizontal(dx.saturating_mul(WHEEL_DELTA)));
    }
    events
}

fn modifier_vk(m: Modifier) -> u16 {
    match m {
        Modifier::Ctrl => 0x11,  // VK_CONTROL
        Modifier::Shift => 0x10, // VK_SHIFT
        Modifier::Alt => 0x12,   // VK_MENU
        Modifier::Meta => 0x5B,  // VK_LWIN
    }
}

fn named_vk(k: NamedKey) -> (u16, bool) {
    match k {
        NamedKey::Enter => (0x0D, false),
        NamedKey::Esc => (0x1B, false),
        NamedKey::Tab => (0x09, false),
        NamedKey::Space => (0x20, false),
        NamedKey::Backspace => (0x08, false),
        NamedKey::Delete => (0x2E, true),
        NamedKey::Insert => (0x2D, true),
        NamedKey::Home => (0x24, true),
        NamedKey::End => (0x23, true),
        NamedKey::PageUp => (0x21, true),
        NamedKey::PageDown => (0x22, true),
        NamedKey::Up => (0x26, true),
        NamedKey::Down => (0x28, true),
        NamedKey::Left => (0x25, true),
        NamedKey::Right => (0x27, true),
        NamedKey::CapsLock => (0x14, false),
        NamedKey::NumLock => (0x90, true),
        NamedKey::ScrollLock => (0x91, false),
        NamedKey::PrintScreen => (0x2C, true),
        NamedKey::Pause => (0x13, false),
        NamedKey::Menu => (0x5D, true),              // VK_APPS
        NamedKey::ZenkakuHankaku => (0x19, false),   // VK_KANJI
        NamedKey::Henkan => (0x1C, false),           // VK_CONVERT
        NamedKey::Muhenkan => (0x1D, false),         // VK_NONCONVERT
        NamedKey::KatakanaHiragana => (0x15, false), // VK_KANA
        NamedKey::Eisu => (0xF0, false),             // VK_OEM_ATTN
    }
}

/// Virtual-key code of a main-keyboard character key (US layout names for punctuation).
fn char_vk(c: char) -> Option<u16> {
    Some(match c {
        'a'..='z' => 0x41 + (c as u16 - 'a' as u16),
        '0'..='9' => 0x30 + (c as u16 - '0' as u16),
        ';' => 0xBA,
        '=' | '+' => 0xBB,
        ',' => 0xBC,
        '-' => 0xBD,
        '.' => 0xBE,
        '/' => 0xBF,
        '`' => 0xC0,
        '[' => 0xDB,
        '\\' => 0xDC,
        ']' => 0xDD,
        '\'' => 0xDE,
        _ => return None,
    })
}

fn key_vk(key: Key) -> Result<(u16, bool), String> {
    match key {
        Key::Char(c) => char_vk(c).map(|vk| (vk, false)).ok_or_else(|| {
            format!("{c:?} is not a key on its own; use shift+<key> for shifted symbols")
        }),
        Key::F(n) => Ok((0x70 + (n as u16 - 1), false)), // VK_F1 = 0x70 ... VK_F24 = 0x87
        Key::Named(k) => Ok(named_vk(k)),
        Key::Modifier(m) => Ok((modifier_vk(m), false)),
    }
}

/// Modifiers down in order, the key down and up, modifiers up in reverse order.
pub fn key(combo: &KeyCombo) -> Result<Vec<Event>, String> {
    let (vk, extended) = key_vk(combo.key)?;
    let mut events = Vec::new();
    for m in &combo.modifiers {
        events.push(Event::Key {
            vk: modifier_vk(*m),
            extended: false,
            down: true,
        });
    }
    events.push(Event::Key {
        vk,
        extended,
        down: true,
    });
    events.push(Event::Key {
        vk,
        extended,
        down: false,
    });
    for m in combo.modifiers.iter().rev() {
        events.push(Event::Key {
            vk: modifier_vk(*m),
            extended: false,
            down: false,
        });
    }
    Ok(events)
}

/// Text as Unicode key events. Line breaks and tabs become the Enter and Tab keys, which
/// is what applications expect; `\r\n` is a single Enter.
pub fn text(text: &str) -> Vec<Event> {
    let mut events = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' | '\n' => events.extend(press(0x0D, false)),
            '\t' => events.extend(press(0x09, false)),
            c => {
                let mut units = [0u16; 2];
                for &unit in c.encode_utf16(&mut units).iter() {
                    events.push(Event::Unicode { unit, down: true });
                    events.push(Event::Unicode { unit, down: false });
                }
            }
        }
    }
    events
}

fn press(vk: u16, extended: bool) -> [Event; 2] {
    [
        Event::Key {
            vk,
            extended,
            down: true,
        },
        Event::Key {
            vk,
            extended,
            down: false,
        },
    ]
}

/// Window classes whose text input goes through TSF only: the classic IME interface that `input.exe ime`
/// asks does not know their IME state and answers "off" whatever it is. `RichEditD2DPT` was measured (the
/// text box of the new Windows 11 Notepad, with Google Japanese Input: `ka` made a composing か while the
/// classic interface said off); the others are kinds of window that take their input through TSF by
/// design and were not tried.
const TSF_ONLY_CLASSES: &[&str] = &[
    "RichEditD2DPT",
    "Windows.UI.Input.InputSite.WindowClass",
    "Microsoft.UI.Content.DesktopChildSiteBridge",
    "Windows.UI.Core.CoreWindow",
];

/// Whether a window of this class is one whose IME state cannot be read (see `TSF_ONLY_CLASSES`).
pub fn ime_unreadable(class: &str) -> bool {
    TSF_ONLY_CLASSES.contains(&class)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(s: &str) -> KeyCombo {
        s.parse().unwrap()
    }

    fn vks(events: &[Event]) -> Vec<(u16, bool)> {
        events
            .iter()
            .map(|e| match e {
                Event::Key { vk, down, .. } => (*vk, *down),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn moving_normalizes_over_the_virtual_desktop() {
        let desktop = Rect {
            x: 0,
            y: -1513,
            width: 5760,
            height: 2593,
        };
        let events = move_to(&desktop, Point { x: 0, y: -1513 });
        assert_eq!(events, vec![Event::MoveAbsolute { x: 5, y: 12 }]);
        // a point on the primary monitor, right of and below the origin
        let Event::MoveAbsolute { x, y } = move_to(&desktop, Point { x: 960, y: 540 })[0] else {
            panic!()
        };
        assert_eq!(x, (2 * 960 + 1) * 65535 / (2 * 5760));
        assert_eq!(y, (2 * (540 + 1513) + 1) * 65535 / (2 * 2593));
    }

    #[test]
    fn a_click_is_press_release_repeated() {
        assert_eq!(click(MouseButton::Left, 1).len(), 2);
        let triple = click(MouseButton::Right, 3);
        assert_eq!(triple.len(), 6);
        assert_eq!(
            triple[0],
            Event::Button {
                button: MouseButton::Right,
                down: true
            }
        );
        assert_eq!(
            triple[5],
            Event::Button {
                button: MouseButton::Right,
                down: false
            }
        );
    }

    #[test]
    fn scroll_directions_follow_the_tool_contract() {
        // positive dy scrolls down, which is a negative wheel delta on Windows
        assert_eq!(scroll(0, 3), vec![Event::WheelVertical(-360)]);
        assert_eq!(scroll(0, -1), vec![Event::WheelVertical(120)]);
        assert_eq!(scroll(2, 0), vec![Event::WheelHorizontal(240)]);
        assert_eq!(scroll(1, 1).len(), 2);
        assert!(scroll(0, 0).is_empty());
    }

    #[test]
    fn modifiers_wrap_the_key_and_release_in_reverse() {
        let events = key(&combo("ctrl+shift+t")).unwrap();
        assert_eq!(
            vks(&events),
            vec![
                (0x11, true),
                (0x10, true),
                (0x54, true),
                (0x54, false),
                (0x10, false),
                (0x11, false)
            ]
        );
    }

    #[test]
    fn key_codes() {
        let one = |s: &str| vks(&key(&combo(s)).unwrap())[0].0;
        assert_eq!(one("a"), 0x41);
        assert_eq!(one("z"), 0x5A);
        assert_eq!(one("0"), 0x30);
        assert_eq!(one("9"), 0x39);
        assert_eq!(one("f1"), 0x70);
        assert_eq!(one("f12"), 0x7B);
        assert_eq!(one("f24"), 0x87);
        assert_eq!(one("enter"), 0x0D);
        assert_eq!(one("esc"), 0x1B);
        assert_eq!(one("meta"), 0x5B);
        assert_eq!(one("ctrl+,"), 0x11);
    }

    #[test]
    fn navigation_keys_are_extended() {
        for name in ["left", "delete", "home", "pageup", "insert"] {
            let events = key(&combo(name)).unwrap();
            assert!(
                matches!(events[0], Event::Key { extended: true, .. }),
                "{name}"
            );
        }
        assert!(matches!(
            key(&combo("enter")).unwrap()[0],
            Event::Key {
                extended: false,
                ..
            }
        ));
    }

    #[test]
    fn symbols_that_are_not_keys_are_rejected() {
        let err = key(&combo("!")).unwrap_err();
        assert!(err.contains("shift"), "{err}");
        assert!(key(&combo("shift+1")).is_ok());
    }

    #[test]
    fn text_becomes_unicode_events() {
        assert_eq!(
            text("hi"),
            vec![
                Event::Unicode {
                    unit: 'h' as u16,
                    down: true
                },
                Event::Unicode {
                    unit: 'h' as u16,
                    down: false
                },
                Event::Unicode {
                    unit: 'i' as u16,
                    down: true
                },
                Event::Unicode {
                    unit: 'i' as u16,
                    down: false
                },
            ]
        );
    }

    #[test]
    fn characters_outside_the_bmp_use_surrogate_pairs() {
        let events = text("😀");
        let units: Vec<u16> = events
            .iter()
            .filter_map(|e| match e {
                Event::Unicode { unit, down: true } => Some(*unit),
                _ => None,
            })
            .collect();
        assert_eq!(units, vec![0xD83D, 0xDE00]);
    }

    #[test]
    fn line_breaks_and_tabs_are_keys() {
        assert_eq!(vks(&text("a\nb")[2..4]), vec![(0x0D, true), (0x0D, false)]);
        assert_eq!(vks(&text("\t")), vec![(0x09, true), (0x09, false)]);
        // \r\n is one Enter, a lone \r is one too
        assert_eq!(text("\r\n").len(), 2);
        assert_eq!(text("\r").len(), 2);
    }

    #[test]
    fn a_window_that_takes_its_input_through_tsf_only_has_no_readable_ime_state() {
        assert!(ime_unreadable("RichEditD2DPT"));
        assert!(ime_unreadable("Windows.UI.Input.InputSite.WindowClass"));
        // classic windows are asked: edit controls, a WinForms text box, the Notepad frame itself
        assert!(!ime_unreadable("Edit"));
        assert!(!ime_unreadable("WindowsForms10.EDIT.app.0.141b42a_r6_ad1"));
        assert!(!ime_unreadable("Notepad"));
        assert!(!ime_unreadable(""));
    }
}
