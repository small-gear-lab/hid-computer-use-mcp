//! The server's side of a resident helper: starts it on first use, matches answers to
//! requests, and starts it again after it died. A request that failed is **never** repeated
//! (a click must not happen twice); the next request gets a fresh helper.

use std::io::{BufRead, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use computer_use_core::{Capabilities, Error, Result};

use crate::protocol::{Envelope, Request, Response, MAX_BODY, MAX_LINE, PROTOCOL_VERSION};

/// One answer, with the raw bytes that followed it (a capture's PNG).
#[derive(Debug)]
pub struct Frame {
    pub response: Response,
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub enum Event {
    Frame(Frame),
    /// The helper's output ended or was unreadable.
    Closed(String),
}

/// A running helper: where requests go, where answers come from, and how to stop it.
pub struct Connection {
    pub writer: Box<dyn Write + Send>,
    pub events: Receiver<Event>,
    pub closer: Option<Box<dyn FnOnce() + Send>>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(close) = self.closer.take() {
            close();
        }
    }
}

/// Starts helpers. A trait so tests can run one in-process.
pub trait Launcher: Send + Sync {
    fn launch(&self) -> Result<Connection>;
}

/// Reads the helper's output on a thread, so a request can wait with a timeout.
pub fn spawn_reader(mut reader: impl BufRead + Send + 'static) -> Receiver<Event> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || loop {
        let event = read_frame(&mut reader);
        let last = matches!(event, Event::Closed(_));
        if tx.send(event).is_err() || last {
            return;
        }
    });
    rx
}

fn read_frame(reader: &mut impl BufRead) -> Event {
    let mut line = String::new();
    match reader
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_line(&mut line)
    {
        Ok(0) => return Event::Closed("the helper closed its output".into()),
        Ok(_) if !line.ends_with('\n') => {
            return Event::Closed("the helper sent a line that is too long or unfinished".into())
        }
        Ok(_) => {}
        Err(e) => return Event::Closed(format!("cannot read from the helper: {e}")),
    }
    let response: Response = match serde_json::from_str(line.trim_end()) {
        Ok(r) => r,
        Err(e) => {
            return Event::Closed(format!(
                "the helper sent invalid JSON ({e}): {}",
                line.trim_end()
            ))
        }
    };
    let mut body = Vec::new();
    if let Some(len) = response.png_len {
        if len > MAX_BODY {
            return Event::Closed(format!(
                "the helper announced {len} bytes, more than the limit"
            ));
        }
        body = vec![0; len];
        if let Err(e) = reader.read_exact(&mut body) {
            return Event::Closed(format!("the helper's data ended early: {e}"));
        }
        let mut end = [0u8; 1];
        if reader.read_exact(&mut end).is_err() || end[0] != b'\n' {
            return Event::Closed("the helper's data was not followed by a newline".into());
        }
    }
    Event::Frame(Frame { response, body })
}

/// Runs the helper as a child process: stdin and stdout are the protocol, stderr passes through
/// to ours (a helper tells the user there what to approve).
pub struct ProcessLauncher {
    command: Vec<String>,
}

impl ProcessLauncher {
    pub fn new(command: Vec<String>) -> Self {
        Self { command }
    }
}

impl Launcher for ProcessLauncher {
    fn launch(&self) -> Result<Connection> {
        let (program, args) = self
            .command
            .split_first()
            .ok_or_else(|| Error::Backend("the helper command is empty".into()))?;
        let mut child: Child = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| Error::Backend(format!("failed to start {program}: {e}")))?;
        let writer = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        Ok(Connection {
            writer: Box::new(writer),
            events: spawn_reader(std::io::BufReader::new(stdout)),
            closer: Some(Box::new(move || {
                let _ = child.kill();
                let _ = child.wait();
            })),
        })
    }
}

struct Live {
    connection: Connection,
    capabilities: Option<Capabilities>,
}

struct State {
    live: Option<Live>,
    next_id: u64,
    /// When the last `hello` was refused, and with what.
    start_failure: Option<(std::time::Instant, String)>,
}

/// How long a helper whose `hello` was refused (a permission dialog that was declined, say) is left alone before it
/// is started again: a model that keeps trying would otherwise open the dialog at every call.
pub const START_RETRY_AFTER: Duration = Duration::from_secs(30);

pub struct Client {
    launcher: Box<dyn Launcher>,
    state: Mutex<State>,
    /// For an ordinary request.
    timeout: Duration,
    /// For starting the helper and its first answer: a permission dialog may be waiting for a
    /// person.
    start_timeout: Duration,
}

impl Client {
    pub fn new(launcher: Box<dyn Launcher>) -> Self {
        Self {
            launcher,
            state: Mutex::new(State {
                live: None,
                next_id: 1,
                start_failure: None,
            }),
            timeout: Duration::from_secs(10),
            start_timeout: Duration::from_secs(120),
        }
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn start_timeout(mut self, timeout: Duration) -> Self {
        self.start_timeout = timeout;
        self
    }

    /// Sends one request and waits for its answer. Any failure to talk to the helper (not a
    /// refusal it reports) ends that helper; the next call starts a new one.
    pub fn call(&self, request: Request) -> Result<Frame> {
        let mut state = self.state.lock().unwrap();
        self.ensure(&mut state)?;
        let timeout = self.timeout;
        self.exchange(&mut state, request, timeout)
    }

    /// Why the helper could not start, while that is recent: what it refused `hello` with.
    pub fn start_error(&self) -> Option<String> {
        let state = self.state.lock().unwrap();
        state
            .start_failure
            .as_ref()
            .filter(|(at, _)| at.elapsed() < START_RETRY_AFTER)
            .map(|(_, why)| why.clone())
    }

    /// What the helper said about itself when it started (starting it if needed).
    pub fn capabilities(&self) -> Result<Option<Capabilities>> {
        let mut state = self.state.lock().unwrap();
        self.ensure(&mut state)?;
        Ok(state.live.as_ref().and_then(|l| l.capabilities.clone()))
    }

    fn ensure(&self, state: &mut State) -> Result<()> {
        if state.live.is_some() {
            return Ok(());
        }
        if let Some((at, why)) = &state.start_failure {
            let waited = at.elapsed();
            if waited < START_RETRY_AFTER {
                return Err(Error::Backend(format!(
                    "{why} (the helper is not started again for another {} s)",
                    (START_RETRY_AFTER - waited).as_secs() + 1
                )));
            }
            state.start_failure = None;
        }
        let connection = self.launcher.launch()?;
        state.live = Some(Live {
            connection,
            capabilities: None,
        });
        let timeout = self.start_timeout;
        let hello = Request::Hello {
            protocol: PROTOCOL_VERSION,
        };
        let frame = match self.exchange(state, hello, timeout) {
            Ok(frame) => frame,
            Err(e) => {
                // A helper that is still there answered `hello` with a refusal (a permission that was declined):
                // it is not usable, and nothing may be sent to it before it has said hello. Drop it and remember
                // why. (When the helper died or did not answer, `exchange` has dropped it already.)
                if state.live.take().is_some() {
                    state.start_failure = Some((std::time::Instant::now(), e.to_string()));
                }
                return Err(e);
            }
        };
        let reply = frame.response;
        if reply.protocol != Some(PROTOCOL_VERSION) {
            state.live = None;
            return Err(Error::Backend(format!(
                "the helper speaks protocol {:?}, this server speaks {PROTOCOL_VERSION}",
                reply.protocol
            )));
        }
        if let Some(live) = state.live.as_mut() {
            live.capabilities = reply.capabilities;
        }
        Ok(())
    }

    fn exchange(&self, state: &mut State, request: Request, timeout: Duration) -> Result<Frame> {
        let id = state.next_id;
        state.next_id += 1;
        let live = state.live.as_mut().expect("connected");
        let mut line = serde_json::to_string(&Envelope { id, request }).expect("serialisable");
        line.push('\n');

        let outcome = (|| {
            live.connection
                .writer
                .write_all(line.as_bytes())
                .and_then(|()| live.connection.writer.flush())
                .map_err(|e| format!("cannot write to the helper: {e}"))?;
            match live.connection.events.recv_timeout(timeout) {
                Ok(Event::Frame(frame)) if frame.response.id == id => Ok(frame),
                Ok(Event::Frame(frame)) => Err(format!(
                    "the helper answered request {} while {id} was pending",
                    frame.response.id
                )),
                Ok(Event::Closed(why)) => Err(why),
                Err(RecvTimeoutError::Timeout) => Err(format!(
                    "the helper did not answer within {}s",
                    timeout.as_secs_f64()
                )),
                Err(RecvTimeoutError::Disconnected) => Err("the helper stopped".into()),
            }
        })();

        match outcome {
            Ok(frame) => match frame.response.clone().into_error() {
                None => Ok(frame),
                // A refusal the helper reports: the helper itself is fine.
                Some(error) => Err(error),
            },
            Err(why) => {
                state.live = None;
                Err(Error::Backend(why))
            }
        }
    }
}
