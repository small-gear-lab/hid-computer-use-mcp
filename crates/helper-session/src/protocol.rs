//! The wire format between the server and a resident helper (see docs/helper-session.md).
//!
//! One JSON object per line in each direction. A request is `{"id":N,"op":"move","x":1,"y":2}`;
//! the answer is `{"id":N,"ok":true}` or `{"id":N,"ok":false,"error":{"code":..,"message":..}}`.
//! A `capture` answer carries `"png_len":L`, and exactly `L` raw bytes follow its line.

use computer_use_core::{Capabilities, Error, KeyCombo, Monitor, MouseButton};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

/// The longest line either side accepts.
pub const MAX_LINE: usize = 1 << 20;
/// The largest PNG a helper may send.
pub const MAX_BODY: usize = 256 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    Left,
    Right,
    Middle,
}

impl From<MouseButton> for Button {
    fn from(b: MouseButton) -> Self {
        match b {
            MouseButton::Left => Button::Left,
            MouseButton::Right => Button::Right,
            MouseButton::Middle => Button::Middle,
        }
    }
}

impl From<Button> for MouseButton {
    fn from(b: Button) -> Self {
        match b {
            Button::Left => MouseButton::Left,
            Button::Right => MouseButton::Right,
            Button::Middle => MouseButton::Middle,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// First request on a connection. The answer names the protocol and, for an input helper,
    /// its capabilities.
    Hello {
        protocol: u32,
    },
    /// Positions are physical virtual-desktop pixels, as everywhere in this project.
    Move {
        x: i32,
        y: i32,
    },
    Click {
        button: Button,
        count: u8,
    },
    Button {
        button: Button,
        pressed: bool,
    },
    Scroll {
        dx: i32,
        dy: i32,
    },
    Key {
        combo: String,
    },
    Type {
        text: String,
    },
    Monitors,
    Capture {
        monitor: usize,
    },
}

impl Request {
    pub fn key(combo: &KeyCombo) -> Self {
        Request::Key {
            combo: combo.to_string(),
        }
    }
}

/// A request with its id, as it goes over the wire.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub id: u64,
    #[serde(flatten)]
    pub request: Request,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// `invalid_argument`, `blocked`, `unsupported`, or anything else (a backend failure).
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitors: Option<Vec<Monitor>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub png_len: Option<usize>,
}

impl Response {
    pub fn ok(id: u64) -> Self {
        Self {
            id,
            ok: true,
            ..Self::default()
        }
    }

    pub fn failed(id: u64, code: &str, message: impl Into<String>) -> Self {
        Self {
            id,
            ok: false,
            error: Some(ErrorBody {
                code: code.into(),
                message: message.into(),
            }),
            ..Self::default()
        }
    }

    /// The error this answer stands for, if it is a failure.
    pub fn into_error(self) -> Option<Error> {
        if self.ok {
            return None;
        }
        let body = self.error.unwrap_or(ErrorBody {
            code: "backend".into(),
            message: "the helper reported a failure without saying why".into(),
        });
        Some(match body.code.as_str() {
            "invalid_argument" => Error::InvalidArgument(body.message),
            "blocked" => Error::Blocked(body.message),
            _ => Error::Backend(body.message),
        })
    }
}

/// The failure to answer with for `error`, as a code and a message.
pub fn error_parts(error: &Error) -> (&'static str, String) {
    match error {
        Error::InvalidArgument(m) => ("invalid_argument", m.clone()),
        Error::InvalidKey(e) => ("invalid_argument", e.to_string()),
        Error::Blocked(m) => ("blocked", m.clone()),
        Error::Unsupported(what) => ("unsupported", format!("{what} is not supported")),
        other => ("backend", other.to_string()),
    }
}
