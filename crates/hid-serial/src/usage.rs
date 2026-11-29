//! Conversion to USB HID keyboard usage IDs (page 0x07). A usage is a physical key position,
//! so what a key types depends on the layout the target is set to: [`Layout`] says which
//! one to assume (US or JIS).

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
        // The Japanese keyboard's own keys. 半角/全角 shares the usage of the grave accent key (0x35),
        // the others are the International keys 2, 4 and 5.
        NamedKey::ZenkakuHankaku => 0x35,
        NamedKey::KatakanaHiragana => 0x88,
        NamedKey::Henkan => 0x8A,
        NamedKey::Muhenkan => 0x8B,
        // 英数 is the Caps Lock key on a Japanese keyboard: the same usage.
        NamedKey::Eisu => 0x39,
    }
}

/// The keyboard layout the target machine is set to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    /// US (ANSI) layout.
    #[default]
    Us,
    /// Japanese (JIS) layout.
    Jis,
}

/// The JIS key to the right of the `^` key, labelled `¥` (International3).
const JIS_YEN: u8 = 0x89;
/// The JIS key to the left of the right Shift, labelled `\ _` (International1).
const JIS_BACKSLASH_UNDERSCORE: u8 = 0x87;

/// The key that has `c` on it, unshifted.
fn unshifted_usage(layout: Layout, c: char) -> Option<u8> {
    match c {
        'a'..='z' => return Some(0x04 + (c as u8 - b'a')),
        '1'..='9' => return Some(0x1E + (c as u8 - b'1')),
        '0' => return Some(0x27),
        _ => {}
    }
    Some(match layout {
        Layout::Us => match c {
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
        },
        // On a JIS keyboard the symbol keys sit in different places: `^`, `@`, `[`, `]`,
        // `;`, `:` and `¥` all have their own keys, and `=`, `+`, `*` need Shift.
        Layout::Jis => match c {
            '-' => 0x2D,
            '^' => 0x2E,
            '@' => 0x2F,
            '[' => 0x30,
            ']' => 0x32,
            ';' => 0x33,
            ':' => 0x34,
            ',' => 0x36,
            '.' => 0x37,
            '/' => 0x38,
            // The ¥ key types a backslash (0x5C), which a JIS font draws as ¥.
            '\\' => JIS_YEN,
            _ => return None,
        },
    })
}

/// The character on the same key without Shift, for a character typed with Shift.
fn shifted_base(layout: Layout, c: char) -> Option<char> {
    if c.is_ascii_uppercase() {
        return Some(c.to_ascii_lowercase());
    }
    Some(match layout {
        Layout::Us => match c {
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
            _ => return None,
        },
        Layout::Jis => match c {
            '!' => '1',
            '"' => '2',
            '#' => '3',
            '$' => '4',
            '%' => '5',
            '&' => '6',
            '\'' => '7',
            '(' => '8',
            ')' => '9',
            '=' => '-',
            '~' => '^',
            '|' => '\\',
            '`' => '@',
            '{' => '[',
            '}' => ']',
            '+' => ';',
            '*' => ':',
            '<' => ',',
            '>' => '.',
            '?' => '/',
            _ => return None,
        },
    })
}

/// `(modifiers, usage)` that types `c` on the given layout, if it can be typed.
pub fn char_tap(layout: Layout, c: char) -> Option<(u8, u8)> {
    if let Some(usage) = unshifted_usage(layout, c) {
        return Some((0, usage));
    }
    match c {
        ' ' => return Some((0, named_usage(NamedKey::Space))),
        '\n' | '\r' => return Some((0, named_usage(NamedKey::Enter))),
        '\t' => return Some((0, named_usage(NamedKey::Tab))),
        // On JIS the underscore has a key of its own, which is not the key of any character
        // typed without Shift.
        '_' if layout == Layout::Jis => return Some((SHIFT, JIS_BACKSLASH_UNDERSCORE)),
        _ => {}
    }
    let base = shifted_base(layout, c)?;
    unshifted_usage(layout, base).map(|usage| (SHIFT, usage))
}

/// The taps that type `text`. `\r\n` is a single Enter. The error names the first
/// character that cannot be typed.
pub fn text_taps(layout: Layout, text: &str) -> Result<Vec<(u8, u8)>, char> {
    let mut taps = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        taps.push(char_tap(layout, c).ok_or(c)?);
    }
    Ok(taps)
}

/// `(modifiers, usage)` for a key combination; a lone modifier has usage 0.
///
/// A character names the key that has it *without* Shift, so `ctrl+;` is the `;` key. The
/// `plus` key is the one exception, as it is on the `=` key of a US keyboard but needs Shift
/// on a JIS keyboard, where Shift is added to the modifiers.
pub fn combo_tap(layout: Layout, combo: &KeyCombo) -> Result<(u8, u8), String> {
    let mut modifiers = combo.modifiers.iter().fold(0, |m, k| m | modifier_bit(*k));
    let usage = match combo.key {
        Key::Char('+') if layout == Layout::Jis => {
            modifiers |= SHIFT;
            unshifted_usage(layout, ';').expect("; is a key on JIS")
        }
        Key::Char(c) => {
            unshifted_usage(layout, if c == '+' { '=' } else { c }).ok_or_else(|| {
                format!("{c:?} is not a key on its own; use shift+<key> for shifted symbols")
            })?
        }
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
        assert_eq!(combo_tap(Layout::Us, &combo("a")).unwrap(), (0, 0x04));
        assert_eq!(combo_tap(Layout::Us, &combo("z")).unwrap(), (0, 0x1D));
        assert_eq!(combo_tap(Layout::Us, &combo("1")).unwrap(), (0, 0x1E));
        assert_eq!(combo_tap(Layout::Us, &combo("0")).unwrap(), (0, 0x27));
        assert_eq!(combo_tap(Layout::Us, &combo("enter")).unwrap(), (0, 0x28));
        assert_eq!(combo_tap(Layout::Us, &combo("f1")).unwrap(), (0, 0x3A));
        assert_eq!(combo_tap(Layout::Us, &combo("f12")).unwrap(), (0, 0x45));
        assert_eq!(combo_tap(Layout::Us, &combo("f13")).unwrap(), (0, 0x68));
        assert_eq!(combo_tap(Layout::Us, &combo("f24")).unwrap(), (0, 0x73));
        assert_eq!(combo_tap(Layout::Us, &combo("delete")).unwrap(), (0, 0x4C));
        assert_eq!(combo_tap(Layout::Us, &combo("left")).unwrap(), (0, 0x50));
    }

    #[test]
    fn modifiers_are_a_bit_mask() {
        assert_eq!(
            combo_tap(Layout::Us, &combo("ctrl+c")).unwrap(),
            (0x01, 0x06)
        );
        assert_eq!(
            combo_tap(Layout::Us, &combo("ctrl+shift+t")).unwrap(),
            (0x03, 0x17)
        );
        assert_eq!(
            combo_tap(Layout::Us, &combo("ctrl+alt+delete")).unwrap(),
            (0x05, 0x4C)
        );
        assert_eq!(
            combo_tap(Layout::Us, &combo("meta+d")).unwrap(),
            (0x08, 0x07)
        );
        assert_eq!(
            combo_tap(Layout::Us, &combo("ctrl+shift+alt+meta+a"))
                .unwrap()
                .0,
            0x0F
        );
    }

    #[test]
    fn a_lone_modifier_taps_the_modifier_alone() {
        assert_eq!(combo_tap(Layout::Us, &combo("meta")).unwrap(), (0x08, 0));
        assert_eq!(
            combo_tap(Layout::Us, &combo("ctrl+shift")).unwrap(),
            (0x03, 0)
        );
    }

    #[test]
    fn symbols_that_are_not_keys_are_rejected() {
        assert!(combo_tap(Layout::Us, &combo("!"))
            .unwrap_err()
            .contains("shift"));
        assert_eq!(
            combo_tap(Layout::Us, &combo("shift+1")).unwrap(),
            (0x02, 0x1E)
        );
        assert_eq!(
            combo_tap(Layout::Us, &combo("ctrl+plus")).unwrap(),
            (0x01, 0x2E)
        );
    }

    #[test]
    fn typing_letters_and_case() {
        assert_eq!(char_tap(Layout::Us, 'a'), Some((0, 0x04)));
        assert_eq!(char_tap(Layout::Us, 'A'), Some((SHIFT, 0x04)));
        assert_eq!(char_tap(Layout::Us, 'z'), Some((0, 0x1D)));
        assert_eq!(char_tap(Layout::Us, 'Z'), Some((SHIFT, 0x1D)));
    }

    #[test]
    fn typing_digits_and_symbols_on_a_us_layout() {
        assert_eq!(char_tap(Layout::Us, '1'), Some((0, 0x1E)));
        assert_eq!(char_tap(Layout::Us, '!'), Some((SHIFT, 0x1E)));
        assert_eq!(char_tap(Layout::Us, '@'), Some((SHIFT, 0x1F)));
        assert_eq!(char_tap(Layout::Us, ')'), Some((SHIFT, 0x27)));
        assert_eq!(char_tap(Layout::Us, '_'), Some((SHIFT, 0x2D)));
        assert_eq!(char_tap(Layout::Us, '"'), Some((SHIFT, 0x34)));
        assert_eq!(char_tap(Layout::Us, '?'), Some((SHIFT, 0x38)));
        assert_eq!(char_tap(Layout::Us, ' '), Some((0, 0x2C)));
        assert_eq!(char_tap(Layout::Us, '\n'), Some((0, 0x28)));
        assert_eq!(char_tap(Layout::Us, '\t'), Some((0, 0x2B)));
    }

    #[test]
    fn every_printable_ascii_character_can_be_typed() {
        for c in ' '..='~' {
            assert!(char_tap(Layout::Us, c).is_some(), "{c:?}");
        }
        // and distinct characters give distinct taps
        let mut seen = std::collections::HashSet::new();
        for c in ' '..='~' {
            assert!(
                seen.insert(char_tap(Layout::Us, c).unwrap()),
                "{c:?} collides"
            );
        }
    }

    #[test]
    fn characters_outside_ascii_are_reported() {
        assert_eq!(text_taps(Layout::Us, "héllo"), Err('é'));
        assert_eq!(text_taps(Layout::Us, "日本語"), Err('日'));
        assert_eq!(text_taps(Layout::Us, "ok\u{7f}"), Err('\u{7f}'));
    }

    #[test]
    fn line_breaks() {
        assert_eq!(text_taps(Layout::Us, "a\r\nb").unwrap().len(), 3);
        assert_eq!(text_taps(Layout::Us, "a\rb").unwrap().len(), 3);
        assert_eq!(text_taps(Layout::Us, "a\nb").unwrap()[1], (0, 0x28));
    }

    // ---- JIS layout ------------------------------------------------------------------

    const J: Layout = Layout::Jis;

    #[test]
    fn jis_symbols_sit_on_different_keys_than_on_a_us_keyboard() {
        // unshifted: keys that exist on a JIS keyboard but not at this place on a US one
        assert_eq!(char_tap(J, '^'), Some((0, 0x2E)));
        assert_eq!(char_tap(J, '@'), Some((0, 0x2F)));
        assert_eq!(char_tap(J, '['), Some((0, 0x30)));
        assert_eq!(char_tap(J, ']'), Some((0, 0x32)), "the Non-US # position");
        assert_eq!(char_tap(J, ':'), Some((0, 0x34)));
        assert_eq!(char_tap(J, ';'), Some((0, 0x33)));
        assert_eq!(char_tap(J, '\\'), Some((0, 0x89)), "the Yen key");
    }

    #[test]
    fn jis_shifted_symbols() {
        assert_eq!(char_tap(J, '"'), Some((SHIFT, 0x1F)), "Shift+2");
        assert_eq!(char_tap(J, '&'), Some((SHIFT, 0x23)), "Shift+6");
        assert_eq!(char_tap(J, '\''), Some((SHIFT, 0x24)), "Shift+7");
        assert_eq!(char_tap(J, '('), Some((SHIFT, 0x25)), "Shift+8");
        assert_eq!(char_tap(J, ')'), Some((SHIFT, 0x26)), "Shift+9");
        assert_eq!(char_tap(J, '='), Some((SHIFT, 0x2D)), "Shift+-");
        assert_eq!(char_tap(J, '~'), Some((SHIFT, 0x2E)), "Shift+^");
        assert_eq!(char_tap(J, '|'), Some((SHIFT, 0x89)), "Shift+Yen");
        assert_eq!(char_tap(J, '`'), Some((SHIFT, 0x2F)), "Shift+@");
        assert_eq!(char_tap(J, '{'), Some((SHIFT, 0x30)));
        assert_eq!(char_tap(J, '}'), Some((SHIFT, 0x32)));
        assert_eq!(char_tap(J, '+'), Some((SHIFT, 0x33)), "Shift+;");
        assert_eq!(char_tap(J, '*'), Some((SHIFT, 0x34)), "Shift+:");
        assert_eq!(char_tap(J, '_'), Some((SHIFT, 0x87)), "its own key");
    }

    #[test]
    fn the_same_character_needs_different_keys_on_the_two_layouts() {
        // the ones that differ are exactly the ones a wrong layout setting would get wrong
        for c in [
            '"', '\'', '&', '(', ')', '=', '@', '^', '*', '+', ':', '`', '~', '_', '\\', '|', '[',
            ']', '{', '}',
        ] {
            assert_ne!(char_tap(Layout::Us, c), char_tap(J, c), "{c:?}");
        }
        // and these are the same on both
        for c in [
            'a', 'Z', '0', '9', '1', '!', '#', '$', '%', '-', ';', ',', '.', '/', '<', '>', '?',
            ' ',
        ] {
            assert_eq!(char_tap(Layout::Us, c), char_tap(J, c), "{c:?}");
        }
    }

    #[test]
    fn every_printable_ascii_character_can_be_typed_on_jis_and_no_two_collide() {
        let mut seen = std::collections::HashMap::new();
        for c in ' '..='~' {
            let tap = char_tap(J, c).unwrap_or_else(|| panic!("{c:?} cannot be typed on JIS"));
            if let Some(other) = seen.insert(tap, c) {
                panic!("{c:?} and {other:?} would type the same key {tap:?}");
            }
        }
    }

    #[test]
    fn jis_keys_in_a_combination_name_the_unshifted_key() {
        assert_eq!(combo_tap(J, &combo("ctrl+;")).unwrap(), (0x01, 0x33));
        assert_eq!(combo_tap(J, &combo("ctrl+@")).unwrap(), (0x01, 0x2F));
        assert_eq!(combo_tap(J, &combo("ctrl+[")).unwrap(), (0x01, 0x30));
        // `=` is a shifted symbol on JIS, so it is not a key on its own there
        assert!(combo_tap(J, &combo("ctrl+="))
            .unwrap_err()
            .contains("shift"));
        assert_eq!(
            combo_tap(Layout::Us, &combo("ctrl+=")).unwrap(),
            (0x01, 0x2E)
        );
    }

    #[test]
    fn the_plus_key_adds_shift_on_jis() {
        assert_eq!(
            combo_tap(Layout::Us, &combo("ctrl+plus")).unwrap(),
            (0x01, 0x2E)
        );
        assert_eq!(
            combo_tap(J, &combo("ctrl+plus")).unwrap(),
            (0x01 | SHIFT, 0x33)
        );
        assert_eq!(combo_tap(J, &combo("plus")).unwrap(), (SHIFT, 0x33));
    }

    #[test]
    fn keys_that_do_not_depend_on_the_layout_are_the_same() {
        for k in [
            "enter", "esc", "tab", "space", "f1", "f12", "f24", "left", "delete", "a", "z", "5",
            "ctrl+c",
        ] {
            assert_eq!(
                combo_tap(Layout::Us, &combo(k)).unwrap(),
                combo_tap(J, &combo(k)).unwrap(),
                "{k}"
            );
        }
    }

    #[test]
    fn typing_text_on_jis() {
        // "a@b" needs the @ key, not Shift+2
        assert_eq!(
            text_taps(J, "a@b").unwrap(),
            vec![(0, 0x04), (0, 0x2F), (0, 0x05)]
        );
        assert_eq!(
            text_taps(Layout::Us, "a@b").unwrap(),
            vec![(0, 0x04), (SHIFT, 0x1F), (0, 0x05)]
        );
        assert_eq!(text_taps(J, "日本"), Err('日'));
    }

    #[test]
    fn the_japanese_keys_have_their_own_usages() {
        assert_eq!(named_usage(NamedKey::ZenkakuHankaku), 0x35);
        assert_eq!(named_usage(NamedKey::KatakanaHiragana), 0x88);
        assert_eq!(named_usage(NamedKey::Henkan), 0x8A);
        assert_eq!(named_usage(NamedKey::Muhenkan), 0x8B);
        assert_eq!(named_usage(NamedKey::Eisu), named_usage(NamedKey::CapsLock));
    }

    #[test]
    fn the_default_layout_is_us() {
        assert_eq!(Layout::default(), Layout::Us);
    }
}
