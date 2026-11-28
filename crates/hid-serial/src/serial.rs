//! The real serial port (USB CDC). The device ignores the baud rate; it is set only because
//! the API wants one. Needs hardware to test, see the ignored test in `tests.rs`.

use std::io::{self, Read, Write};
use std::time::Duration;

use crate::client::Transport;
use crate::protocol::MAX_LINE_BYTES;

pub struct SerialTransport {
    port: Box<dyn serialport::SerialPort>,
    buffer: Vec<u8>,
}

impl SerialTransport {
    pub fn open(path: &str) -> io::Result<Self> {
        let port = serialport::new(path, 115_200)
            .timeout(Duration::from_millis(50))
            .open()?;
        Ok(Self {
            port,
            buffer: Vec::new(),
        })
    }

    fn take_line(&mut self) -> Option<String> {
        let end = self.buffer.iter().position(|b| *b == b'\n')?;
        let line: Vec<u8> = self.buffer.drain(..=end).collect();
        Some(String::from_utf8_lossy(&line).trim_end().to_string())
    }
}

impl Transport for SerialTransport {
    fn send_line(&mut self, line: &str) -> io::Result<()> {
        self.port.write_all(line.as_bytes())?;
        self.port.write_all(b"\n")?;
        self.port.flush()
    }

    fn recv_line(&mut self, timeout: Duration) -> io::Result<Option<String>> {
        let deadline = std::time::Instant::now() + timeout;
        let mut chunk = [0u8; 256];
        loop {
            if let Some(line) = self.take_line() {
                return Ok(Some(line));
            }
            if self.buffer.len() > 4 * MAX_LINE_BYTES {
                self.buffer.clear(); // a runaway device must not grow memory
            }
            match self.port.read(&mut chunk) {
                Ok(0) => {}
                Ok(n) => {
                    self.buffer.extend_from_slice(&chunk[..n]);
                    continue;
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) => {}
                Err(e) => return Err(e),
            }
            if std::time::Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }
}
