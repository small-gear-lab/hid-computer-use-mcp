//! Key combinations such as `ctrl+shift+t`, the string form of the `key` tool.
//!
//! Grammar: tokens joined by `+`, case-insensitive, spaces around tokens ignored.
//! Every token but the last is a modifier; the last one is the key. A lone
//! modifier (`meta`, `shift`) is allowed and presses just that modifier.
//! A literal `+` key is written `plus`.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Modifier {
    Ctrl,
    Shift,
    Alt,
    /// The Windows / Super / Command key.
    Meta,
}

impl Modifier {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "ctrl" | "control" => Self::Ctrl,
            "shift" => Self::Shift,
            "alt" | "option" => Self::Alt,
            "meta" | "super" | "win" | "windows" | "cmd" | "command" => Self::Meta,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Ctrl => "ctrl",
            Self::Shift => "shift",
            Self::Alt => "alt",
            Self::Meta => "meta",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NamedKey {
    Enter,
    Esc,
    Tab,
    Space,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
    CapsLock,
    NumLock,
    ScrollLock,
    PrintScreen,
    Pause,
    Menu,
    /// The Japanese keyboard's 半角/全角 key (switches the IME on and off).
    ZenkakuHankaku,
    /// The Japanese keyboard's 変換 key.
    Henkan,
    /// The Japanese keyboard's 無変換 key.
    Muhenkan,
    /// The Japanese keyboard's カタカナ/ひらがな key.
    KatakanaHiragana,
    /// The Japanese keyboard's 英数 key. It sits where Caps Lock is and has the same USB usage; Windows
    /// tells them apart (英数 is `VK_OEM_ATTN`, Shift with it is Caps Lock).
    Eisu,
}

const NAMED_KEYS: &[(&str, NamedKey)] = &[
    ("enter", NamedKey::Enter),
    ("esc", NamedKey::Esc),
    ("tab", NamedKey::Tab),
    ("space", NamedKey::Space),
    ("backspace", NamedKey::Backspace),
    ("delete", NamedKey::Delete),
    ("insert", NamedKey::Insert),
    ("home", NamedKey::Home),
    ("end", NamedKey::End),
    ("pageup", NamedKey::PageUp),
    ("pagedown", NamedKey::PageDown),
    ("up", NamedKey::Up),
    ("down", NamedKey::Down),
    ("left", NamedKey::Left),
    ("right", NamedKey::Right),
    ("capslock", NamedKey::CapsLock),
    ("numlock", NamedKey::NumLock),
    ("scrolllock", NamedKey::ScrollLock),
    ("printscreen", NamedKey::PrintScreen),
    ("pause", NamedKey::Pause),
    ("menu", NamedKey::Menu),
    ("zenkakuhankaku", NamedKey::ZenkakuHankaku),
    ("henkan", NamedKey::Henkan),
    ("muhenkan", NamedKey::Muhenkan),
    ("katakanahiragana", NamedKey::KatakanaHiragana),
    ("eisu", NamedKey::Eisu),
];

const ALIASES: &[(&str, &str)] = &[
    ("return", "enter"),
    ("escape", "esc"),
    ("del", "delete"),
    ("ins", "insert"),
    ("pgup", "pageup"),
    ("pgdn", "pagedown"),
    ("prtsc", "printscreen"),
    ("prtscr", "printscreen"),
    ("caps", "capslock"),
    ("bksp", "backspace"),
    ("zenkaku", "zenkakuhankaku"),
    ("hankaku", "zenkakuhankaku"),
    ("hiragana", "katakanahiragana"),
    ("katakana", "katakanahiragana"),
    ("kana", "katakanahiragana"),
];

impl NamedKey {
    pub fn name(self) -> &'static str {
        NAMED_KEYS
            .iter()
            .find(|(_, k)| *k == self)
            .map(|(n, _)| *n)
            .expect("every key is in the table")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Key {
    /// A printable ASCII character on the main keyboard, lowercase (`a`, `7`, `,`).
    /// It names the key, not the typed text: `shift+a` is the A key with Shift held.
    Char(char),
    /// `f1` to `f24`.
    F(u8),
    Named(NamedKey),
    /// A modifier pressed on its own.
    Modifier(Modifier),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyCombo {
    /// In canonical order (ctrl, shift, alt, meta), without duplicates.
    pub modifiers: Vec<Modifier>,
    pub key: Key,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum KeyParseError {
    #[error("empty key combination")]
    Empty,
    #[error("empty key name in {0:?} (write a literal + as \"plus\")")]
    EmptyToken(String),
    #[error("unknown key {0:?}")]
    UnknownKey(String),
    #[error(
        "{0:?} is not a modifier, and only the last key may be a normal key (got {1:?} after it)"
    )]
    NotAModifier(String, String),
    #[error("modifier {0:?} is given more than once")]
    DuplicateModifier(&'static str),
}

fn parse_key(name: &str) -> Option<Key> {
    let name = ALIASES
        .iter()
        .find(|(alias, _)| *alias == name)
        .map_or(name, |(_, target)| target);
    if let Some(m) = Modifier::parse(name) {
        return Some(Key::Modifier(m));
    }
    if let Some((_, k)) = NAMED_KEYS.iter().find(|(n, _)| *n == name) {
        return Some(Key::Named(*k));
    }
    if name == "plus" {
        return Some(Key::Char('+'));
    }
    if let Some(n) = name
        .strip_prefix('f')
        .and_then(|d| d.parse::<u8>().ok())
        .filter(|n| {
            (1..=24).contains(n) && !name[1..].starts_with('0') && !name[1..].starts_with('+')
        })
    {
        return Some(Key::F(n));
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_graphic() && c != '+' => Some(Key::Char(c)),
        _ => None,
    }
}

impl FromStr for KeyCombo {
    type Err = KeyParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.trim().is_empty() {
            return Err(KeyParseError::Empty);
        }
        let tokens: Vec<String> = s.split('+').map(|t| t.trim().to_lowercase()).collect();
        if tokens.iter().any(|t| t.is_empty()) {
            return Err(KeyParseError::EmptyToken(s.to_string()));
        }
        let (last, head) = tokens.split_last().expect("at least one token");
        let key = parse_key(last).ok_or_else(|| KeyParseError::UnknownKey(last.clone()))?;

        let mut modifiers = Vec::new();
        for token in head {
            let m = Modifier::parse(token).ok_or_else(|| match parse_key(token) {
                Some(_) => KeyParseError::NotAModifier(token.clone(), last.clone()),
                None => KeyParseError::UnknownKey(token.clone()),
            })?;
            if modifiers.contains(&m) {
                return Err(KeyParseError::DuplicateModifier(m.name()));
            }
            modifiers.push(m);
        }
        modifiers.sort();
        if let Key::Modifier(m) = key {
            if modifiers.contains(&m) {
                return Err(KeyParseError::DuplicateModifier(m.name()));
            }
        }
        Ok(KeyCombo { modifiers, key })
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Char('+') => f.write_str("plus"),
            Key::Char(c) => write!(f, "{c}"),
            Key::F(n) => write!(f, "f{n}"),
            Key::Named(k) => f.write_str(k.name()),
            Key::Modifier(m) => f.write_str(m.name()),
        }
    }
}

/// The canonical form, which parses back to the same combination.
impl fmt::Display for KeyCombo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for m in &self.modifiers {
            write!(f, "{}+", m.name())?;
        }
        write!(f, "{}", self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> KeyCombo {
        s.parse().unwrap_or_else(|e| panic!("{s:?}: {e}"))
    }

    #[test]
    fn simple_and_modified_keys() {
        assert_eq!(
            parse("ctrl+c"),
            KeyCombo {
                modifiers: vec![Modifier::Ctrl],
                key: Key::Char('c')
            }
        );
        assert_eq!(parse("enter").key, Key::Named(NamedKey::Enter));
        assert_eq!(parse("F5").key, Key::F(5));
        assert_eq!(parse("f24").key, Key::F(24));
    }

    #[test]
    fn case_spaces_and_modifier_order_do_not_matter() {
        assert_eq!(parse("Ctrl + Shift + T"), parse("shift+ctrl+t"));
        assert_eq!(parse("shift+ctrl+t").to_string(), "ctrl+shift+t");
    }

    #[test]
    fn aliases() {
        assert_eq!(parse("control+return"), parse("ctrl+enter"));
        assert_eq!(parse("win+d"), parse("meta+d"));
        assert_eq!(parse("super+d"), parse("cmd+d"));
        assert_eq!(parse("option+tab"), parse("alt+tab"));
        assert_eq!(parse("escape"), parse("esc"));
        assert_eq!(parse("pgdn"), parse("pagedown"));
        assert_eq!(parse("del"), parse("delete"));
    }

    #[test]
    fn the_japanese_keyboard_keys() {
        assert_eq!(
            parse("zenkakuhankaku").key,
            Key::Named(NamedKey::ZenkakuHankaku)
        );
        assert_eq!(parse("zenkaku"), parse("zenkakuhankaku"));
        assert_eq!(parse("hankaku"), parse("zenkakuhankaku"));
        assert_eq!(parse("henkan").key, Key::Named(NamedKey::Henkan));
        assert_eq!(parse("muhenkan").key, Key::Named(NamedKey::Muhenkan));
        assert_eq!(parse("hiragana"), parse("katakanahiragana"));
        assert_eq!(parse("kana"), parse("katakanahiragana"));
        // 英数 is a key of its own (the same place as Caps Lock, but Windows tells them apart).
        assert_eq!(parse("eisu").key, Key::Named(NamedKey::Eisu));
        assert_ne!(parse("eisu"), parse("capslock"));
        // And they come back under their canonical names.
        assert_eq!(parse("hankaku").to_string(), "zenkakuhankaku");
        assert_eq!(parse("shift+henkan").to_string(), "shift+henkan");
    }

    #[test]
    fn punctuation_and_the_plus_key() {
        assert_eq!(parse("ctrl+,").key, Key::Char(','));
        assert_eq!(parse("ctrl+-").key, Key::Char('-'));
        assert_eq!(parse("ctrl+plus").key, Key::Char('+'));
        assert_eq!(parse("ctrl+plus").to_string(), "ctrl+plus");
    }

    #[test]
    fn a_lone_modifier_is_a_key() {
        let c = parse("meta");
        assert!(c.modifiers.is_empty());
        assert_eq!(c.key, Key::Modifier(Modifier::Meta));
        assert_eq!(parse("ctrl+shift").key, Key::Modifier(Modifier::Shift));
    }

    #[test]
    fn display_round_trips() {
        for s in [
            "a",
            "ctrl+c",
            "ctrl+alt+delete",
            "shift+meta+s",
            "f12",
            "alt+f4",
            "ctrl+plus",
            "shift",
            "pageup",
            "ctrl+shift+alt+meta+space",
        ] {
            assert_eq!(parse(s).to_string(), s);
            assert_eq!(parse(&parse(s).to_string()), parse(s));
        }
    }

    #[test]
    fn invalid_input_is_reported() {
        let err = |s: &str| s.parse::<KeyCombo>().unwrap_err();
        assert_eq!(err(""), KeyParseError::Empty);
        assert_eq!(err("   "), KeyParseError::Empty);
        assert!(matches!(err("ctrl+"), KeyParseError::EmptyToken(_)));
        assert!(matches!(err("+c"), KeyParseError::EmptyToken(_)));
        assert!(matches!(err("ctrl++c"), KeyParseError::EmptyToken(_)));
        assert!(matches!(err("ctrl+banana"), KeyParseError::UnknownKey(k) if k == "banana"));
        assert!(matches!(err("banana+c"), KeyParseError::UnknownKey(k) if k == "banana"));
        assert!(matches!(err("f0"), KeyParseError::UnknownKey(_)));
        assert!(matches!(err("f25"), KeyParseError::UnknownKey(_)));
        assert!(matches!(err("f01"), KeyParseError::UnknownKey(_)));
        assert!(matches!(err("é"), KeyParseError::UnknownKey(_)));
        assert!(matches!(err("a+b"), KeyParseError::NotAModifier(a, b) if a == "a" && b == "b"));
        assert!(matches!(err("enter+c"), KeyParseError::NotAModifier(..)));
        assert_eq!(err("ctrl+ctrl+c"), KeyParseError::DuplicateModifier("ctrl"));
        assert_eq!(
            err("ctrl+control+c"),
            KeyParseError::DuplicateModifier("ctrl")
        );
        assert_eq!(
            err("shift+shift"),
            KeyParseError::DuplicateModifier("shift")
        );
    }

    #[test]
    fn error_messages_name_the_problem() {
        let msg = "ctrl+banana".parse::<KeyCombo>().unwrap_err().to_string();
        assert!(msg.contains("banana"), "{msg}");
    }
}
