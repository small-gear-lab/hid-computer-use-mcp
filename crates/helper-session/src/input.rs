//! An [`InputBackend`] that sends every operation to a resident helper.

use std::sync::Mutex;
use std::time::Duration;

use computer_use_core::{
    Capabilities, InputBackend, KeyCombo, MonitorReach, MouseButton, Point, PointerKind, Result,
};

use crate::client::{Client, Launcher, ProcessLauncher};
use crate::protocol::Request;

/// What to claim while the helper has not told us: nothing is reachable, so every operation is
/// refused (`ensure_reach`) rather than sent somewhere unknown.
fn unknown() -> Capabilities {
    Capabilities {
        monitors: MonitorReach::Only(Vec::new()),
        pointer: PointerKind::Absolute,
        hid_space: None,
        secure_desktop: false,
        pre_boot: false,
        needs_target_software: true,
    }
}

pub struct SessionInput {
    client: Client,
    capabilities: Mutex<Option<Capabilities>>,
}

impl SessionInput {
    pub fn new(command: Vec<String>) -> Self {
        Self::with_launcher(Box::new(ProcessLauncher::new(command)))
    }

    pub fn with_launcher(launcher: Box<dyn Launcher>) -> Self {
        Self {
            client: Client::new(launcher),
            capabilities: Mutex::new(None),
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

    fn send(&self, request: Request) -> Result<()> {
        self.client.call(request).map(|_| ())
    }
}

impl InputBackend for SessionInput {
    fn capabilities(&self) -> Capabilities {
        let mut cached = self.capabilities.lock().unwrap();
        if cached.is_none() {
            // Starting the helper may wait for a permission dialog; a failure leaves `None`
            // and the next call asks again.
            if let Ok(Some(found)) = self.client.capabilities() {
                *cached = Some(found);
            }
        }
        cached.clone().unwrap_or_else(unknown)
    }

    fn unavailable(&self) -> Option<String> {
        self.client.start_error()
    }

    fn mouse_move(&self, to: Point) -> Result<()> {
        self.send(Request::Move { x: to.x, y: to.y })
    }

    fn mouse_click(&self, button: MouseButton, count: u8) -> Result<()> {
        self.send(Request::Click {
            button: button.into(),
            count,
        })
    }

    fn mouse_button(&self, button: MouseButton, pressed: bool) -> Result<()> {
        self.send(Request::Button {
            button: button.into(),
            pressed,
        })
    }

    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        self.send(Request::Scroll { dx, dy })
    }

    fn key(&self, combo: &KeyCombo) -> Result<()> {
        self.send(Request::key(combo))
    }

    fn type_text(&self, text: &str) -> Result<()> {
        self.send(Request::Type { text: text.into() })
    }
}
