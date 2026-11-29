//! A [`WindowSource`] that runs a helper command printing the focused window as JSON, such as
//! `input.exe foreground` on Windows: `{"pid":1,"path":"C:\\...\\notepad.exe","title":"..."}`,
//! or `null` when no window has the focus.

use std::time::Duration;

use computer_use_core::{Error, Result};
use input_command::{CommandRunner, ProcessRunner};
use serde_json::Value;

use crate::safety::{Window, WindowSource};

const TIMEOUT: Duration = Duration::from_secs(5);

pub struct CommandWindows<R = ProcessRunner> {
    command: Vec<String>,
    runner: R,
}

impl CommandWindows {
    pub fn new(command: Vec<String>) -> Self {
        Self::with_runner(command, ProcessRunner)
    }
}

impl<R: CommandRunner> CommandWindows<R> {
    pub fn with_runner(command: Vec<String>, runner: R) -> Self {
        Self { command, runner }
    }
}

fn parse(stdout: &[u8]) -> Result<Option<Window>> {
    let value: Value = serde_json::from_slice(stdout)
        .map_err(|e| Error::Backend(format!("the window command printed invalid JSON: {e}")))?;
    if value.is_null() {
        return Ok(None);
    }
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Backend("the window command's JSON has no title".into()))?;
    Ok(Some(Window {
        exe: value.get("path").and_then(Value::as_str).map(str::to_owned),
        title: title.to_owned(),
    }))
}

impl<R: CommandRunner> WindowSource for CommandWindows<R> {
    fn foreground(&self) -> Result<Option<Window>> {
        let out = self.runner.run(&self.command, TIMEOUT)?;
        if !out.success {
            return Err(Error::Backend(format!(
                "the window command failed: {}",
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

    fn source(stdout: &str, success: bool) -> CommandWindows<Fake> {
        CommandWindows::with_runner(
            vec!["input".into(), "foreground".into()],
            Fake(Output {
                stdout: stdout.as_bytes().to_vec(),
                stderr: "boom".into(),
                success,
                code: Some(i32::from(!success)),
            }),
        )
    }

    #[test]
    fn parses_a_window() {
        let w = source(
            r#"{"pid":7,"path":"C:\\Windows\\notepad.exe","title":"a.txt"}"#,
            true,
        )
        .foreground()
        .unwrap()
        .unwrap();
        assert_eq!(w.exe.as_deref(), Some(r"C:\Windows\notepad.exe"));
        assert_eq!(w.title, "a.txt");
    }

    #[test]
    fn unreadable_path_and_no_window() {
        let w = source(r#"{"pid":7,"path":null,"title":"x"}"#, true)
            .foreground()
            .unwrap()
            .unwrap();
        assert_eq!(w.exe, None);
        assert_eq!(source("null", true).foreground().unwrap(), None);
    }

    #[test]
    fn failures_are_errors() {
        assert!(source("", true).foreground().is_err());
        assert!(source("{}", true).foreground().is_err());
        assert!(source("null", false).foreground().is_err());
    }
}
