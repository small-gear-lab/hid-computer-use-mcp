//! An [`InputBackend`] that runs a helper program once per operation, e.g. `input.exe`
//! from WSL2 (interop). The helper's interface is the subcommand set of `input.exe`:
//!
//! ```text
//! <helper> move X Y            <helper> click --button left --count 2
//! <helper> button left down    <helper> scroll DX DY
//! <helper> key ctrl+c          <helper> type -- TEXT
//! ```
//!
//! Positions are virtual-desktop pixels, so the backend does not convert anything.

use std::time::Duration;

use computer_use_core::{
    Capabilities, Error, InputBackend, KeyCombo, MonitorReach, MouseButton, Point, PointerKind,
    Result,
};

pub use command_runner::{CommandRunner, Output, ProcessRunner};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

pub struct CommandInput<R = ProcessRunner> {
    command: Vec<String>,
    capabilities: Capabilities,
    timeout: Duration,
    runner: R,
}

impl CommandInput<ProcessRunner> {
    /// A backend for `input.exe` (Windows `SendInput`): reaches every monitor, but not
    /// the secure desktop, and needs the helper on the target machine.
    pub fn sendinput(command: Vec<String>) -> Self {
        Self::with_runner(command, sendinput_capabilities(), ProcessRunner)
    }

    /// A backend with explicit capabilities, for other helpers.
    pub fn new(command: Vec<String>, capabilities: Capabilities) -> Self {
        Self::with_runner(command, capabilities, ProcessRunner)
    }
}

pub fn sendinput_capabilities() -> Capabilities {
    Capabilities {
        monitors: MonitorReach::All,
        pointer: PointerKind::Absolute,
        hid_space: None,
        secure_desktop: false,
        pre_boot: false,
        needs_target_software: true,
    }
}

impl<R: CommandRunner> CommandInput<R> {
    pub fn with_runner(command: Vec<String>, capabilities: Capabilities, runner: R) -> Self {
        Self {
            command,
            capabilities,
            timeout: DEFAULT_TIMEOUT,
            runner,
        }
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn run(&self, args: &[&str]) -> Result<()> {
        let mut argv = self.command.clone();
        argv.extend(args.iter().map(|a| a.to_string()));
        let out = self.runner.run(&argv, self.timeout)?;
        if out.success {
            return Ok(());
        }
        let status = out
            .code
            .map_or_else(|| "a signal".to_string(), |c| format!("status {c}"));
        Err(Error::Backend(format!(
            "{} exited with {status}: {}",
            self.command.first().map_or("input command", String::as_str),
            out.stderr.trim()
        )))
    }
}

fn button_name(button: MouseButton) -> &'static str {
    match button {
        MouseButton::Left => "left",
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
    }
}

impl<R: CommandRunner> InputBackend for CommandInput<R> {
    fn capabilities(&self) -> Capabilities {
        self.capabilities.clone()
    }

    fn mouse_move(&self, to: Point) -> Result<()> {
        self.run(&["move", &to.x.to_string(), &to.y.to_string()])
    }

    fn mouse_click(&self, button: MouseButton, count: u8) -> Result<()> {
        self.run(&[
            "click",
            "--button",
            button_name(button),
            "--count",
            &count.to_string(),
        ])
    }

    fn mouse_button(&self, button: MouseButton, pressed: bool) -> Result<()> {
        self.run(&[
            "button",
            button_name(button),
            if pressed { "down" } else { "up" },
        ])
    }

    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        self.run(&["scroll", &dx.to_string(), &dy.to_string()])
    }

    fn key(&self, combo: &KeyCombo) -> Result<()> {
        // `--` so a combination such as a lone "-" is not read as an option.
        self.run(&["key", "--", &combo.to_string()])
    }

    fn type_text(&self, text: &str) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.run(&["type", "--", text])
    }
}

#[cfg(test)]
mod tests;
