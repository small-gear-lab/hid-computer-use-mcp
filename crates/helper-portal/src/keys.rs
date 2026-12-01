//! Linux key codes for the RemoteDesktop portal. Free of D-Bus, so it is tested.
//!
//! `NotifyKeyboardKeycode` takes evdev codes (`KEY_*` of `linux/input-event-codes.h`), which are
//! physical positions of a US keyboard; the compositor maps them through the session's layout.
//! `NotifyKeyboardKeysym` takes X keysyms and is used for typing text, so any character works.

use computer_use_core::{Key, KeyCombo, Modifier, NamedKey};

pub const BTN_LEFT: i32 = 0x110;
pub const BTN_RIGHT: i32 = 0x111;
pub const BTN_MIDDLE: i32 = 0x112;

pub fn modifier_code(m: Modifier) -> u32 {
    match m {
        Modifier::Ctrl => 29,
        Modifier::Shift => 42,
        Modifier::Alt => 56,
        Modifier::Meta => 125,
    }
}

fn named_code(k: NamedKey) -> u32 {
    match k {
        NamedKey::Enter => 28,
        NamedKey::Esc => 1,
        NamedKey::Tab => 15,
        NamedKey::Space => 57,
        NamedKey::Backspace => 14,
        NamedKey::Delete => 111,
        NamedKey::Insert => 110,
        NamedKey::Home => 102,
        NamedKey::End => 107,
        NamedKey::PageUp => 104,
        NamedKey::PageDown => 109,
        NamedKey::Up => 103,
        NamedKey::Down => 108,
        NamedKey::Left => 105,
        NamedKey::Right => 106,
        NamedKey::CapsLock => 58,
        NamedKey::NumLock => 69,
        NamedKey::ScrollLock => 70,
        NamedKey::PrintScreen => 99,
        NamedKey::Pause => 119,
        NamedKey::Menu => 127,
        // 半角/全角 is the grave key's position: USB usage 0x35 reaches Linux as KEY_GRAVE (41), and the
        // Japanese XKB layout makes that Zenkaku_Hankaku (KEY_ZENKAKUHANKAKU, 85, is another key).
        NamedKey::ZenkakuHankaku => 41,
        NamedKey::Henkan => 92,           // KEY_HENKAN
        NamedKey::Muhenkan => 94,         // KEY_MUHENKAN
        NamedKey::KatakanaHiragana => 93, // KEY_KATAKANAHIRAGANA
        NamedKey::Eisu => 58,             // KEY_CAPSLOCK (the 英数 key is in its place)
    }
}

fn char_code(c: char) -> Option<u32> {
    let c = c.to_ascii_lowercase();
    Some(match c {
        '1'..='9' => 2 + (c as u32 - '1' as u32),
        '0' => 11,
        '-' => 12,
        '=' => 13,
        'q' => 16,
        'w' => 17,
        'e' => 18,
        'r' => 19,
        't' => 20,
        'y' => 21,
        'u' => 22,
        'i' => 23,
        'o' => 24,
        'p' => 25,
        '[' => 26,
        ']' => 27,
        'a' => 30,
        's' => 31,
        'd' => 32,
        'f' => 33,
        'g' => 34,
        'h' => 35,
        'j' => 36,
        'k' => 37,
        'l' => 38,
        ';' => 39,
        '\'' => 40,
        '`' => 41,
        '\\' => 43,
        'z' => 44,
        'x' => 45,
        'c' => 46,
        'v' => 47,
        'b' => 48,
        'n' => 49,
        'm' => 50,
        ',' => 51,
        '.' => 52,
        '/' => 53,
        ' ' => 57,
        _ => return None,
    })
}

fn function_code(n: u8) -> Option<u32> {
    match n {
        1..=10 => Some(58 + n as u32),
        11 => Some(87),
        12 => Some(88),
        13..=24 => Some(183 + (n as u32 - 13)),
        _ => None,
    }
}

/// The evdev code of a key, if this backend can press it.
pub fn key_code(key: &Key) -> Option<u32> {
    match key {
        Key::Char(c) => char_code(*c),
        Key::F(n) => function_code(*n),
        Key::Named(k) => Some(named_code(*k)),
        Key::Modifier(m) => Some(modifier_code(*m)),
    }
}

/// The presses and releases of a combination, in order: the modifiers down, the key down and up,
/// the modifiers up in reverse. `true` is a press.
pub fn combo_events(combo: &KeyCombo) -> Result<Vec<(u32, bool)>, String> {
    let key = key_code(&combo.key)
        .ok_or_else(|| format!("the key {} cannot be pressed through the portal", combo.key))?;
    let mut events = Vec::new();
    for m in &combo.modifiers {
        events.push((modifier_code(*m), true));
    }
    events.push((key, true));
    events.push((key, false));
    for m in combo.modifiers.iter().rev() {
        events.push((modifier_code(*m), false));
    }
    Ok(events)
}

/// The X keysym that types `c`: Latin-1 characters are their own code, Enter and Tab are the
/// function keys, anything else is the Unicode keysym (`0x01000000 + code point`).
pub fn keysym(c: char) -> u32 {
    match c {
        '\n' | '\r' => 0xff0d,
        '\t' => 0xff09,
        c if (0x20..=0x7e).contains(&(c as u32)) || (0xa0..=0xff).contains(&(c as u32)) => c as u32,
        c => 0x0100_0000 + c as u32,
    }
}

/// The first character of `text` that the portal cannot be trusted to type, if any. GNOME's remote input takes a
/// keysym and drops it when no key of the current keyboard layout types it, and says nothing: measured with a
/// Japanese layout, `é`, `ñ`, half-width katakana and `あいう日本語` were all lost while the call answered ok and
/// printable ASCII, Enter and Tab arrived. Only those are typed.
pub fn untypeable(text: &str) -> Option<char> {
    text.chars()
        .find(|c| !(matches!(c, '\n' | '\r' | '\t') || (0x20..=0x7e).contains(&(*c as u32))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_printable_ascii_enter_and_tab_are_typed() {
        assert_eq!(untypeable("Hello, world! 0123 ~{}\n\t"), None);
        assert_eq!(untypeable(""), None);
        // measured to be lost silently
        for c in ['é', 'ñ', 'ｱ', 'あ', '日', '€', '\u{7f}', '\u{1b}'] {
            assert_eq!(untypeable(&format!("ab{c}cd")), Some(c), "{c:?}");
        }
        // the first one is reported
        assert_eq!(untypeable("aあい"), Some('あ'));
    }

    fn combo(s: &str) -> KeyCombo {
        s.parse().unwrap()
    }

    #[test]
    fn a_shortcut_presses_modifiers_first_and_releases_them_last_in_reverse() {
        let events = combo_events(&combo("ctrl+shift+t")).unwrap();
        assert_eq!(
            events,
            [
                (29, true),
                (42, true),
                (20, true),
                (20, false),
                (42, false),
                (29, false)
            ]
        );
    }

    #[test]
    fn well_known_codes() {
        assert_eq!(key_code(&combo("enter").key), Some(28));
        assert_eq!(key_code(&combo("esc").key), Some(1));
        assert_eq!(key_code(&combo("a").key), Some(30));
        assert_eq!(key_code(&combo("1").key), Some(2));
        assert_eq!(key_code(&combo("0").key), Some(11));
        assert_eq!(key_code(&combo("f1").key), Some(59));
        assert_eq!(key_code(&combo("f10").key), Some(68));
        assert_eq!(key_code(&combo("f11").key), Some(87));
        assert_eq!(key_code(&combo("f12").key), Some(88));
        assert_eq!(key_code(&combo("left").key), Some(105));
        assert_eq!(key_code(&combo("meta").key), Some(125));
    }

    #[test]
    fn digits_and_letters_follow_the_us_rows() {
        for (i, c) in "1234567890".chars().enumerate() {
            assert_eq!(char_code(c), Some(2 + i as u32), "{c}");
        }
        for (row, start) in [("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)] {
            for (i, c) in row.chars().enumerate() {
                assert_eq!(char_code(c), Some(start + i as u32), "{c}");
            }
        }
    }

    #[test]
    fn a_key_with_no_code_is_an_error() {
        let weird = KeyCombo {
            modifiers: vec![],
            key: Key::Char('é'),
        };
        assert!(combo_events(&weird)
            .unwrap_err()
            .contains("cannot be pressed"));
        assert_eq!(function_code(25), None);
    }

    #[test]
    fn text_uses_keysyms() {
        assert_eq!(keysym('a'), 0x61);
        assert_eq!(keysym('A'), 0x41);
        assert_eq!(keysym('é'), 0xe9);
        assert_eq!(keysym('\n'), 0xff0d);
        assert_eq!(keysym('\t'), 0xff09);
        assert_eq!(keysym('日'), 0x0100_0000 + 0x65e5);
        assert_eq!(keysym('😀'), 0x0100_0000 + 0x1f600);
    }
}
