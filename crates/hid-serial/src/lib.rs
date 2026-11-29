//! Host side of the USB HID device: the protocol (`docs/protocol.md`), a client with
//! reconnect, a simulated device for tests, and the [`HidInput`] backend.

mod client;
mod hid;
pub mod protocol;
mod serial;
pub mod sim;
pub mod usage;

pub use client::{HidClient, Transport, DEFAULT_TIMEOUT};
pub use hid::HidInput;
pub use serial::SerialTransport;
pub use usage::Layout;

impl HidClient {
    /// A client for the device at a serial port such as `/dev/ttyACM0` or `COM5`. The port
    /// is opened on first use and again after a failure.
    pub fn serial(path: impl Into<String>) -> Self {
        let path = path.into();
        HidClient::new(move || Ok(Box::new(SerialTransport::open(&path)?) as Box<dyn Transport>))
    }
}

#[cfg(test)]
mod tests;
