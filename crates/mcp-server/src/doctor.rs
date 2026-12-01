//! The `doctor` tool: one read-only look at whether this setup works, so that a profile that does
//! not behave can be told apart from a model that is confused. Nothing is typed, moved or clicked:
//! each part is asked only what it can say about itself (a ping to the device, a window list, a
//! one-node tree, the state of the stop file). The capture is the one thing that is really done:
//! the smallest monitor is grabbed once and the picture is dropped, because a list of monitors says
//! nothing about a screenshot permission that was declined.

use std::sync::Arc;

use computer_use_core::{
    AccessibilityBackend, Check, Health, InputBackend, Monitor, MonitorReach, UiRequest,
};
use serde_json::{json, Value};

use crate::ComputerUse;

impl ComputerUse {
    /// Every check, in a fixed order: capture, the default input, the alternatives, then the helpers
    /// on the target. The slow ones (a helper command can take its whole timeout) run side by side.
    pub(crate) fn run_checks(&self) -> Vec<Check> {
        let mut checks = Vec::new();
        let monitors = match self.capture.monitors() {
            Ok(monitors) if monitors.is_empty() => {
                checks.push(Check::fail(
                    "capture",
                    "the capture backend reports no monitor",
                ));
                Vec::new()
            }
            Ok(monitors) => {
                checks.push(self.capture_check(&monitors));
                monitors
            }
            Err(e) => {
                checks.push(Check::fail("capture", e.to_string()));
                Vec::new()
            }
        };
        std::thread::scope(|scope| {
            let monitors = &monitors;
            let default_input = scope.spawn(move || input_checks("input", &self.input, monitors));
            let alternatives: Vec<_> = self
                .alternatives
                .iter()
                .map(|(name, input)| {
                    scope.spawn(move || input_checks(&format!("input.{name}"), input, monitors))
                })
                .collect();
            let ime = scope.spawn(|| self.ime_check());
            let windows = scope.spawn(|| self.windows_check());
            let tree = scope.spawn(|| self.tree_check());

            let join = |handle: std::thread::ScopedJoinHandle<'_, Vec<Check>>, name: &str| {
                handle
                    .join()
                    .unwrap_or_else(|_| vec![Check::fail(name, "the check panicked")])
            };
            checks.extend(join(default_input, "input"));
            for handle in alternatives {
                checks.extend(join(handle, "input.alternative"));
            }
            checks.extend(join(ime, "ime"));
            checks.extend(join(windows, "windows"));
            checks.extend(join(tree, "accessibility"));
        });
        checks
    }

    fn ime_check(&self) -> Vec<Check> {
        let Some(source) = &self.ime else {
            return vec![Check::off(
                "ime",
                "ime_state is not set up (no ime_command, and the input is not the sendinput helper)",
            )];
        };
        vec![match source.state() {
            Ok(state) => match state.open {
                Some(open) => Check::ok(
                    "ime",
                    format!(
                        "readable; the IME of the focused window is {}",
                        if open { "on" } else { "off" }
                    ),
                ),
                None => Check::warn("ime", crate::ime::UNKNOWN_HINT),
            },
            Err(e) => Check::fail("ime", e.to_string()),
        }]
    }

    fn windows_check(&self) -> Vec<Check> {
        let Some(lister) = &self.windows else {
            return vec![Check::off(
                "windows",
                "list_windows is not set up (no window_list_command, and the input is not the sendinput helper)",
            )];
        };
        vec![match lister.list() {
            Ok(list) => Check::ok(
                "windows",
                format!("readable; {} windows listed", list.len()),
            ),
            Err(e) => Check::fail("windows", e.to_string()),
        }]
    }

    fn tree_check(&self) -> Vec<Check> {
        let Some(backend) = &self.accessibility else {
            return vec![Check::off(
                "accessibility",
                "ui_tree is not set up (no accessibility_command in the profile)",
            )];
        };
        vec![match one_node(backend.as_ref()) {
            Ok(()) => Check::ok(
                "accessibility",
                "readable (one node of the focused application)",
            ),
            Err(e) => Check::fail("accessibility", e),
        }]
    }
}

/// A read of the smallest tree: enough to know the helper runs and answers in the right shape.
fn one_node(backend: &dyn AccessibilityBackend) -> Result<(), String> {
    let tree = backend
        .snapshot(&UiRequest {
            app: None,
            max_nodes: 1,
        })
        .map_err(|e| e.to_string())?;
    tree.validate().map_err(|e| e.to_string())?;
    if tree.nodes.is_empty() {
        return Err("the helper answers but the tree is empty (no focused application?)".into());
    }
    Ok(())
}

impl ComputerUse {
    /// The monitors are listed; whether a screenshot can be taken is another matter (a Screenshot-portal permission
    /// that was declined, a helper that cannot grab). The smallest monitor, the cheapest to grab, is captured once and
    /// the picture is dropped.
    fn capture_check(&self, monitors: &[Monitor]) -> Check {
        let listed = describe_monitors(monitors);
        let Some(smallest) = monitors
            .iter()
            .min_by_key(|m| u64::from(m.rect.width) * u64::from(m.rect.height))
        else {
            return Check::fail("capture", "the capture backend reports no monitor");
        };
        let started = std::time::Instant::now();
        match self.capture.capture(smallest.index) {
            Ok(picture) => Check::ok(
                "capture",
                format!(
                    "{listed}; monitor {} grabbed ({}x{}, {} KB) in {:.1} s, the picture is dropped",
                    smallest.index,
                    picture.size.width,
                    picture.size.height,
                    picture.png.len() / 1024,
                    started.elapsed().as_secs_f64()
                ),
            ),
            Err(e) => Check::fail(
                "capture",
                format!(
                    "{listed}; but grabbing monitor {} failed: {e}",
                    smallest.index
                ),
            ),
        }
    }
}

fn describe_monitors(monitors: &[Monitor]) -> String {
    let list: Vec<String> = monitors
        .iter()
        .map(|m| {
            format!(
                "{}: {}x{} at ({}, {}){}",
                m.index,
                m.rect.width,
                m.rect.height,
                m.rect.x,
                m.rect.y,
                if m.primary { " primary" } else { "" }
            )
        })
        .collect();
    format!("{} monitor(s): {}", monitors.len(), list.join("; "))
}

/// What the input backend reaches, which monitors it cannot reach, and what it says about itself.
fn input_checks(name: &str, input: &Arc<dyn InputBackend>, monitors: &[Monitor]) -> Vec<Check> {
    let caps = input.capabilities();
    let mut checks = Vec::new();
    // The capabilities call has started the backend if it needed starting: say why it cannot be used.
    if let Some(why) = input.unavailable() {
        checks.push(Check::fail(name, why));
        return checks;
    }
    // A backend that reaches no monitor at all is the look-only one, which says so itself.
    let reaches_nothing = matches!(&caps.monitors, MonitorReach::Only(list) if list.is_empty());
    if !reaches_nothing {
        let unreachable: Vec<String> = monitors
            .iter()
            .filter(|m| !caps.can_reach(m))
            .map(|m| m.index.to_string())
            .collect();
        let detail = format!(
            "pointer {:?}; secure desktop {}; pre-boot {}; needs software on the target {}",
            caps.pointer,
            yes_no(caps.secure_desktop),
            yes_no(caps.pre_boot),
            yes_no(caps.needs_target_software),
        );
        checks.push(if unreachable.is_empty() {
            Check::ok(
                format!("{name}.reach"),
                format!("reaches every monitor; {detail}"),
            )
        } else {
            Check::warn(
                format!("{name}.reach"),
                format!(
                    "cannot reach monitor(s) {}: a click aimed there is refused; {detail}",
                    unreachable.join(", ")
                ),
            )
        });
    }
    for mut check in input.checks() {
        // The default backend's own checks keep their names; an alternative's are told apart.
        if name != "input" {
            check.name = format!("{name}.{}", check.name);
        }
        checks.push(check);
    }
    checks
}

fn yes_no(b: bool) -> &'static str {
    if b {
        "yes"
    } else {
        "no"
    }
}

/// The tool's answer: `ok` is false when any check failed (a warning is not a failure).
pub(crate) fn report(checks: &[Check]) -> Value {
    let failed = checks.iter().filter(|c| c.status == Health::Fail).count();
    let warned = checks.iter().filter(|c| c.status == Health::Warn).count();
    json!({
        "ok": failed == 0,
        "summary": format!("{failed} failed, {warned} warning(s), {} checks", checks.len()),
        "checks": checks,
    })
}
