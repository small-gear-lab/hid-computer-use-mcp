//! Safeguards around an input backend: an operation log, rate limits, a list of blocked key
//! combinations and a stop file.
//!
//! [`SafeInput`] wraps any [`InputBackend`], so the HID device and `SendInput` are guarded by
//! the same code, and a refused operation is never sent. Releasing a mouse button is always
//! allowed, so that a limit that trips in the middle of a drag cannot leave a button held down.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use computer_use_core::{
    Capabilities, Check, Error, InputBackend, KeyCombo, MouseButton, Point, Result,
};
use serde_json::{json, Value};

/// Key combinations that need a person's confirmation unless the configuration says otherwise:
/// the ones that end sessions, close windows without asking, or open a way to run arbitrary
/// commands. The confirmation itself is asked by the server (it needs the MCP client); a
/// client that cannot be asked gets a refusal.
pub const DEFAULT_CONFIRM_KEYS: &[&str] = &[
    "ctrl+alt+delete",
    "alt+f4",
    "meta+l",
    "meta+r",
    "ctrl+shift+esc",
];

/// The window that has the keyboard focus on the machine being controlled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// Full path of the executable, `None` if it cannot be read (an elevated process).
    pub exe: Option<String>,
    pub title: String,
}

impl std::fmt::Display for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} \"{}\"",
            self.exe.as_deref().unwrap_or("an unknown program"),
            self.title
        )
    }
}

/// Tells which window has the keyboard focus. An error or `None` (no window, such as a lock
/// screen) makes a guarded operation fail closed when an allow list is set.
pub trait WindowSource: Send + Sync {
    fn foreground(&self) -> Result<Option<Window>>;
}

/// One entry of the window allow list. A window matches when every field that is set matches.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowRule {
    /// The executable's file name, compared without regard to case (`notepad.exe`).
    pub exe: Option<String>,
    /// Text the window title must contain, without regard to case.
    pub title: Option<String>,
}

impl WindowRule {
    pub fn matches(&self, window: &Window) -> bool {
        let exe_ok = self.exe.as_ref().is_none_or(|want| {
            window.exe.as_deref().is_some_and(|path| {
                let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
                name.eq_ignore_ascii_case(want)
            })
        });
        let title_ok = self
            .title
            .as_ref()
            .is_none_or(|want| window.title.to_lowercase().contains(&want.to_lowercase()));
        exe_ok && title_ok
    }
}

pub const DEFAULT_MAX_PER_SECOND: u32 = 20;
pub const DEFAULT_MAX_PER_MINUTE: u32 = 600;

/// A source of time, so tests can move it by hand.
pub trait Clock: Send + Sync {
    /// Milliseconds since the Unix epoch, which never goes backwards within a run.
    fn now_ms(&self) -> u64;
}

/// The system clock, made monotonic: the wall-clock time at start plus elapsed time.
pub struct SystemClock {
    start: Instant,
    epoch_ms: u64,
}

impl Default for SystemClock {
    fn default() -> Self {
        let epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        Self {
            start: Instant::now(),
            epoch_ms,
        }
    }
}

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        self.epoch_ms + self.start.elapsed().as_millis() as u64
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafetyPolicy {
    /// Append one JSON line per operation here (refused ones included).
    pub log: Option<PathBuf>,
    /// Put the typed text in the log. Off by default: it can contain passwords.
    pub log_text: bool,
    /// At most this many operations in any second; 0 means no limit.
    pub max_per_second: u32,
    /// At most this many operations in any minute; 0 means no limit.
    pub max_per_minute: u32,
    /// Always refused, whatever the client says. Wins over a confirmation.
    pub blocked_keys: Vec<KeyCombo>,
    /// While this file exists, every operation except releasing a button is refused.
    pub stop_file: Option<PathBuf>,
    /// When not empty, an operation runs only while the foreground window matches one of
    /// these. Needs a [`WindowSource`]; without one everything is refused.
    pub allow_windows: Vec<WindowRule>,
}

impl Default for SafetyPolicy {
    fn default() -> Self {
        Self {
            log: None,
            log_text: false,
            max_per_second: DEFAULT_MAX_PER_SECOND,
            max_per_minute: DEFAULT_MAX_PER_MINUTE,
            // Nothing is refused outright by default; the risky combinations are confirmed
            // by a person instead (see DEFAULT_CONFIRM_KEYS).
            blocked_keys: Vec::new(),
            stop_file: None,
            allow_windows: Vec::new(),
        }
    }
}

/// Parses key combinations from the setting called `setting`, naming the one that is wrong.
pub fn parse_keys(setting: &str, keys: &[String]) -> std::result::Result<Vec<KeyCombo>, String> {
    keys.iter()
        .map(|k| {
            k.parse::<KeyCombo>()
                .map_err(|e| format!("{setting}: {k:?}: {e}"))
        })
        .collect()
}

/// The default confirmation list, parsed.
pub fn default_confirm_keys() -> Vec<KeyCombo> {
    DEFAULT_CONFIRM_KEYS
        .iter()
        .map(|k| k.parse().expect("the default list is valid"))
        .collect()
}

struct State {
    /// When each admitted operation happened, oldest first, for the last minute.
    recent: VecDeque<u64>,
    log: Option<File>,
}

pub struct SafeInput {
    inner: Arc<dyn InputBackend>,
    policy: SafetyPolicy,
    clock: Arc<dyn Clock>,
    windows: Option<Arc<dyn WindowSource>>,
    state: Mutex<State>,
}

impl SafeInput {
    /// Fails if the log file cannot be opened: running unlogged when a log was asked for
    /// would be the wrong way to fail.
    pub fn new(
        inner: Arc<dyn InputBackend>,
        policy: SafetyPolicy,
        clock: Arc<dyn Clock>,
    ) -> Result<Self> {
        let log = match &policy.log {
            None => None,
            Some(path) => Some(
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path)
                    .map_err(|e| {
                        Error::Backend(format!(
                            "cannot open the operation log {}: {e}",
                            path.display()
                        ))
                    })?,
            ),
        };
        Ok(Self {
            inner,
            policy,
            clock,
            windows: None,
            state: Mutex::new(State {
                recent: VecDeque::new(),
                log,
            }),
        })
    }

    /// Where to ask which window has the focus (used when `allow_windows` is not empty).
    pub fn with_window_source(mut self, source: Arc<dyn WindowSource>) -> Self {
        self.windows = Some(source);
        self
    }

    /// `Some(reason)` when the foreground window is not allowed. Fails closed: a window that
    /// cannot be determined is not allowed.
    fn window_refusal(&self) -> Option<String> {
        if self.policy.allow_windows.is_empty() {
            return None;
        }
        let Some(source) = &self.windows else {
            return Some(
                "allow_windows is set but there is no way to see the foreground window (window_command)"
                    .into(),
            );
        };
        match source.foreground() {
            Err(e) => Some(format!(
                "cannot tell which window has the focus ({e}); allow_windows is set, so nothing is sent"
            )),
            Ok(None) => Some("no window has the focus; allow_windows is set, so nothing is sent".into()),
            Ok(Some(w)) if self.policy.allow_windows.iter().any(|r| r.matches(&w)) => None,
            Ok(Some(w)) => Some(format!(
                "the focused window ({w}) is not in allow_windows; focus an allowed window or change the list in the safety settings"
            )),
        }
    }

    pub fn policy(&self) -> &SafetyPolicy {
        &self.policy
    }

    fn stopped(&self) -> Option<&Path> {
        self.policy.stop_file.as_deref().filter(|p| p.exists())
    }

    /// Whether another operation fits in the rate limits; records it if so.
    fn admit(&self, state: &mut State, now: u64) -> std::result::Result<(), String> {
        while state
            .recent
            .front()
            .is_some_and(|t| now.saturating_sub(*t) >= 60_000)
        {
            state.recent.pop_front();
        }
        let per_minute = self.policy.max_per_minute;
        if per_minute > 0 && state.recent.len() as u32 >= per_minute {
            return Err(format!(
                "rate limit: at most {per_minute} operations per minute (max_per_minute in the safety settings); wait a moment"
            ));
        }
        let per_second = self.policy.max_per_second;
        if per_second > 0 {
            let last_second = state
                .recent
                .iter()
                .rev()
                .take_while(|t| now.saturating_sub(**t) < 1_000)
                .count() as u32;
            if last_second >= per_second {
                return Err(format!(
                    "rate limit: at most {per_second} operations per second (max_per_second in the safety settings); slow down"
                ));
            }
        }
        state.recent.push_back(now);
        Ok(())
    }

    fn write_log(
        &self,
        state: &mut State,
        now: u64,
        op: &str,
        detail: Value,
        outcome: &str,
    ) -> Result<()> {
        let Some(file) = state.log.as_mut() else {
            return Ok(());
        };
        let mut line =
            json!({"ts_ms": now, "op": op, "detail": detail, "result": outcome}).to_string();
        line.push('\n');
        file.write_all(line.as_bytes())
            .and_then(|()| file.flush())
            .map_err(|e| {
                Error::Blocked(format!(
                    "the operation log cannot be written ({e}); refusing to act unlogged"
                ))
            })
    }

    /// Runs one guarded operation. `gated` is false for operations that are always allowed.
    fn guard(
        &self,
        op: &str,
        detail: Value,
        gated: bool,
        key: Option<&KeyCombo>,
        run: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let now = self.clock.now_ms();

        let refusal = if !gated {
            None
        } else if let Some(path) = self.stopped() {
            Some(format!(
                "input is stopped: {} exists. Remove it to resume.",
                path.display()
            ))
        } else if let Some(combo) = key.filter(|c| self.policy.blocked_keys.contains(c)) {
            Some(format!(
                "{combo} is blocked by the safety settings (blocked_keys). Change that list in the profile to allow it."
            ))
        } else if let Some(reason) = self.window_refusal() {
            Some(reason)
        } else {
            self.admit(&mut state, now).err()
        };

        if let Some(reason) = refusal {
            self.write_log(&mut state, now, op, detail, &format!("blocked: {reason}"))?;
            return Err(Error::Blocked(reason));
        }
        // Log before acting, so even an operation that hangs or crashes is on record.
        self.write_log(&mut state, now, op, detail, "attempted")?;
        drop(state);

        let result = run();
        let mut state = self.state.lock().unwrap();
        let outcome = match &result {
            Ok(()) => "ok".to_string(),
            Err(e) => format!("error: {e}"),
        };
        let _ = self.write_log(&mut state, self.clock.now_ms(), op, json!({}), &outcome);
        result
    }
}

impl InputBackend for SafeInput {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    /// What the wrapped backend says: the guard adds no reason of its own to "cannot be used at all".
    fn unavailable(&self) -> Option<String> {
        self.inner.unavailable()
    }

    /// The backend's own checks, then the safeguards that can refuse everything right now.
    fn checks(&self) -> Vec<Check> {
        let mut checks = self.inner.checks();
        if let Some(path) = &self.policy.stop_file {
            checks.push(if path.exists() {
                Check::fail(
                    "safety.stop_file",
                    format!(
                        "the stop file {} exists: every operation is refused until it is removed",
                        path.display()
                    ),
                )
            } else {
                Check::ok(
                    "safety.stop_file",
                    format!("not engaged ({} does not exist)", path.display()),
                )
            });
        }
        if !self.policy.allow_windows.is_empty() {
            checks.push(match self.window_refusal() {
                None => Check::ok(
                    "safety.allow_windows",
                    "the window that has the focus is allowed",
                ),
                // Nothing is sent while this holds, but it changes as soon as another window is focused.
                Some(reason) => Check::warn("safety.allow_windows", reason),
            });
        }
        checks
    }

    fn mouse_move(&self, to: Point) -> Result<()> {
        self.guard(
            "mouse_move",
            json!({"x": to.x, "y": to.y}),
            true,
            None,
            || self.inner.mouse_move(to),
        )
    }

    fn mouse_click(&self, button: MouseButton, count: u8) -> Result<()> {
        self.guard(
            "mouse_click",
            json!({"button": format!("{button:?}"), "count": count}),
            true,
            None,
            || self.inner.mouse_click(button, count),
        )
    }

    fn mouse_button(&self, button: MouseButton, pressed: bool) -> Result<()> {
        // Releasing is always allowed: refusing it could leave the button held down.
        self.guard(
            "mouse_button",
            json!({"button": format!("{button:?}"), "pressed": pressed}),
            pressed,
            None,
            || self.inner.mouse_button(button, pressed),
        )
    }

    fn scroll(&self, dx: i32, dy: i32) -> Result<()> {
        self.guard("scroll", json!({"dx": dx, "dy": dy}), true, None, || {
            self.inner.scroll(dx, dy)
        })
    }

    fn key(&self, combo: &KeyCombo) -> Result<()> {
        self.guard(
            "key",
            json!({"combo": combo.to_string()}),
            true,
            Some(combo),
            || self.inner.key(combo),
        )
    }

    fn type_text(&self, text: &str) -> Result<()> {
        let detail = if self.policy.log_text {
            json!({"chars": text.chars().count(), "text": text})
        } else {
            json!({"chars": text.chars().count()})
        };
        self.guard("type_text", detail, true, None, || {
            self.inner.type_text(text)
        })
    }
}

#[cfg(test)]
mod tests;
