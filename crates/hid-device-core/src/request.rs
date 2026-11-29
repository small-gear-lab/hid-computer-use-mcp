//! Parsing and validating request lines.
//!
//! `serde-json-core` cannot read internally tagged enums, so a request is read into a flat
//! struct whose fields are all optional, then checked against the command it names. The
//! checks mirror the host-side simulator in `hid-serial`, which the tests compare.

use heapless::Vec;
use serde::Deserialize;

use crate::{Button, MAX_TAPS, MOUSE_MAX};

#[derive(Deserialize)]
struct Header<'a> {
    id: Option<u32>,
    cmd: Option<&'a str>,
}

#[derive(Deserialize)]
struct Fields<'a> {
    protocol: Option<i64>,
    x: Option<i64>,
    y: Option<i64>,
    button: Option<&'a str>,
    pressed: Option<bool>,
    count: Option<i64>,
    dx: Option<i64>,
    dy: Option<i64>,
    modifiers: Option<i64>,
    usage: Option<i64>,
    taps: Option<Vec<(i64, i64), MAX_TAPS>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Hello { protocol: u32 },
    Ping,
    MouseMove { x: u16, y: u16 },
    MouseButton { button: Button, pressed: bool },
    MouseClick { button: Button, count: u8 },
    Scroll { dx: i32, dy: i32 },
    MouseMoveRel { dx: i32, dy: i32 },
    KeyTap { modifiers: u8, usage: u8 },
    KeyTaps(Vec<(u8, u8), MAX_TAPS>),
    ReleaseAll,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    /// Not a JSON object, or no usable `id` and `cmd`.
    BadJson,
    UnknownCommand(u32),
    BadArgs(u32, &'static str),
    Request(u32, Command),
}

const KNOWN: &[&str] = &[
    "hello",
    "ping",
    "mouse_move",
    "mouse_button",
    "mouse_click",
    "scroll",
    "mouse_move_rel",
    "key_tap",
    "key_taps",
    "release_all",
];

fn byte(v: i64, what: &'static str) -> Result<u8, &'static str> {
    u8::try_from(v).map_err(|_| what)
}

fn button(name: Option<&str>) -> Result<Button, &'static str> {
    match name {
        Some("left") => Ok(Button::Left),
        Some("right") => Ok(Button::Right),
        Some("middle") => Ok(Button::Middle),
        Some(_) => Err("button must be left, right or middle"),
        None => Err("button is required"),
    }
}

fn coordinate(v: Option<i64>, missing: &'static str) -> Result<u16, &'static str> {
    let v = v.ok_or(missing)?;
    if (0..=MOUSE_MAX as i64).contains(&v) {
        Ok(v as u16)
    } else {
        Err("coordinate out of range")
    }
}

fn wheel(v: Option<i64>, missing: &'static str) -> Result<i32, &'static str> {
    let v = v.ok_or(missing)?;
    i32::try_from(v).map_err(|_| "wheel value out of range")
}

/// The largest relative move per axis: what `MAX_REL_REPORTS` reports of 127 carry.
pub const MAX_REL: i32 = 127 * crate::reports::MAX_REL_REPORTS as i32;

fn relative(v: Option<i64>, missing: &'static str) -> Result<i32, &'static str> {
    let v = i32::try_from(v.ok_or(missing)?).map_err(|_| "relative move out of range")?;
    if !(-MAX_REL..=MAX_REL).contains(&v) {
        return Err("relative move out of range");
    }
    Ok(v)
}

fn command(cmd: &str, f: Fields<'_>) -> Result<Command, &'static str> {
    Ok(match cmd {
        "hello" => Command::Hello {
            protocol: u32::try_from(f.protocol.ok_or("protocol is required")?)
                .map_err(|_| "protocol out of range")?,
        },
        "ping" => Command::Ping,
        "mouse_move" => Command::MouseMove {
            x: coordinate(f.x, "x is required")?,
            y: coordinate(f.y, "y is required")?,
        },
        "mouse_button" => Command::MouseButton {
            button: button(f.button)?,
            pressed: f.pressed.ok_or("pressed is required")?,
        },
        "mouse_click" => {
            let button = button(f.button)?;
            let count = f.count.ok_or("count is required")?;
            if !(1..=3).contains(&count) {
                return Err("count must be 1 to 3");
            }
            Command::MouseClick {
                button,
                count: count as u8,
            }
        }
        "scroll" => Command::Scroll {
            dx: wheel(f.dx, "dx is required")?,
            dy: wheel(f.dy, "dy is required")?,
        },
        "mouse_move_rel" => Command::MouseMoveRel {
            dx: relative(f.dx, "dx is required")?,
            dy: relative(f.dy, "dy is required")?,
        },
        "key_tap" => Command::KeyTap {
            modifiers: byte(
                f.modifiers.ok_or("modifiers is required")?,
                "modifiers out of range",
            )?,
            usage: byte(f.usage.ok_or("usage is required")?, "usage out of range")?,
        },
        "key_taps" => {
            let mut taps = Vec::new();
            for (modifiers, usage) in f.taps.ok_or("taps is required")? {
                taps.push((
                    byte(modifiers, "modifiers out of range")?,
                    byte(usage, "usage out of range")?,
                ))
                .map_err(|_| "too many taps")?;
            }
            Command::KeyTaps(taps)
        }
        "release_all" => Command::ReleaseAll,
        _ => unreachable!("checked against KNOWN"),
    })
}

pub fn parse(line: &[u8]) -> Parsed {
    let Ok((header, _)) = serde_json_core::from_slice::<Header<'_>>(line) else {
        return Parsed::BadJson;
    };
    let (Some(id), Some(cmd)) = (header.id, header.cmd) else {
        return Parsed::BadJson;
    };
    if !KNOWN.contains(&cmd) {
        return Parsed::UnknownCommand(id);
    }
    let fields = match serde_json_core::from_slice::<Fields<'_>>(line) {
        Ok((fields, _)) => fields,
        // The header was fine, so a field has the wrong type or too many taps.
        Err(_) => return Parsed::BadArgs(id, "a field has the wrong type or is too long"),
    };
    match command(cmd, fields) {
        Ok(command) => Parsed::Request(id, command),
        Err(message) => Parsed::BadArgs(id, message),
    }
}
