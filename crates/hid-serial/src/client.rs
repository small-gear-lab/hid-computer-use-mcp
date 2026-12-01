//! The host side of the protocol: connect, handshake, request/response with timeouts, and
//! reconnect. A transport that fails is dropped and re-opened on the *next* call; the failed
//! call is reported, never silently repeated (a click must not happen twice).

use std::io;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use computer_use_core::{Error, Result};

use crate::protocol::{
    encode, parse_incoming, Command, DeviceInfo, Event, Incoming, Request, Response,
    PROTOCOL_VERSION,
};

/// A line-oriented connection to the device.
pub trait Transport: Send {
    fn send_line(&mut self, line: &str) -> io::Result<()>;
    /// The next line, or `None` if none arrived within `timeout`.
    fn recv_line(&mut self, timeout: Duration) -> io::Result<Option<String>>;
}

type Connect = Box<dyn Fn() -> io::Result<Box<dyn Transport>> + Send + Sync>;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(2);

struct Connection {
    transport: Box<dyn Transport>,
    next_id: u32,
    stopped: bool,
    info: DeviceInfo,
}

pub struct HidClient {
    connect: Connect,
    timeout: Duration,
    connection: Mutex<Option<Connection>>,
}

/// Why an exchange failed. Only a broken transport makes the client reconnect.
enum Failure {
    /// Reading or writing failed: the connection is in an unknown state.
    Transport(Error),
    /// The device answered with a refusal, or did not answer in time.
    Command(Error),
}

fn io_error(what: &str, e: io::Error) -> Failure {
    Failure::Transport(Error::Backend(format!("{what}: {e}")))
}

impl From<Failure> for Error {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Transport(e) | Failure::Command(e) => e,
        }
    }
}

impl Connection {
    /// Reads events that are already waiting, so an emergency stop is seen before sending.
    fn drain_events(&mut self) -> io::Result<()> {
        while let Some(line) = self.transport.recv_line(Duration::ZERO)? {
            self.handle(&line);
        }
        Ok(())
    }

    fn handle(&mut self, line: &str) -> Option<Response> {
        match parse_incoming(line) {
            Ok(Incoming::Response(r)) => Some(r),
            Ok(Incoming::Event(Event::Stop)) => {
                self.stopped = true;
                None
            }
            Ok(Incoming::Event(Event::Resume)) => {
                self.stopped = false;
                None
            }
            // Unknown events and garbage are not ours to act on.
            Ok(Incoming::UnknownEvent(_)) | Err(_) => None,
        }
    }

    fn exchange(
        &mut self,
        command: Command,
        timeout: Duration,
    ) -> std::result::Result<Response, Failure> {
        let gated = !matches!(command, Command::Hello { .. } | Command::Ping);
        self.drain_events()
            .map_err(|e| io_error("reading from the device", e))?;
        if gated && self.stopped {
            return Err(Failure::Command(Error::Backend(
                "the emergency stop is engaged on the device".into(),
            )));
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let line =
            encode(&Request { id, command }).map_err(|e| Failure::Command(Error::Backend(e)))?;
        self.transport
            .send_line(&line)
            .map_err(|e| io_error("writing to the device", e))?;

        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Some(line) = self
                .transport
                .recv_line(left)
                .map_err(|e| io_error("reading from the device", e))?
            else {
                return Err(Failure::Command(Error::Backend(format!(
                    "the device did not answer within {timeout:?}"
                ))));
            };
            let Some(response) = self.handle(&line) else {
                continue;
            };
            if response.id != id {
                continue; // a late answer to an earlier request
            }
            if response.ok {
                return Ok(response);
            }
            let (code, message) = response
                .error
                .map(|e| (e.code, e.message))
                .unwrap_or_default();
            return Err(Failure::Command(Error::Backend(match code.as_str() {
                "stopped" => "the emergency stop is engaged on the device".to_string(),
                _ => format!("the device refused the command ({code}): {message}"),
            })));
        }
    }
}

impl HidClient {
    pub fn new(
        connect: impl Fn() -> io::Result<Box<dyn Transport>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            connect: Box::new(connect),
            timeout: DEFAULT_TIMEOUT,
            connection: Mutex::new(None),
        }
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn open(&self) -> Result<Connection> {
        let transport =
            (self.connect)().map_err(|e| Error::Backend(format!("cannot open the device: {e}")))?;
        let mut connection = Connection {
            transport,
            next_id: 1,
            stopped: false,
            info: DeviceInfo {
                protocol: 0,
                firmware: String::new(),
                device: String::new(),
                features: Vec::new(),
                stopped: None,
            },
        };
        let response = connection.exchange(
            Command::Hello {
                protocol: PROTOCOL_VERSION,
            },
            self.timeout,
        )?;
        let info: DeviceInfo = serde_json::from_value(response.fields.into())
            .map_err(|e| Error::Backend(format!("unreadable hello answer: {e}")))?;
        if info.protocol != PROTOCOL_VERSION {
            return Err(Error::Backend(format!(
                "the device speaks protocol {}, this host speaks {PROTOCOL_VERSION}",
                info.protocol
            )));
        }
        // The device keeps its emergency stop across sessions and sends the event only when the button
        // is pressed, so a stop that was engaged before this connection is learned here.
        connection.stopped = info.stopped.unwrap_or(false);
        connection.info = info;
        Ok(connection)
    }

    /// Sends one command and waits for its answer.
    pub fn call(&self, command: Command) -> Result<Response> {
        let mut guard = self.connection.lock().unwrap();
        if guard.is_none() {
            *guard = Some(self.open()?);
        }
        let connection = guard.as_mut().expect("just opened");
        match connection.exchange(command, self.timeout) {
            Ok(response) => Ok(response),
            Err(Failure::Transport(e)) => {
                *guard = None; // reconnect on the next call; this one is not repeated
                Err(e)
            }
            Err(Failure::Command(e)) => Err(e),
        }
    }

    /// Whether the device's emergency stop is engaged, as far as the host knows: from the `hello`
    /// answer and from the `stop` / `resume` events, which are read at the start of every exchange,
    /// so ask after a call (a `ping` is enough). Meaningful only when the device says it in `hello`
    /// (`DeviceInfo::stopped` is not `None`); firmware that predates the field reads as not stopped.
    pub fn is_stopped(&self) -> bool {
        self.connection
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|c| c.stopped)
    }

    /// What the device said about itself, once connected.
    pub fn device_info(&self) -> Option<DeviceInfo> {
        self.connection
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.info.clone())
    }
}
