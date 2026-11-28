//! Conversion to USB HID keyboard usage IDs (page 0x07), assuming a **US layout** on the
//! target: usages are physical key positions, so what a key types depends on the layout the
//! target is set to.

use computer_use_core::{Key, KeyCombo, Modifier, NamedKey};

pub const SHIFT: u8 = 0x02;

pub fn modifier_bit(m: Modifier) -> u8 {
    match m {
        Modifier::Ctrl => 0x01,
        Modifier::Shift => 0x02,
        Modifier::Alt => 0x04,
        Modifier::Meta => 0x08,
    }
}

fn named_usage(k: NamedKey) -> u8 {
    match k {
        NamedKey::Enter => 0x28,
        NamedKey::Esc => 0x29,
        NamedKey::Backspace => 0x2A,
        NamedKey::Tab => 0x2B,
        NamedKey::Space => 0x2C,
        NamedKey::CapsLock => 0x39,
        NamedKey::PrintScreen => 0x46,
        NamedKey::ScrollLock => 0x47,
        NamedKey::Pause => 0x48,
        NamedKey::Insert => 0x49,
        NamedKey::Home => 0x4A,
        NamedKey::PageUp => 0x4B,
        NamedKey::Delete => 0x4C,
        NamedKey::End => 0x4D,
        NamedKey::PageDown => 0x4E,
        NamedKey::Right => 0x4F,
        NamedKey::Left => 0x50,
        NamedKey::Down => 0x51,
        NamedKey::Up => 0x52,
        NamedKey::NumLock => 0x53,
        NamedKey::Menu => 0x65,
    }
}

/// The key that has `c` on it, unshifted (US layout).
fn unshifted_usage(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' => 0x04 + (c as u8 - b'a'),
        '1'..='9' => 0x1E + (c as u8 - b'1'),
        '0' => 0x27,
        '-' => 0x2D,
        '=' => 0x2E,
        '[' => 0x2F,
        ']' => 0x30,
        '\\' => 0x31,
        ';' => 0x33,
        '\'' => 0x34,
        '`' => 0x35,
        ',' => 0x36,
        '.' => 0x37,
        '/' => 0x38,
        _ => return None,
    })
}

/// `(modifiers, usage)` that types `c` on a US layout, if it can be typed.
pub fn char_tap(c: char) -> Option<(u8, u8)> {
    if let Some(usage) = unshifted_usage(c) {
        return Some((0, usage));
    }
    let shifted = match c {
        'A'..='Z' => c.to_ascii_lowercase(),
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        '_' => '-',
        '+' => '=',
        '{' => '[',
        '}' => ']',
        '|' => '\\',
        ':' => ';',
        '"' => '\'',
        '~' => '`',
        '<' => ',',
        '>' => '.',
        '?' => '/',
        ' ' => return Some((0, named_usage(NamedKey::Space))),
        '\n' | '\r' => return Some((0, named_usage(NamedKey::Enter))),
        '\t' => return Some((0, named_usage(NamedKey::Tab))),
        _ => return None,
    };
    unshifted_usage(shifted).map(|usage| (SHIFT, usage))
}

/// The taps that type `text`. `\r\n` is a single Enter. The error names the first
/// character that cannot be typed.
pub fn text_taps(text: &str) -> Result<Vec<(u8, u8)>, char> {
    let mut taps = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        taps.push(char_tap(c).ok_or(c)?);
    }
    Ok(taps)
}

/// `(modifiers, usage)` for a key combination; a lone modifier has usage 0.
pub fn combo_tap(combo: &KeyCombo) -> Result<(u8, u8), String> {
    let mut modifiers = combo.modifiers.iter().fold(0, |m, k| m | modifier_bit(*k));
    let usage = match combo.key {
        Key::Char(c) => unshifted_usage(if c == '+' { '=' } else { c }).ok_or_else(|| {
            format!("{c:?} is not a key on its own; use shift+<key> for shifted symbols")
        })?,
        Key::F(n @ 1..=12) => 0x3A + (n - 1),
        Key::F(n) => 0x68 + (n - 13), // F13..F24
        Key::Named(k) => named_usage(k),
        Key::Modifier(m) => {
            modifiers |= modifier_bit(m);
            0
        }
    };
    Ok((modifiers, usage))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn combo(s: &str) -> KeyCombo {
        s.parse().unwrap()
    }

    #[test]
    fn letters_digits_and_named_keys() {
        assert_eq!(combo_tap(&combo("a")).unwrap(), (0, 0x04));
        assert_eq!(combo_tap(&combo("z")).unwrap(), (0, 0x1D));
        assert_eq!(combo_tap(&combo("1")).unwrap(), (0, 0x1E));
        assert_eq!(combo_tap(&combo("0")).unwrap(), (0, 0x27));
        assert_eq!(combo_tap(&combo("enter")).unwrap(), (0, 0x28));
        assert_eq!(combo_tap(&combo("f1")).unwrap(), (0, 0x3A));
        assert_eq!(combo_tap(&combo("f12")).unwrap(), (0, 0x45));
        assert_eq!(combo_tap(&combo("f13")).unwrap(), (0, 0x68));
        assert_eq!(combo_tap(&combo("f24")).unwrap(), (0, 0x73));
        assert_eq!(combo_tap(&combo("delete")).unwrap(), (0, 0x4C));
        assert_eq!(combo_tap(&combo("left")).unwrap(), (0, 0x50));
    }

    #[test]
    fn modifiers_are_a_bit_mask() {
        assert_eq!(combo_tap(&combo("ctrl+c")).unwrap(), (0x01, 0x06));
        assert_eq!(combo_tap(&combo("ctrl+shift+t")).unwrap(), (0x03, 0x17));
        assert_eq!(combo_tap(&combo("ctrl+alt+delete")).unwrap(), (0x05, 0x4C));
        assert_eq!(combo_tap(&combo("meta+d")).unwrap(), (0x08, 0x07));
        assert_eq!(combo_tap(&combo("ctrl+shift+alt+meta+a")).unwrap().0, 0x0F);
    }

    #[test]
    fn a_lone_modifier_taps_the_modifier_alone() {
        assert_eq!(combo_tap(&combo("meta")).unwrap(), (0x08, 0));
        assert_eq!(combo_tap(&combo("ctrl+shift")).unwrap(), (0x03, 0));
    }

    #[test]
    fn symbols_that_are_not_keys_are_rejected() {
        assert!(combo_tap(&combo("!")).unwrap_err().contains("shift"));
        assert_eq!(combo_tap(&combo("shift+1")).unwrap(), (0x02, 0x1E));
        assert_eq!(combo_tap(&combo("ctrl+plus")).unwrap(), (0x01, 0x2E));
    }

    #[test]
    fn typing_letters_and_case() {
        assert_eq!(char_tap('a'), Some((0, 0x04)));
        assert_eq!(char_tap('A'), Some((SHIFT, 0x04)));
        assert_eq!(char_tap('z'), Some((0, 0x1D)));
        assert_eq!(char_tap('Z'), Some((SHIFT, 0x1D)));
    }

    #[test]
    fn typing_digits_and_symbols_on_a_us_layout() {
        assert_eq!(char_tap('1'), Some((0, 0x1E)));
        assert_eq!(char_tap('!'), Some((SHIFT, 0x1E)));
        assert_eq!(char_tap('@'), Some((SHIFT, 0x1F)));
        assert_eq!(char_tap(')'), Some((SHIFT, 0x27)));
        assert_eq!(char_tap('_'), Some((SHIFT, 0x2D)));
        assert_eq!(char_tap('"'), Some((SHIFT, 0x34)));
        assert_eq!(char_tap('?'), Some((SHIFT, 0x38)));
        assert_eq!(char_tap(' '), Some((0, 0x2C)));
        assert_eq!(char_tap('\n'), Some((0, 0x28)));
        assert_eq!(char_tap('\t'), Some((0, 0x2B)));
    }

    #[test]
    fn every_printable_ascii_character_can_be_typed() {
        for c in ' '..='~' {
            assert!(char_tap(c).is_some(), "{c:?}");
        }
        // and distinct characters give distinct taps
        let mut seen = std::collections::HashSet::new();
        for c in ' '..='~' {
            assert!(seen.insert(char_tap(c).unwrap()), "{c:?} collides");
        }
    }

    #[test]
    fn characters_outside_ascii_are_reported() {
        assert_eq!(text_taps("héllo"), Err('é'));
        assert_eq!(text_taps("日本語"), Err('日'));
        assert_eq!(text_taps("ok\u{7f}"), Err('\u{7f}'));
    }

    #[test]
    fn line_breaks() {
        assert_eq!(text_taps("a\r\nb").unwrap().len(), 3);
        assert_eq!(text_taps("a\rb").unwrap().len(), 3);
        assert_eq!(text_taps("a\nb").unwrap()[1], (0, 0x28));
    }
}
