//! The wire format of `docs/protocol.md`.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_LINE_BYTES: usize = 512;
/// Most entries in one `key_taps`.
/// The largest relative move per axis that the device accepts (64 reports of 127 counts).
pub const MAX_REL: i32 = 127 * 64;
pub const MAX_TAPS: usize = 32;
/// The device's absolute pointer range is `0..=MOUSE_MAX`.
pub const MOUSE_MAX: u16 = 32767;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    Hello {
        protocol: u32,
    },
    Ping,
    MouseMove {
        x: u16,
        y: u16,
    },
    MouseButton {
        button: Button,
        pressed: bool,
    },
    MouseClick {
        button: Button,
        count: u8,
    },
    Scroll {
        dx: i32,
        dy: i32,
    },
    /// Moves the pointer by an amount through the device's relative mouse (see `MAX_REL`).
    MouseMoveRel {
        dx: i32,
        dy: i32,
    },
    KeyTap {
        modifiers: u8,
        usage: u8,
    },
    /// `(modifiers, usage)` for each tap.
    KeyTaps {
        taps: Vec<(u8, u8)>,
    },
    ReleaseAll,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: u32,
    #[serde(flatten)]
    pub command: Command,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub code: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u32,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
    /// Result fields, e.g. those of `hello`.
    #[serde(flatten)]
    pub fields: Map<String, Value>,
}

impl Response {
    pub fn ok(id: u32) -> Self {
        Self {
            id,
            ok: true,
            error: None,
            fields: Map::new(),
        }
    }

    pub fn error(id: u32, code: &str, message: &str) -> Self {
        Self {
            id,
            ok: false,
            error: Some(ErrorBody {
                code: code.into(),
                message: message.into(),
            }),
            fields: Map::new(),
        }
    }
}

/// The answer to `hello`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct DeviceInfo {
    pub protocol: u32,
    #[serde(default)]
    pub firmware: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub features: Vec<String>,
    /// Whether the emergency stop was engaged when the device answered. `None` when it did not
    /// say (firmware that predates the field): the host then cannot tell until a command is refused.
    #[serde(default)]
    pub stopped: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Stop,
    Resume,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    Response(Response),
    Event(Event),
    /// An event this host does not know; ignored.
    UnknownEvent(String),
}

pub fn parse_incoming(line: &str) -> Result<Incoming, String> {
    let value: Value = serde_json::from_str(line.trim()).map_err(|e| format!("not JSON: {e}"))?;
    if let Some(name) = value.get("event").and_then(Value::as_str) {
        return Ok(match serde_json::from_value::<Event>(value.clone()) {
            Ok(event) => Incoming::Event(event),
            Err(_) => Incoming::UnknownEvent(name.to_string()),
        });
    }
    serde_json::from_value(value)
        .map(Incoming::Response)
        .map_err(|e| format!("not a response: {e}"))
}

/// One request as a line, without the trailing newline.
pub fn encode(request: &Request) -> Result<String, String> {
    let line = serde_json::to_string(request).map_err(|e| e.to_string())?;
    if line.len() > MAX_LINE_BYTES {
        return Err(format!(
            "request of {} bytes exceeds the {MAX_LINE_BYTES}-byte line limit",
            line.len()
        ));
    }
    Ok(line)
}
