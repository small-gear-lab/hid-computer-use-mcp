//! A [`CaptureBackend`] that asks a resident helper for monitors and PNGs.

use std::io::Cursor;
use std::time::Duration;

use computer_use_core::{Capture, CaptureBackend, Error, Monitor, Result, Size};

use crate::client::{Client, Launcher, ProcessLauncher};
use crate::protocol::Request;

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

pub struct SessionCapture {
    client: Client,
}

impl SessionCapture {
    pub fn new(command: Vec<String>) -> Self {
        Self::with_launcher(Box::new(ProcessLauncher::new(command)))
    }

    pub fn with_launcher(launcher: Box<dyn Launcher>) -> Self {
        Self {
            client: Client::new(launcher),
        }
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.client = self.client.timeout(timeout);
        self
    }

    pub fn start_timeout(mut self, timeout: Duration) -> Self {
        self.client = self.client.start_timeout(timeout);
        self
    }
}

impl CaptureBackend for SessionCapture {
    fn monitors(&self) -> Result<Vec<Monitor>> {
        let frame = self.client.call(Request::Monitors)?;
        frame
            .response
            .monitors
            .ok_or_else(|| Error::Backend("the helper answered `monitors` without a list".into()))
    }

    fn capture(&self, monitor: usize) -> Result<Capture> {
        let monitors = self.monitors()?;
        let found = monitors
            .into_iter()
            .find(|m| m.index == monitor)
            .ok_or(Error::MonitorNotFound(monitor))?;
        let frame = self.client.call(Request::Capture { monitor })?;
        let png = frame.body;
        if !png.starts_with(&PNG_SIGNATURE) {
            return Err(Error::Backend(format!(
                "the helper did not send a PNG ({} bytes)",
                png.len()
            )));
        }
        let (width, height) = image::ImageReader::new(Cursor::new(&png))
            .with_guessed_format()
            .and_then(|r| r.into_dimensions().map_err(std::io::Error::other))
            .map_err(|e| Error::Backend(format!("invalid PNG from the helper: {e}")))?;
        Ok(Capture {
            monitor: found,
            png,
            size: Size { width, height },
        })
    }
}
