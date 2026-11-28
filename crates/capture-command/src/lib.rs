//! A [`CaptureBackend`] that runs an external command and reads a PNG from its
//! stdout.
//!
//! ```toml
//! [capture]
//! backend      = "command"
//! command      = ["/mnt/c/tools/capture.exe", "--monitor", "{monitor}"]
//! list_command = ["/mnt/c/tools/capture.exe", "--list"]   # optional
//! ```
//!
//! * `{monitor}` in `command` is replaced with the monitor index.
//! * `list_command` must print a JSON array of
//!   `{index, name, x, y, width, height, scale_factor, primary}`. Without it
//!   the backend assumes a single monitor (index 0) whose size comes from the
//!   PNG it receives.

mod runner;

use std::io::Cursor;
use std::sync::Mutex;
use std::time::Duration;

use computer_use_core::{Capture, CaptureBackend, Error, Monitor, Rect, Result, Size};
use serde::Deserialize;

pub use runner::{CommandRunner, Output, ProcessRunner};

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// One entry of the JSON printed by `list_command`.
#[derive(Deserialize)]
struct Listed {
    index: usize,
    #[serde(default)]
    name: String,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    #[serde(default = "one")]
    scale_factor: f64,
    #[serde(default)]
    primary: bool,
}

fn one() -> f64 {
    1.0
}

pub struct CommandCapture<R = ProcessRunner> {
    command: Vec<String>,
    list_command: Option<Vec<String>>,
    timeout: Duration,
    runner: R,
    /// Monitors from the last `monitors()` call, so that each screenshot does
    /// not spawn an extra process just to look up the monitor.
    cache: Mutex<Option<Vec<Monitor>>>,
}

impl CommandCapture<ProcessRunner> {
    pub fn new(command: Vec<String>) -> Self {
        Self::with_runner(command, ProcessRunner)
    }
}

impl<R: CommandRunner> CommandCapture<R> {
    pub fn with_runner(command: Vec<String>, runner: R) -> Self {
        Self {
            command,
            list_command: None,
            timeout: Duration::from_secs(10),
            runner,
            cache: Mutex::new(None),
        }
    }

    pub fn list_command(mut self, list_command: Vec<String>) -> Self {
        self.list_command = Some(list_command);
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Run the capture command for `monitor` and validate the PNG it returns.
    fn grab(&self, monitor: usize) -> Result<(Vec<u8>, Size)> {
        let argv: Vec<String> = self
            .command
            .iter()
            .map(|a| a.replace("{monitor}", &monitor.to_string()))
            .collect();
        let out = self.runner.run(&argv, self.timeout)?;
        if !out.success {
            return Err(Error::Backend(format!(
                "{} exited with {}: {}",
                argv[0],
                out.code
                    .map_or("a signal".into(), |c| format!("status {c}")),
                out.stderr.trim()
            )));
        }
        if !out.stdout.starts_with(&PNG_SIGNATURE) {
            return Err(Error::Backend(format!(
                "{} did not write a PNG to stdout ({} bytes)",
                argv[0],
                out.stdout.len()
            )));
        }
        let (width, height) = image::ImageReader::new(Cursor::new(&out.stdout))
            .with_guessed_format()
            .and_then(|r| r.into_dimensions().map_err(std::io::Error::other))
            .map_err(|e| Error::Backend(format!("invalid PNG from {}: {e}", argv[0])))?;
        Ok((out.stdout, Size { width, height }))
    }

    fn cached(&self) -> Option<Vec<Monitor>> {
        self.cache.lock().unwrap().clone()
    }

    fn store(&self, monitors: Vec<Monitor>) -> Vec<Monitor> {
        *self.cache.lock().unwrap() = Some(monitors.clone());
        monitors
    }
}

impl<R: CommandRunner> CaptureBackend for CommandCapture<R> {
    fn monitors(&self) -> Result<Vec<Monitor>> {
        let Some(list) = &self.list_command else {
            // No way to ask: assume one monitor and learn its size from a capture.
            let (_, size) = self.grab(0)?;
            return Ok(self.store(vec![single_monitor(size)]));
        };

        let out = self.runner.run(list, self.timeout)?;
        if !out.success {
            return Err(Error::Backend(format!(
                "{} exited with {}: {}",
                list[0],
                out.code
                    .map_or("a signal".into(), |c| format!("status {c}")),
                out.stderr.trim()
            )));
        }
        let mut listed: Vec<Listed> = serde_json::from_slice(&out.stdout)
            .map_err(|e| Error::Backend(format!("invalid monitor list from {}: {e}", list[0])))?;
        listed.sort_by_key(|l| l.index);
        let monitors = listed
            .into_iter()
            .map(|l| Monitor {
                index: l.index,
                name: l.name,
                rect: Rect {
                    x: l.x,
                    y: l.y,
                    width: l.width,
                    height: l.height,
                },
                scale_factor: l.scale_factor,
                primary: l.primary,
            })
            .collect();
        Ok(self.store(monitors))
    }

    fn capture(&self, monitor: usize) -> Result<Capture> {
        if self.list_command.is_none() {
            if monitor != 0 {
                return Err(Error::MonitorNotFound(monitor));
            }
            let (png, size) = self.grab(0)?;
            let m = single_monitor(size);
            self.store(vec![m.clone()]);
            return Ok(Capture {
                monitor: m,
                png,
                size,
            });
        }

        let monitors = match self.cached() {
            Some(m) => m,
            None => self.monitors()?,
        };
        let m = monitors
            .into_iter()
            .find(|m| m.index == monitor)
            .ok_or(Error::MonitorNotFound(monitor))?;
        let (png, size) = self.grab(monitor)?;
        Ok(Capture {
            monitor: m,
            png,
            size,
        })
    }
}

fn single_monitor(size: Size) -> Monitor {
    Monitor {
        index: 0,
        name: "default".into(),
        rect: Rect {
            x: 0,
            y: 0,
            width: size.width,
            height: size.height,
        },
        scale_factor: 1.0,
        primary: true,
    }
}

#[cfg(test)]
mod tests;
