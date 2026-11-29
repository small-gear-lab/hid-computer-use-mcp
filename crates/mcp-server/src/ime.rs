//! The state of the input method editor (IME) of the window that has the keyboard focus, for the
//! `ime_state` tool.
//!
//! Typing Japanese is a matter of keys (`zenkakuhankaku`, `henkan`, `eisu`, ...), and 半角/全角 only
//! toggles the IME, so what a key does depends on the state it finds. This lets the model look first.
//! The state is read on the target machine, like the focused window: the device that types is a
//! keyboard and cannot know. [`CommandIme`] runs a helper command that prints it as JSON, such as
//! `input.exe ime` on Windows: `{"open":true,"conversion":9}`, or `null` when it cannot be read
//! (a window without an IME, an app that keeps its own state).

use std::time::Duration;

use computer_use_core::{Error, Result};
use input_command::{CommandRunner, ProcessRunner};
use serde_json::Value;

const TIMEOUT: Duration = Duration::from_secs(5);

/// Added to an `unknown` answer: what the model can do instead.
pub const UNKNOWN_HINT: &str = "the IME state of this window cannot be read; type a letter and look at the result (zoom): a Japanese IME turns ka into か";

/// What is known about the IME of the focused window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImeState {
    /// The IME is on (typing makes Japanese); `None` when that could not be read.
    pub open: Option<bool>,
    /// The system's raw conversion mode bits (on Windows `IME_CMODE_*`: 0x1 native, 0x2 katakana,
    /// 0x8 full width, 0x10 romaji), when the system gives them.
    pub conversion: Option<u32>,
}

impl ImeState {
    /// What the tool answers: `{"ime":"on"|"off"|"unknown","conversion":n}` (`conversion` only when known).
    pub fn to_json(&self) -> Value {
        let ime = match self.open {
            Some(true) => "on",
            Some(false) => "off",
            None => "unknown",
        };
        let mut json = serde_json::json!({ "ime": ime });
        if self.open.is_none() {
            json["hint"] = UNKNOWN_HINT.into();
        }
        if let Some(conversion) = self.conversion {
            json["conversion"] = conversion.into();
        }
        json
    }
}

/// Where the IME state comes from.
pub trait ImeSource: Send + Sync {
    fn state(&self) -> Result<ImeState>;
}

/// An [`ImeSource`] that runs a helper command printing the state as JSON.
pub struct CommandIme<R = ProcessRunner> {
    command: Vec<String>,
    runner: R,
}

impl CommandIme {
    pub fn new(command: Vec<String>) -> Self {
        Self::with_runner(command, ProcessRunner)
    }
}

impl<R: CommandRunner> CommandIme<R> {
    pub fn with_runner(command: Vec<String>, runner: R) -> Self {
        Self { command, runner }
    }
}

fn parse(stdout: &[u8]) -> Result<ImeState> {
    let value: Value = serde_json::from_slice(stdout)
        .map_err(|e| Error::Backend(format!("the IME command printed invalid JSON: {e}")))?;
    if value.is_null() {
        return Ok(ImeState::default());
    }
    if !value.is_object() {
        return Err(Error::Backend(
            "the IME command's JSON is neither null nor an object".into(),
        ));
    }
    Ok(ImeState {
        open: value.get("open").and_then(Value::as_bool),
        conversion: value
            .get("conversion")
            .and_then(Value::as_u64)
            .and_then(|c| u32::try_from(c).ok()),
    })
}

impl<R: CommandRunner> ImeSource for CommandIme<R> {
    fn state(&self) -> Result<ImeState> {
        let out = self.runner.run(&self.command, TIMEOUT)?;
        if !out.success {
            return Err(Error::Backend(format!(
                "the IME command failed: {}",
                out.stderr.trim()
            )));
        }
        parse(&out.stdout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use input_command::Output;

    struct Fake(Output);
    impl CommandRunner for Fake {
        fn run(&self, _: &[String], _: Duration) -> Result<Output> {
            Ok(self.0.clone())
        }
    }

    fn source(stdout: &str, success: bool) -> CommandIme<Fake> {
        CommandIme::with_runner(
            vec!["input".into(), "ime".into()],
            Fake(Output {
                stdout: stdout.as_bytes().to_vec(),
                stderr: "boom".into(),
                success,
                code: Some(i32::from(!success)),
            }),
        )
    }

    #[test]
    fn parses_on_and_off_with_the_conversion_mode() {
        let on = source(r#"{"open":true,"conversion":25}"#, true)
            .state()
            .unwrap();
        assert_eq!(on.open, Some(true));
        assert_eq!(on.conversion, Some(25));
        let off = source(r#"{"open":false,"conversion":9}"#, true)
            .state()
            .unwrap();
        assert_eq!(off.open, Some(false));
    }

    #[test]
    fn null_means_it_could_not_be_read() {
        assert_eq!(
            source("null", true).state().unwrap(),
            ImeState {
                open: None,
                conversion: None
            }
        );
    }

    #[test]
    fn a_missing_or_odd_field_is_unknown_not_a_guess() {
        assert_eq!(source("{}", true).state().unwrap().open, None);
        assert_eq!(
            source(r#"{"open":"yes"}"#, true).state().unwrap().open,
            None
        );
        assert_eq!(
            source(r#"{"open":true,"conversion":-1}"#, true)
                .state()
                .unwrap()
                .conversion,
            None
        );
    }

    #[test]
    fn failures_are_errors() {
        assert!(source("", true).state().is_err());
        assert!(source("[1]", true).state().is_err());
        assert!(source("null", false).state().is_err());
    }

    #[test]
    fn the_tool_answer_says_on_off_or_unknown() {
        let answer = |open, conversion| ImeState { open, conversion }.to_json();
        assert_eq!(
            answer(Some(true), Some(25)),
            serde_json::json!({"ime": "on", "conversion": 25})
        );
        assert_eq!(answer(Some(false), None), serde_json::json!({"ime": "off"}));
        assert_eq!(
            answer(None, None),
            serde_json::json!({"ime": "unknown", "hint": UNKNOWN_HINT})
        );
        // a conversion mode can come with an unknown state, and the hint stays
        assert_eq!(
            answer(None, Some(9)),
            serde_json::json!({"ime": "unknown", "conversion": 9, "hint": UNKNOWN_HINT})
        );
    }
}
