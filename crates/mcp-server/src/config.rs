//! The TOML configuration: profiles, each choosing a capture and an input backend.
//!
//! Unknown keys are errors, so a typo cannot silently fall back to a default. Errors are
//! plain messages meant to be shown to the person who wrote the file.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use capture_command::CommandCapture;
use hid_serial::{HidClient, HidInput, Layout};
use input_command::CommandInput;
use serde::Deserialize;

use computer_use_core::{CaptureBackend, InputBackend};

use crate::accessibility::CommandAccessibility;
use crate::foreground::CommandWindows;
use crate::ime::CommandIme;
use crate::safety::{self, SafeInput, SafetyPolicy, SystemClock};
use crate::window_list::CommandWindowList;
use crate::{ComputerUse, NoInput, DEFAULT_MAX_LONG_EDGE};
use helper_session::{SessionCapture, SessionInput};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Profile used when none is chosen explicitly.
    pub default_profile: Option<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// Longest side of returned screenshots, in pixels.
    pub max_long_edge: Option<u32>,
    pub capture: CaptureConfig,
    pub input: InputConfig,
    /// Prints the IME state of the focused window as JSON, for the `ime_state` tool (`input.exe
    /// ime` on Windows). Defaults to the `sendinput` input command followed by `ime`; without it,
    /// and for any other input backend, `ime_state` answers that it cannot be read.
    pub ime_command: Option<Vec<String>>,
    /// Prints the UI tree of the target as JSON, for the `ui_tree` tool and `click` by
    /// `element_index`: the accessibility backend. The server appends `[--app NAME] --max-nodes N`;
    /// the output format is described in `crates/mcp-server/src/accessibility.rs`. There is no
    /// default: without it, `ui_tree` answers that it cannot be read.
    pub accessibility_command: Option<Vec<String>>,
    /// Prints the windows of the target as a JSON array, for the `list_windows` tool (`input.exe
    /// windows` on Windows; the format is in `crates/mcp-server/src/window_list.rs`). Defaults to
    /// the `sendinput` input command followed by `windows`; without it, and for any other input
    /// backend, `list_windows` answers that it cannot be read.
    pub window_list_command: Option<Vec<String>>,
    /// Other input backends, chosen per call with the `via` argument of the input tools (for
    /// example `hid` next to a software default, for the UAC prompt or the sign-in screen).
    /// The default stays `input`; nothing switches by itself. Each gets the same safeguards.
    #[serde(default)]
    pub input_alternatives: BTreeMap<String, InputConfig>,
    /// Safeguards around the input backend. They are on by default; this section only
    /// changes them.
    #[serde(default)]
    pub safety: SafetyConfig,
}

/// Every field is optional; what is left out keeps its safe default.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SafetyConfig {
    /// Append one JSON line per operation (refused ones too) to this file.
    pub log: Option<PathBuf>,
    /// Put the text of `type_text` in the log. Off by default: it can contain passwords.
    pub log_text: Option<bool>,
    /// At most this many operations in any second; 0 means no limit.
    pub max_per_second: Option<u32>,
    /// At most this many operations in any minute; 0 means no limit.
    pub max_per_minute: Option<u32>,
    /// Key combinations that are always refused. Empty by default. Replaces the list, and
    /// wins over `confirm_keys` for a combination that is in both.
    pub blocked_keys: Option<Vec<String>>,
    /// Key combinations that run only after a person confirms them through the MCP client.
    /// A client that cannot be asked gets a refusal. Replaces the default list (`alt+f4`,
    /// `ctrl+alt+delete`, `meta+l`, `meta+r`, `ctrl+shift+esc`), so `[]` asks about nothing.
    pub confirm_keys: Option<Vec<String>>,
    /// While this file exists, all input is refused.
    pub stop_file: Option<PathBuf>,
    /// When set and not empty, input is sent only while the focused window matches one of
    /// these entries (`exe` = executable file name, `title` = text the title contains; both
    /// must match when both are given). If the focused window cannot be determined, nothing
    /// is sent.
    pub allow_windows: Option<Vec<AllowWindow>>,
    /// Prints the focused window as JSON. Defaults to the `sendinput` input command followed
    /// by `foreground`; needed for any other input backend when `allow_windows` is set.
    pub window_command: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowWindow {
    pub exe: Option<String>,
    pub title: Option<String>,
}

impl SafetyConfig {
    /// The combinations that need a person's confirmation (the default list unless set).
    fn confirm_keys(&self) -> Result<Vec<computer_use_core::KeyCombo>, String> {
        match &self.confirm_keys {
            Some(keys) => safety::parse_keys("confirm_keys", keys),
            None => Ok(safety::default_confirm_keys()),
        }
    }

    fn policy(&self) -> Result<SafetyPolicy, String> {
        let mut policy = SafetyPolicy::default();
        policy.log = self.log.clone();
        policy.log_text = self.log_text.unwrap_or(policy.log_text);
        policy.max_per_second = self.max_per_second.unwrap_or(policy.max_per_second);
        policy.max_per_minute = self.max_per_minute.unwrap_or(policy.max_per_minute);
        if let Some(keys) = &self.blocked_keys {
            policy.blocked_keys = safety::parse_keys("blocked_keys", keys)?;
        }
        policy.stop_file = self.stop_file.clone();
        for (i, rule) in self.allow_windows.iter().flatten().enumerate() {
            let blank = |v: &Option<String>| v.as_deref().is_none_or(|s| s.trim().is_empty());
            if blank(&rule.exe) && blank(&rule.title) {
                return Err(format!(
                    "allow_windows[{i}] needs a non-empty exe or title (an empty entry would allow every window)"
                ));
            }
            policy.allow_windows.push(safety::WindowRule {
                exe: rule.exe.clone().filter(|s| !s.trim().is_empty()),
                title: rule.title.clone().filter(|s| !s.trim().is_empty()),
            });
        }
        Ok(policy)
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case", deny_unknown_fields)]
pub enum CaptureConfig {
    /// Run a command that writes a PNG to stdout.
    Command {
        /// `{monitor}` is replaced by the monitor index.
        command: Vec<String>,
        /// Prints the monitors as JSON; without it a single monitor is assumed.
        list_command: Option<Vec<String>>,
        timeout_secs: Option<f64>,
    },
    /// A resident helper that is started once and answers many requests (docs/helper-session.md),
    /// for a desktop where a permission is asked once per session (the GNOME portals).
    Session {
        command: Vec<String>,
        /// Per request. Defaults to 10 s.
        timeout_secs: Option<f64>,
        /// For starting the helper and its first answer, which may wait for a person to approve
        /// a dialog. Defaults to 120 s.
        start_timeout_secs: Option<f64>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputConfig {
    /// No input: every input operation is refused.
    None,
    /// `input.exe` (Windows `SendInput`) run once per operation.
    Sendinput {
        command: Vec<String>,
        timeout_secs: Option<f64>,
    },
    /// The USB HID device (M5Stick) on a serial port. It reaches what software injection
    /// cannot (UAC, sign-in, BIOS), but only the monitor its absolute range maps onto.
    /// A resident helper that is started once and answers many requests (docs/helper-session.md).
    Session {
        command: Vec<String>,
        /// Per request. Defaults to 10 s.
        timeout_secs: Option<f64>,
        /// For starting the helper and its first answer, which may wait for a person to approve
        /// a dialog. Defaults to 120 s.
        start_timeout_secs: Option<f64>,
    },
    HidSerial {
        /// e.g. `/dev/ttyACM0` or `COM5`.
        port: String,
        /// What the target maps the device's absolute range onto. Defaults to `primary`.
        hid_space: Option<HidSpaceConfig>,
        /// The keyboard layout the target is set to, `us` (default) or `jis`. It decides which
        /// key types each symbol, so a wrong choice types the wrong characters.
        layout: Option<LayoutConfig>,
        timeout_secs: Option<f64>,
    },
}

/// `"us"` or `"jis"`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutConfig {
    Us,
    Jis,
}

impl From<LayoutConfig> for Layout {
    fn from(c: LayoutConfig) -> Self {
        match c {
            LayoutConfig::Us => Layout::Us,
            LayoutConfig::Jis => Layout::Jis,
        }
    }
}

/// `"primary"`, `"virtual_desktop"`, `"logical_desktop"` or `{ monitor = 1 }`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HidSpaceConfig {
    Primary,
    VirtualDesktop,
    LogicalDesktop,
    Monitor(usize),
}

impl From<HidSpaceConfig> for computer_use_core::HidSpace {
    fn from(c: HidSpaceConfig) -> Self {
        match c {
            HidSpaceConfig::Primary => Self::Primary,
            HidSpaceConfig::VirtualDesktop => Self::VirtualDesktop,
            HidSpaceConfig::LogicalDesktop => Self::LogicalDesktop,
            HidSpaceConfig::Monitor(i) => Self::Monitor(i),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Config, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// The explicitly named profile, else `default_profile`, else the only profile.
    pub fn profile(&self, name: Option<&str>) -> Result<(&str, &Profile), String> {
        let available = || {
            let names: Vec<&str> = self.profiles.keys().map(String::as_str).collect();
            if names.is_empty() {
                "the configuration defines no profiles".to_string()
            } else {
                format!("available profiles: {}", names.join(", "))
            }
        };
        let name = match (name, &self.default_profile, self.profiles.len()) {
            (Some(n), _, _) => n,
            (None, Some(n), _) => n.as_str(),
            (None, None, 1) => self.profiles.keys().next().expect("one profile"),
            (None, None, _) => {
                return Err(format!(
                    "no profile chosen: pass --profile or set default_profile ({})",
                    available()
                ))
            }
        };
        self.profiles
            .get_key_value(name)
            .map(|(k, v)| (k.as_str(), v))
            .ok_or_else(|| format!("unknown profile {name:?} ({})", available()))
    }
}

fn timeout(secs: Option<f64>, what: &str) -> Result<Option<Duration>, String> {
    match secs {
        None => Ok(None),
        Some(s) if s.is_finite() && s > 0.0 => Ok(Some(Duration::from_secs_f64(s))),
        Some(s) => Err(format!("{what}: timeout_secs must be positive, got {s}")),
    }
}

fn start_timeout(secs: Option<f64>, what: &str) -> Result<Option<Duration>, String> {
    match secs {
        None => Ok(None),
        Some(s) if s.is_finite() && s > 0.0 => Ok(Some(Duration::from_secs_f64(s))),
        Some(s) => Err(format!(
            "{what}: start_timeout_secs must be positive, got {s}"
        )),
    }
}

fn non_empty(command: &[String], what: &str) -> Result<(), String> {
    if command.first().is_none_or(|program| program.is_empty()) {
        return Err(format!("{what}: command must name a program"));
    }
    Ok(())
}

impl Profile {
    /// Builds the server with this profile's backends.
    pub fn build(&self) -> Result<ComputerUse, String> {
        let capture = match &self.capture {
            CaptureConfig::Command {
                command,
                list_command,
                timeout_secs: t,
            } => {
                non_empty(command, "capture")?;
                let mut capture = CommandCapture::new(command.clone());
                if let Some(list) = list_command {
                    non_empty(list, "capture list_command")?;
                    capture = capture.list_command(list.clone());
                }
                if let Some(t) = timeout(*t, "capture")? {
                    capture = capture.timeout(t);
                }
                Arc::new(capture) as Arc<dyn CaptureBackend>
            }
            CaptureConfig::Session {
                command,
                timeout_secs: t,
                start_timeout_secs: st,
            } => {
                non_empty(command, "capture")?;
                let mut capture = SessionCapture::new(command.clone());
                if let Some(t) = timeout(*t, "capture")? {
                    capture = capture.timeout(t);
                }
                if let Some(t) = start_timeout(*st, "capture")? {
                    capture = capture.start_timeout(t);
                }
                Arc::new(capture) as Arc<dyn CaptureBackend>
            }
        };
        let input = build_input(&self.input, &capture)?;
        let policy = self.safety.policy().map_err(|e| format!("safety: {e}"))?;
        let windows: Option<Arc<dyn crate::safety::WindowSource>> = if policy
            .allow_windows
            .is_empty()
        {
            None
        } else {
            let command = match (&self.safety.window_command, &self.input) {
                    (Some(command), _) => command.clone(),
                    (None, InputConfig::Sendinput { command, .. }) => {
                        let mut command = command.clone();
                        command.push("foreground".into());
                        command
                    }
                    (None, _) => {
                        return Err("safety: allow_windows needs window_command for this input backend (it cannot see the focused window itself)".into())
                    }
                };
            non_empty(&command, "safety window_command")?;
            Some(Arc::new(CommandWindows::new(command)))
        };
        // Every backend, the default and the alternatives, gets its own guard with the same policy
        // (the limits count per backend; the stop file, the blocked keys and the allowed windows
        // are the same for all).
        let guard = |input: Arc<dyn InputBackend>| -> Result<Arc<dyn InputBackend>, String> {
            let mut safe = SafeInput::new(input, policy.clone(), Arc::new(SystemClock::default()))
                .map_err(|e| format!("safety: {e}"))?;
            if let Some(windows) = &windows {
                safe = safe.with_window_source(windows.clone());
            }
            Ok(Arc::new(safe))
        };
        let input = guard(input)?;
        let mut alternatives = Vec::new();
        for (name, config) in &self.input_alternatives {
            if name.is_empty() || name == "default" {
                return Err(format!(
                    "input_alternatives: {name:?} is not a usable name (`default` is the profile's own input)"
                ));
            }
            let built = build_input(config, &capture)
                .map_err(|e| format!("input_alternatives.{name}: {e}"))?;
            alternatives.push((name.clone(), guard(built)?));
        }
        let max_long_edge = self.max_long_edge.unwrap_or(DEFAULT_MAX_LONG_EDGE);
        if max_long_edge == 0 {
            return Err("max_long_edge must be at least 1".into());
        }
        let confirm_keys = self
            .safety
            .confirm_keys()
            .map_err(|e| format!("safety: {e}"))?;
        let mut server = ComputerUse::new(capture, input)
            .with_max_long_edge(max_long_edge)
            .with_confirm_keys(confirm_keys)
            .with_blocked_keys(policy.blocked_keys);
        for (name, input) in alternatives {
            server = server.with_alternative(&name, input);
        }
        let ime_command = match (&self.ime_command, &self.input) {
            (Some(command), _) => Some(command.clone()),
            (None, InputConfig::Sendinput { command, .. }) => {
                let mut command = command.clone();
                command.push("ime".into());
                Some(command)
            }
            (None, _) => None,
        };
        if let Some(command) = ime_command {
            non_empty(&command, "ime_command")?;
            server = server.with_ime_source(Arc::new(CommandIme::new(command)));
        }
        let window_list_command = match (&self.window_list_command, &self.input) {
            (Some(command), _) => Some(command.clone()),
            (None, InputConfig::Sendinput { command, .. }) => {
                let mut command = command.clone();
                command.push("windows".into());
                Some(command)
            }
            (None, _) => None,
        };
        if let Some(command) = window_list_command {
            non_empty(&command, "window_list_command")?;
            server = server.with_window_lister(Arc::new(CommandWindowList::new(command)));
        }
        if let Some(command) = &self.accessibility_command {
            non_empty(command, "accessibility_command")?;
            server =
                server.with_accessibility(Arc::new(CommandAccessibility::new(command.clone())));
        }
        Ok(server)
    }
}

/// Builds one input backend from its configuration.
fn build_input(
    config: &InputConfig,
    capture: &Arc<dyn CaptureBackend>,
) -> Result<Arc<dyn InputBackend>, String> {
    let input: Arc<dyn InputBackend> = match config {
        InputConfig::None => Arc::new(NoInput),
        InputConfig::Sendinput {
            command,
            timeout_secs: t,
        } => {
            non_empty(command, "input")?;
            let mut input = CommandInput::sendinput(command.clone());
            if let Some(t) = timeout(*t, "input")? {
                input = input.timeout(t);
            }
            Arc::new(input)
        }
        InputConfig::Session {
            command,
            timeout_secs: t,
            start_timeout_secs: st,
        } => {
            non_empty(command, "input")?;
            let mut input = SessionInput::new(command.clone());
            if let Some(t) = timeout(*t, "input")? {
                input = input.timeout(t);
            }
            if let Some(t) = start_timeout(*st, "input")? {
                input = input.start_timeout(t);
            }
            Arc::new(input)
        }
        InputConfig::HidSerial {
            port,
            hid_space,
            layout,
            timeout_secs: t,
        } => {
            if port.is_empty() {
                return Err("input: port must name a serial port".into());
            }
            let mut client = HidClient::serial(port.clone());
            if let Some(t) = timeout(*t, "input")? {
                client = client.timeout(t);
            }
            let space = hid_space.map_or(computer_use_core::HidSpace::Primary, Into::into);
            Arc::new(
                HidInput::new(client, capture.clone(), space)
                    .with_layout(layout.map_or(Layout::Us, Into::into)),
            )
        }
    };
    Ok(input)
}

/// `$XDG_CONFIG_HOME` or `~/.config` (`%APPDATA%` on Windows), then
/// `hid-computer-use-mcp/config.toml`. The environment is passed in so it can be tested.
pub fn default_config_path(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let base = env("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env("HOME")
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
        .or_else(|| env("APPDATA").filter(|s| !s.is_empty()).map(PathBuf::from))?;
    Some(base.join("hid-computer-use-mcp").join("config.toml"))
}

#[cfg(test)]
mod tests;
