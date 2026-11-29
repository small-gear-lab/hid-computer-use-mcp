//! The helper's side: reads requests, hands them to a [`Handler`], writes the answers. A helper
//! program (the GNOME portal ones) implements `Handler` and calls [`serve`].

use std::io::{self, BufRead, Read, Write};

use computer_use_core::{Capabilities, Error, KeyCombo, Monitor, Point, Result};

use crate::protocol::{error_parts, Envelope, Request, Response, MAX_LINE, PROTOCOL_VERSION};

/// What a helper does. Every method has a default that refuses, so a capture helper implements
/// only `monitors` and `capture`, and an input helper only the input operations.
pub trait Handler {
    /// Called once, for `hello`. May block while a person approves a permission dialog.
    fn start(&mut self) -> Result<Option<Capabilities>> {
        Ok(None)
    }
    fn mouse_move(&mut self, _to: Point) -> Result<()> {
        Err(Error::Unsupported("mouse_move"))
    }
    fn mouse_click(&mut self, _button: computer_use_core::MouseButton, _count: u8) -> Result<()> {
        Err(Error::Unsupported("mouse_click"))
    }
    fn mouse_button(
        &mut self,
        _button: computer_use_core::MouseButton,
        _pressed: bool,
    ) -> Result<()> {
        Err(Error::Unsupported("mouse_button"))
    }
    fn scroll(&mut self, _dx: i32, _dy: i32) -> Result<()> {
        Err(Error::Unsupported("scroll"))
    }
    fn key(&mut self, _combo: &KeyCombo) -> Result<()> {
        Err(Error::Unsupported("key"))
    }
    fn type_text(&mut self, _text: &str) -> Result<()> {
        Err(Error::Unsupported("type_text"))
    }
    fn monitors(&mut self) -> Result<Vec<Monitor>> {
        Err(Error::Unsupported("monitors"))
    }
    /// The PNG of one monitor at physical resolution.
    fn capture(&mut self, _monitor: usize) -> Result<Vec<u8>> {
        Err(Error::Unsupported("capture"))
    }
}

fn write_response(out: &mut impl Write, response: &Response, body: &[u8]) -> io::Result<()> {
    let mut line = serde_json::to_string(response).expect("serialisable");
    line.push('\n');
    out.write_all(line.as_bytes())?;
    if response.png_len.is_some() {
        out.write_all(body)?;
        out.write_all(b"\n")?;
    }
    out.flush()
}

fn reply(id: u64, result: Result<()>) -> Response {
    match result {
        Ok(()) => Response::ok(id),
        Err(e) => {
            let (code, message) = error_parts(&e);
            Response::failed(id, code, message)
        }
    }
}

/// Answers requests until the input ends.
pub fn serve<H: Handler + ?Sized>(
    mut input: impl BufRead,
    mut output: impl Write,
    handler: &mut H,
) -> io::Result<()> {
    let mut hello_done = false;
    loop {
        let mut line = String::new();
        let n = input
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_line(&mut line)?;
        if n == 0 {
            return Ok(());
        }
        if !line.ends_with('\n') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "request line too long",
            ));
        }
        let envelope: Envelope = match serde_json::from_str(line.trim_end()) {
            Ok(e) => e,
            Err(e) => {
                write_response(
                    &mut output,
                    &Response::failed(
                        0,
                        "invalid_argument",
                        format!("cannot read the request: {e}"),
                    ),
                    &[],
                )?;
                continue;
            }
        };
        let id = envelope.id;
        let mut body = Vec::new();
        let response = match envelope.request {
            Request::Hello { protocol } if protocol != PROTOCOL_VERSION => Response::failed(
                id,
                "unsupported",
                format!("this helper speaks protocol {PROTOCOL_VERSION}, not {protocol}"),
            ),
            Request::Hello { .. } => match handler.start() {
                Ok(capabilities) => {
                    hello_done = true;
                    Response {
                        protocol: Some(PROTOCOL_VERSION),
                        capabilities,
                        ..Response::ok(id)
                    }
                }
                Err(e) => {
                    let (code, message) = error_parts(&e);
                    Response::failed(id, code, message)
                }
            },
            _ if !hello_done => Response::failed(id, "invalid_argument", "send hello first"),
            Request::Move { x, y } => reply(id, handler.mouse_move(Point { x, y })),
            Request::Click { button, count } => {
                reply(id, handler.mouse_click(button.into(), count))
            }
            Request::Button { button, pressed } => {
                reply(id, handler.mouse_button(button.into(), pressed))
            }
            Request::Scroll { dx, dy } => reply(id, handler.scroll(dx, dy)),
            Request::Key { combo } => match combo.parse::<KeyCombo>() {
                Ok(combo) => reply(id, handler.key(&combo)),
                Err(e) => Response::failed(id, "invalid_argument", e.to_string()),
            },
            Request::Type { text } => reply(id, handler.type_text(&text)),
            Request::Monitors => match handler.monitors() {
                Ok(monitors) => Response {
                    monitors: Some(monitors),
                    ..Response::ok(id)
                },
                Err(e) => {
                    let (code, message) = error_parts(&e);
                    Response::failed(id, code, message)
                }
            },
            Request::Capture { monitor } => match handler.capture(monitor) {
                Ok(png) => {
                    let response = Response {
                        png_len: Some(png.len()),
                        ..Response::ok(id)
                    };
                    body = png;
                    response
                }
                Err(e) => {
                    let (code, message) = error_parts(&e);
                    Response::failed(id, code, message)
                }
            },
        };
        write_response(&mut output, &response, &body)?;
    }
}
