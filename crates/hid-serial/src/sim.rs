//! A simulated device that follows `docs/protocol.md`, for tests on both sides of the wire:
//! it is the stand-in for the firmware until real hardware is attached.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::client::Transport;
use crate::protocol::{
    Button, Command, Request, Response, MAX_LINE_BYTES, MAX_REL, MAX_TAPS, MOUSE_MAX,
};

/// What the simulated device was asked to do on the target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Move(u16, u16),
    Button(Button, bool),
    Click(Button, u8),
    Scroll(i32, i32),
    MoveRel(i32, i32),
    KeyTap(u8, u8),
    ReleaseAll,
}

struct State {
    protocol: u32,
    ready: bool,
    stopped: bool,
    actions: Vec<Action>,
    outgoing: VecDeque<String>,
    drop_next_reply: bool,
    broken: bool,
    can_connect: bool,
    connections: u32,
    hello_count: u32,
    /// Whether `hello` carries the `stopped` field (false imitates firmware that predates it).
    says_stopped: bool,
    /// The names of the commands the device was sent, in order (a rejected one included).
    commands: Vec<String>,
}

/// Shared control of the simulated device; clone it freely.
#[derive(Clone)]
pub struct SimulatedDevice {
    state: Arc<Mutex<State>>,
}

impl Default for SimulatedDevice {
    fn default() -> Self {
        Self::new()
    }
}

impl SimulatedDevice {
    pub fn new() -> Self {
        Self::speaking(crate::protocol::PROTOCOL_VERSION)
    }

    /// A device that speaks another protocol version.
    pub fn speaking(protocol: u32) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                protocol,
                ready: false,
                stopped: false,
                actions: Vec::new(),
                outgoing: VecDeque::new(),
                drop_next_reply: false,
                broken: false,
                can_connect: true,
                connections: 0,
                hello_count: 0,
                says_stopped: true,
                commands: Vec::new(),
            })),
        }
    }

    /// A new connection to the device (what a connect function returns).
    pub fn connect(&self) -> io::Result<Box<dyn Transport>> {
        let mut s = self.state.lock().unwrap();
        if !s.can_connect {
            return Err(io::Error::new(io::ErrorKind::NotFound, "device unplugged"));
        }
        s.connections += 1;
        s.broken = false;
        s.ready = false;
        s.outgoing.clear();
        Ok(Box::new(SimTransport {
            state: self.state.clone(),
        }))
    }

    pub fn actions(&self) -> Vec<Action> {
        self.state.lock().unwrap().actions.clone()
    }

    pub fn connections(&self) -> u32 {
        self.state.lock().unwrap().connections
    }

    /// Presses the emergency-stop button: everything is released and commands are refused.
    pub fn press_stop(&self) {
        let mut s = self.state.lock().unwrap();
        s.stopped = true;
        s.actions.push(Action::ReleaseAll);
        s.outgoing.push_back(json!({"event": "stop"}).to_string());
    }

    pub fn release_stop(&self) {
        let mut s = self.state.lock().unwrap();
        s.stopped = false;
        s.outgoing.push_back(json!({"event": "resume"}).to_string());
    }

    /// Sends an event the host does not know.
    pub fn send_unknown_event(&self) {
        self.state
            .lock()
            .unwrap()
            .outgoing
            .push_back(json!({"event": "firmware_party"}).to_string());
    }

    /// The next answer is never sent (to test timeouts).
    pub fn drop_next_reply(&self) {
        self.state.lock().unwrap().drop_next_reply = true;
    }

    /// Cuts the current connection: its reads and writes fail from now on.
    pub fn break_connection(&self) {
        self.state.lock().unwrap().broken = true;
    }

    /// Whether new connections can be made (the cable).
    pub fn set_plugged(&self, plugged: bool) {
        self.state.lock().unwrap().can_connect = plugged;
    }

    /// A device whose `hello` has no `stopped` field, like firmware that predates it.
    pub fn without_stopped_in_hello(self) -> Self {
        self.state.lock().unwrap().says_stopped = false;
        self
    }

    /// The names of the commands received so far, in order.
    pub fn commands(&self) -> Vec<String> {
        self.state.lock().unwrap().commands.clone()
    }

    pub fn hello_count(&self) -> u32 {
        self.state.lock().unwrap().hello_count
    }

    /// Answers one line the way the firmware must; `None` if the reply is to be dropped.
    pub fn process_line(&self, line: &str) -> Option<String> {
        let mut s = self.state.lock().unwrap();
        s.respond(line)
    }
}

fn bad_args(id: u32, message: &str) -> Response {
    Response::error(id, "bad_args", message)
}

impl State {
    fn respond(&mut self, line: &str) -> Option<String> {
        let response = self.handle(line);
        if std::mem::take(&mut self.drop_next_reply) {
            return None;
        }
        Some(serde_json::to_string(&response).expect("a response serializes"))
    }

    fn handle(&mut self, line: &str) -> Response {
        if line.len() > MAX_LINE_BYTES {
            return Response::error(0, "line_too_long", "line exceeds 512 bytes");
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Response::error(0, "bad_json", "not JSON");
        };
        let (Some(id), Some(cmd)) = (
            value.get("id").and_then(Value::as_u64),
            value.get("cmd").and_then(Value::as_str),
        ) else {
            return Response::error(0, "bad_json", "needs id and cmd");
        };
        let id = id as u32;
        self.commands.push(cmd.to_string());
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
        if !KNOWN.contains(&cmd) {
            return Response::error(id, "unknown_cmd", "unknown command");
        }
        let Ok(request) = serde_json::from_value::<Request>(value) else {
            return bad_args(id, "missing field or wrong type");
        };
        self.run(request)
    }

    fn run(&mut self, request: Request) -> Response {
        let id = request.id;
        match request.command {
            Command::Hello { protocol } => {
                if protocol != self.protocol {
                    let mut r = Response::error(id, "unsupported_protocol", "other protocol");
                    r.fields.insert("protocol".into(), json!(self.protocol));
                    return r;
                }
                self.ready = true;
                self.hello_count += 1;
                let mut r = Response::ok(id);
                r.fields.insert("protocol".into(), json!(self.protocol));
                r.fields.insert("firmware".into(), json!("sim"));
                r.fields.insert("device".into(), json!("simulator"));
                if self.says_stopped {
                    r.fields.insert("stopped".into(), json!(self.stopped));
                }
                r.fields.insert(
                    "features".into(),
                    json!(["mouse_abs", "mouse_rel", "keyboard"]),
                );
                return r;
            }
            Command::Ping => return Response::ok(id),
            _ if !self.ready => return Response::error(id, "not_ready", "say hello first"),
            _ if self.stopped => return Response::error(id, "stopped", "emergency stop"),
            _ => {}
        }
        let action = match request.command {
            Command::MouseMove { x, y } => {
                if x > MOUSE_MAX || y > MOUSE_MAX {
                    return bad_args(id, "x out of range");
                }
                Action::Move(x, y)
            }
            Command::MouseButton { button, pressed } => Action::Button(button, pressed),
            Command::MouseClick { button, count } => {
                if !(1..=3).contains(&count) {
                    return bad_args(id, "count must be 1 to 3");
                }
                Action::Click(button, count)
            }
            Command::Scroll { dx, dy } => Action::Scroll(dx, dy),
            Command::MouseMoveRel { dx, dy } => {
                if dx.abs() > MAX_REL || dy.abs() > MAX_REL {
                    return bad_args(id, "relative move out of range");
                }
                if dx == 0 && dy == 0 {
                    // Like the firmware: no report for a move of nothing (it still passes the stop gate above).
                    return Response::ok(id);
                }
                Action::MoveRel(dx, dy)
            }
            Command::KeyTap { modifiers, usage } => Action::KeyTap(modifiers, usage),
            Command::KeyTaps { taps } => {
                if taps.len() > MAX_TAPS {
                    return bad_args(id, "too many taps");
                }
                self.actions
                    .extend(taps.into_iter().map(|(m, u)| Action::KeyTap(m, u)));
                return Response::ok(id);
            }
            Command::ReleaseAll => Action::ReleaseAll,
            Command::Hello { .. } | Command::Ping => unreachable!("handled above"),
        };
        self.actions.push(action);
        Response::ok(id)
    }
}

struct SimTransport {
    state: Arc<Mutex<State>>,
}

impl Transport for SimTransport {
    fn send_line(&mut self, line: &str) -> io::Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.broken {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "cable pulled"));
        }
        if let Some(reply) = s.respond(line) {
            s.outgoing.push_back(reply);
        }
        Ok(())
    }

    fn recv_line(&mut self, _timeout: Duration) -> io::Result<Option<String>> {
        let mut s = self.state.lock().unwrap();
        if s.broken {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "cable pulled"));
        }
        // Nothing queued means nothing arrives, so a timeout needs no real waiting.
        Ok(s.outgoing.pop_front())
    }
}
