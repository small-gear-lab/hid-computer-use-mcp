//! The `run_batch` tool: several steps in one call, approved by a person once.
//!
//! Each step is exactly what the tool of that name does (`exec_*` in `lib.rs`), so every safeguard of
//! the input backend applies to it as before: the rate limits, the blocked keys, the stop file, the
//! allowed windows. What the batch changes is how a person is asked:
//!
//! - The model says **what the batch is for** (`intent`) and, for every key combination in it that is
//!   on the confirmation list, **why that key is needed** (`key_purposes`). A confirmation key without a
//!   purpose is refused, and the error names the keys, so the model can say it and call again.
//! - A batch with such keys is put to the person **once**, as a whole: the intent, the list of steps and
//!   the keys with their purposes. A yes lets the batch press those keys without asking again; a no, a
//!   cancel or a client that cannot ask runs nothing.
//! - A blocked key refuses the whole batch before its first step: nothing is run.
//! - What happens after a step fails is the caller's choice (`on_error`): stop there and skip the rest
//!   (the default), or go on.
//!
//! Everything that can be checked without running is checked first, so a batch that is refused has done
//! nothing.

use computer_use_core::{Error, KeyCombo};
use rmcp::{
    model::{CallToolResult, ContentBlock},
    service::RequestContext,
    RoleServer,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    finish, text, Asked, ClickParams, ComputerUse, DragParams, KeyParams, ListWindowsParams,
    MoveParams, ScreenshotParams, ScrollParams, TypeTextParams, UiTreeParams, WaitParams,
    ZoomParams, MAX_WAIT_SECS,
};

/// The most steps one batch may have. More is a script, not a few steps that belong together.
pub const MAX_BATCH_STEPS: usize = 20;

/// The longest the waits and settle times of one batch may add up to, in seconds. A client gives up on
/// a call that takes much longer, and a batch that is cut off is worse than one that is refused.
pub const MAX_BATCH_SECS: f64 = 120.0;

/// The longest `intent` or key purpose, in characters. It is read by a person who is deciding.
const MAX_EXPLANATION_CHARS: usize = 600;

/// One step: the tool to run and the arguments of that tool.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum Step {
    MouseMove(MoveParams),
    Click(ClickParams),
    Drag(DragParams),
    Scroll(ScrollParams),
    TypeText(TypeTextParams),
    Key(KeyParams),
    Wait(WaitParams),
    Screenshot(ScreenshotParams),
    Zoom(ZoomParams),
    UiTree(UiTreeParams),
    ListWindows(ListWindowsParams),
}

impl Step {
    fn tool(&self) -> &'static str {
        match self {
            Step::MouseMove(_) => "mouse_move",
            Step::Click(_) => "click",
            Step::Drag(_) => "drag",
            Step::Scroll(_) => "scroll",
            Step::TypeText(_) => "type_text",
            Step::Key(_) => "key",
            Step::Wait(_) => "wait",
            Step::Screenshot(_) => "screenshot",
            Step::Zoom(_) => "zoom",
            Step::UiTree(_) => "ui_tree",
            Step::ListWindows(_) => "list_windows",
        }
    }

    /// A line for the person who is asked. It does not repeat typed text: it can be a password.
    fn describe(&self) -> String {
        match self {
            Step::MouseMove(p) => format!("move the pointer to ({}, {})", p.x, p.y),
            Step::Click(p) => match (p.element_index, p.x, p.y) {
                (Some(i), _, _) => format!("click element {i} of the UI tree"),
                (None, Some(x), Some(y)) => format!("click at ({x}, {y})"),
                _ => "click where the pointer is".to_string(),
            },
            Step::Drag(p) => format!(
                "drag from ({}, {}) to ({}, {})",
                p.from_x, p.from_y, p.to_x, p.to_y
            ),
            Step::Scroll(p) => format!("scroll by ({}, {})", p.dx.unwrap_or(0), p.dy.unwrap_or(0)),
            Step::TypeText(p) => format!("type {} characters", p.text.chars().count()),
            Step::Key(p) => format!("press {}", p.combo),
            Step::Wait(p) => format!("wait {} s", p.seconds),
            Step::Screenshot(_) => "take a screenshot".to_string(),
            Step::Zoom(_) => "zoom into a region of the screenshot".to_string(),
            Step::UiTree(_) => "read the UI tree".to_string(),
            Step::ListWindows(_) => "list the windows".to_string(),
        }
    }

    /// The seconds this step is declared to take on top of the action itself (a wait, a settle time).
    fn declared_secs(&self) -> f64 {
        match self {
            Step::Wait(p) if p.seconds.is_finite() => p.seconds.max(0.0),
            Step::Wait(_) => 0.0,
            Step::MouseMove(p) => settle(&p.after),
            Step::Click(p) => settle(&p.after),
            Step::Drag(p) => settle(&p.after),
            Step::Scroll(p) => settle(&p.after),
            Step::TypeText(p) => settle(&p.after),
            Step::Key(p) => settle(&p.after),
            _ => 0.0,
        }
    }

    /// The `after` options of an action step, which are checked before anything runs.
    fn after(&self) -> Option<&crate::After> {
        match self {
            Step::MouseMove(p) => Some(&p.after),
            Step::Click(p) => Some(&p.after),
            Step::Drag(p) => Some(&p.after),
            Step::Scroll(p) => Some(&p.after),
            Step::TypeText(p) => Some(&p.after),
            Step::Key(p) => Some(&p.after),
            _ => None,
        }
    }
}

fn settle(after: &crate::After) -> f64 {
    f64::from(after.settle()) / 1000.0
}

/// What to do when a step fails.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    /// Stop at the failed step; the steps after it are not run. The default.
    #[default]
    Stop,
    /// Run the remaining steps anyway.
    Continue,
}

/// Why a key combination is in the batch.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct KeyPurpose {
    /// The key combination, as in the step (`alt+f4`). Spelling and order of the parts do not matter.
    pub key: String,
    /// Why this key is pressed, in a sentence a person can judge, e.g. "close the Notepad window after
    /// saving, to leave the desktop as it was".
    pub purpose: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct BatchParams {
    /// What the whole batch is for, in a sentence or two, written for the person who may be asked to
    /// approve it. Required.
    pub intent: String,
    /// 1 to 20 steps, run in order. Each is `{"tool": "<name>", ...that tool's arguments}` for one of
    /// `mouse_move`, `click`, `drag`, `scroll`, `type_text`, `key`, `wait`, `screenshot`, `zoom`,
    /// `ui_tree`, `list_windows`. Coordinates refer to the latest screenshot at the time the step runs,
    /// so a `screenshot` or `zoom` step changes what the steps after it mean.
    pub steps: Vec<Step>,
    /// What to do after a step fails: `stop` (the default) skips the rest, `continue` runs it anyway.
    /// A failing step is reported either way.
    pub on_error: Option<OnError>,
    /// For every key combination in `steps` that is on the confirmation list, why it is pressed. A
    /// batch with such a key is put to a person once, as a whole, with these explanations; without a
    /// purpose for each such key it is refused (the error names them). Not needed for other keys.
    pub key_purposes: Option<Vec<KeyPurpose>>,
}

/// What became of one step.
enum Outcome {
    Done(Vec<ContentBlock>),
    Failed(String),
    Skipped,
}

fn explanation(what: &str, value: &str) -> Result<String, Error> {
    let value = value.trim();
    if value.is_empty() {
        return Err(Error::InvalidArgument(format!("{what} must not be empty")));
    }
    if value.chars().count() > MAX_EXPLANATION_CHARS {
        return Err(Error::InvalidArgument(format!(
            "{what} must be at most {MAX_EXPLANATION_CHARS} characters"
        )));
    }
    Ok(value.to_string())
}

/// The batch after everything that can be checked without running it.
struct Checked {
    intent: String,
    /// Each key step's parsed combination, `None` for the other steps.
    combos: Vec<Option<KeyCombo>>,
    /// The confirmation keys of the batch with their purposes, in the order they first appear.
    confirm: Vec<(KeyCombo, String)>,
}

impl ComputerUse {
    /// Everything that is checked before a step runs. An error here means nothing was run.
    fn check_batch(&self, p: &BatchParams) -> Result<Checked, Error> {
        let intent = explanation("intent", &p.intent)?;
        if p.steps.is_empty() {
            return Err(Error::InvalidArgument("give at least one step".into()));
        }
        if p.steps.len() > MAX_BATCH_STEPS {
            return Err(Error::InvalidArgument(format!(
                "a batch has at most {MAX_BATCH_STEPS} steps (got {}); split it",
                p.steps.len()
            )));
        }
        let secs: f64 = p.steps.iter().map(Step::declared_secs).sum();
        if secs > MAX_BATCH_SECS {
            return Err(Error::InvalidArgument(format!(
                "the waits and settle times add up to {secs:.0} s; a batch may take at most {MAX_BATCH_SECS:.0} s"
            )));
        }

        let mut combos = Vec::with_capacity(p.steps.len());
        for (i, step) in p.steps.iter().enumerate() {
            let n = i + 1;
            if let Step::Wait(w) = step {
                if !(w.seconds.is_finite() && (0.0..=MAX_WAIT_SECS).contains(&w.seconds)) {
                    return Err(Error::InvalidArgument(format!(
                        "step {n} (wait): seconds must be between 0 and {MAX_WAIT_SECS}"
                    )));
                }
            }
            if let Some(after) = step.after() {
                // The same checks the tool makes before it acts, among them a `via` that does not
                // exist and an `include_tree` that this setup cannot meet.
                after
                    .validate()
                    .and_then(|()| self.backend(after).map(|_| ()))
                    .map_err(|e| prefix(n, step, e))?;
            }
            combos.push(match step {
                Step::Key(k) => Some(
                    k.combo
                        .parse::<KeyCombo>()
                        .map_err(|e| prefix(n, step, e.into()))?,
                ),
                _ => None,
            });
        }

        // A blocked key refuses the whole batch, even the steps before it.
        for (i, combo) in combos.iter().enumerate() {
            if let Some(combo) = combo.as_ref().filter(|c| self.blocked_keys.contains(c)) {
                return Err(Error::Blocked(format!(
                    "step {} presses {combo}, which is blocked; nothing was run",
                    i + 1
                )));
            }
        }

        // The confirmation keys, each of which needs the model to say why.
        let mut purposes: Vec<(KeyCombo, String)> = Vec::new();
        for given in p.key_purposes.iter().flatten() {
            let key = given.key.parse::<KeyCombo>().map_err(|e| {
                Error::InvalidArgument(format!("key_purposes: {:?}: {e}", given.key))
            })?;
            let purpose = explanation(&format!("the purpose of {key}"), &given.purpose)?;
            purposes.push((key, purpose));
        }
        let mut confirm: Vec<(KeyCombo, String)> = Vec::new();
        let mut missing: Vec<String> = Vec::new();
        for combo in combos.iter().flatten() {
            if !self.confirm_keys.contains(combo) || confirm.iter().any(|(c, _)| c == combo) {
                continue;
            }
            match purposes.iter().find(|(k, _)| k == combo) {
                Some((_, purpose)) => confirm.push((combo.clone(), purpose.clone())),
                None => {
                    if !missing.iter().any(|m| *m == combo.to_string()) {
                        missing.push(combo.to_string());
                    }
                }
            }
        }
        if !missing.is_empty() {
            return Err(Error::InvalidArgument(format!(
                "this batch presses {}, which need a person's confirmation; say why each is needed in key_purposes \
                 ([{{\"key\": ..., \"purpose\": ...}}]) and call again. Nothing was run.",
                missing.join(", ")
            )));
        }
        Ok(Checked {
            intent,
            combos,
            confirm,
        })
    }

    /// What the person is shown: the intent, the steps, and the confirmation keys with their reasons.
    fn batch_question(&self, p: &BatchParams, checked: &Checked) -> String {
        let mut message = format!(
            "The model wants to run a batch of {} steps.\n\nWhat it is for: {}\n\nSteps:\n",
            p.steps.len(),
            checked.intent
        );
        for (i, step) in p.steps.iter().enumerate() {
            message.push_str(&format!("{}. {}\n", i + 1, step.describe()));
        }
        message.push_str("\nKeys that need your confirmation, and why the model wants them:\n");
        for (key, purpose) in &checked.confirm {
            message.push_str(&format!("- {key}: {purpose}\n"));
        }
        message.push_str("\nAllow the whole batch?");
        message
    }

    /// Runs a batch. The answer is one result: a JSON summary of every step, then the images the
    /// steps returned. It is an error result when any step failed or was skipped.
    pub(crate) async fn execute_batch(
        &self,
        p: BatchParams,
        ctx: &RequestContext<RoleServer>,
    ) -> CallToolResult {
        let checked = match self.check_batch(&p) {
            Ok(checked) => checked,
            Err(e) => return finish(Err(e)),
        };
        if !checked.confirm.is_empty() {
            let keys: Vec<String> = checked.confirm.iter().map(|(k, _)| k.to_string()).collect();
            let question = self.batch_question(&p, &checked);
            let refused = match self
                .ask_person(ctx, question, "Tick to let the model run this batch")
                .await
            {
                Ok(Asked::Yes) => None,
                Ok(Asked::No) => Some(format!(
                    "the batch was not approved by the person, so nothing was run ({})",
                    keys.join(", ")
                )),
                Ok(Asked::CannotAsk) => Some(format!(
                    "this batch presses {}, which need a person's confirmation, but this MCP client cannot be asked \
                     (it does not support elicitation). Leave the key out of the batch, or remove it from confirm_keys \
                     in the profile's safety settings to allow it without asking. Nothing was run.",
                    keys.join(", ")
                )),
                Ok(Asked::Failed(e)) => Some(format!(
                    "the batch could not be put to the person ({e}), so nothing was run"
                )),
                Err(e) => return finish(Err(e)),
            };
            if let Some(reason) = refused {
                return finish(Err(Error::Blocked(reason)));
            }
        }

        // After the question, and for all the steps: another client's click cannot land in the middle of a batch.
        let _lease = match self.lease().await {
            Ok(lease) => lease,
            Err(e) => return finish(Err(e)),
        };
        let on_error = p.on_error.unwrap_or_default();
        let this = self.clone();
        let steps = p.steps;
        let combos = checked.combos;
        let ran =
            tokio::task::spawn_blocking(move || this.run_steps(steps, combos, on_error)).await;
        match ran {
            Ok(result) => result,
            Err(e) => finish(Err(Error::Backend(format!("backend task failed: {e}")))),
        }
    }

    /// Runs the steps in order (off the async runtime) and builds the answer.
    fn run_steps(
        &self,
        steps: Vec<Step>,
        combos: Vec<Option<KeyCombo>>,
        on_error: OnError,
    ) -> CallToolResult {
        let mut results: Vec<(&'static str, Outcome)> = Vec::with_capacity(steps.len());
        let mut stopped = false;
        for (step, combo) in steps.into_iter().zip(combos) {
            let tool = step.tool();
            if stopped {
                results.push((tool, Outcome::Skipped));
                continue;
            }
            let outcome = match self.run_step(step, combo) {
                Ok(blocks) => Outcome::Done(blocks),
                Err(e) => {
                    stopped = on_error == OnError::Stop;
                    Outcome::Failed(e.to_string())
                }
            };
            results.push((tool, outcome));
        }
        answer(results)
    }

    fn run_step(&self, step: Step, combo: Option<KeyCombo>) -> Result<Vec<ContentBlock>, Error> {
        match step {
            Step::MouseMove(p) => self.exec_mouse_move(p),
            Step::Click(p) => self.exec_click(p),
            Step::Drag(p) => self.exec_drag(p),
            Step::Scroll(p) => self.exec_scroll(p),
            Step::TypeText(p) => self.exec_type_text(p),
            // Parsed, blocked-checked and, where it needed it, approved before the first step.
            Step::Key(p) => match combo {
                Some(combo) => self.press_key(&p.after, &combo),
                None => Err(Error::InvalidArgument("the key was not parsed".into())),
            },
            Step::Wait(p) => self.exec_wait(p),
            Step::Screenshot(p) => self.exec_screenshot(p),
            Step::Zoom(p) => self.exec_zoom(p),
            Step::UiTree(p) => self.exec_ui_tree(p),
            Step::ListWindows(p) => self.exec_list_windows(p),
        }
    }
}

fn prefix(n: usize, step: &Step, e: Error) -> Error {
    match e {
        Error::Blocked(m) => Error::Blocked(format!("step {n} ({}): {m}", step.tool())),
        other => Error::InvalidArgument(format!("step {n} ({}): {other}", step.tool())),
    }
}

/// Splits a step's blocks into the text it said and the images it returned.
fn split(blocks: Vec<ContentBlock>) -> (Vec<String>, Vec<ContentBlock>) {
    let mut texts = Vec::new();
    let mut images = Vec::new();
    for block in blocks {
        match serde_json::to_value(&block) {
            Ok(v) if v["type"] == "text" => {
                texts.push(v["text"].as_str().unwrap_or_default().to_string())
            }
            _ => images.push(block),
        }
    }
    (texts, images)
}

/// The summary of every step, then the images in step order, each after a line saying whose it is.
fn answer(results: Vec<(&'static str, Outcome)>) -> CallToolResult {
    let (mut done, mut failed, mut skipped) = (0, 0, 0);
    let mut steps: Vec<Value> = Vec::new();
    let mut images: Vec<ContentBlock> = Vec::new();
    for (i, (tool, outcome)) in results.into_iter().enumerate() {
        let n = i + 1;
        match outcome {
            Outcome::Done(blocks) => {
                done += 1;
                let (texts, pictures) = split(blocks);
                steps.push(json!({"step": n, "tool": tool, "status": "done", "output": texts}));
                if !pictures.is_empty() {
                    images.extend(text(format!("step {n} ({tool}):")));
                    images.extend(pictures);
                }
            }
            Outcome::Failed(error) => {
                failed += 1;
                steps.push(json!({"step": n, "tool": tool, "status": "failed", "error": error}));
            }
            Outcome::Skipped => {
                skipped += 1;
                steps.push(json!({"step": n, "tool": tool, "status": "skipped"}));
            }
        }
    }
    let summary = json!({
        "ok": failed == 0 && skipped == 0,
        "done": done,
        "failed": failed,
        "skipped": skipped,
        "steps": steps,
    });
    let mut content = text(summary.to_string());
    content.extend(images);
    if failed == 0 && skipped == 0 {
        CallToolResult::success(content)
    } else {
        CallToolResult::error(content)
    }
}
