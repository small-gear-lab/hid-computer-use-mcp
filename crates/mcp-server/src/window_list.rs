//! The windows of the target machine, for the `list_windows` tool.
//!
//! The HID device cannot focus a window, and a screenshot does not say which windows exist or
//! which one has the focus, so the model looks at this list first. It is read on the target by a
//! helper command (`input.exe windows` on Windows) that prints a JSON array:
//!
//! ```text
//! [{"id":197314,"pid":4321,"title":"Untitled - Notepad","path":"C:\\Windows\\notepad.exe",
//!   "class":"Notepad","bounds":{"x":100,"y":100,"width":800,"height":600},
//!   "focused":true,"minimized":false,"elevated":false}, ...]
//! ```
//!
//! Only `id`, `pid` and `title` are required. Bounds are desktop pixels, and a window that is not
//! anywhere on screen (a minimized one) has none. The order is the helper's own and is not promised
//! to be the z-order.

use std::time::Duration;

use computer_use_core::{Error, Rect, Result};
use input_command::{CommandRunner, ProcessRunner};
use serde::{Deserialize, Serialize};

const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub pid: u32,
    pub title: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub bounds: Option<Rect>,
    #[serde(default)]
    pub focused: bool,
    #[serde(default)]
    pub minimized: bool,
    /// The window's process runs with administrator rights; `None` when that is not known.
    #[serde(default)]
    pub elevated: Option<bool>,
}

impl WindowInfo {
    /// Whether the text is in the title, the executable's file name or the window class (ignoring case).
    pub fn matches(&self, needle: &str) -> bool {
        let needle = needle.to_lowercase();
        let exe = self
            .path
            .as_deref()
            .and_then(|p| p.rsplit(['\\', '/']).next())
            .unwrap_or_default();
        [Some(self.title.as_str()), Some(exe), self.class.as_deref()]
            .into_iter()
            .flatten()
            .any(|field| field.to_lowercase().contains(&needle))
    }
}

pub trait WindowLister: Send + Sync {
    fn list(&self) -> Result<Vec<WindowInfo>>;
}

pub struct CommandWindowList<R = ProcessRunner> {
    command: Vec<String>,
    runner: R,
}

impl CommandWindowList {
    pub fn new(command: Vec<String>) -> Self {
        Self::with_runner(command, ProcessRunner)
    }
}

impl<R: CommandRunner> CommandWindowList<R> {
    pub fn with_runner(command: Vec<String>, runner: R) -> Self {
        Self { command, runner }
    }
}

fn parse(stdout: &[u8]) -> Result<Vec<WindowInfo>> {
    serde_json::from_slice(stdout)
        .map_err(|e| Error::Backend(format!("the window list command printed invalid JSON: {e}")))
}

impl<R: CommandRunner> WindowLister for CommandWindowList<R> {
    fn list(&self) -> Result<Vec<WindowInfo>> {
        let out = self.runner.run(&self.command, TIMEOUT)?;
        if !out.success {
            return Err(Error::Backend(format!(
                "the window list command failed: {}",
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

    fn lister(stdout: &str, success: bool) -> CommandWindowList<Fake> {
        CommandWindowList::with_runner(
            vec!["input".into(), "windows".into()],
            Fake(Output {
                stdout: stdout.as_bytes().to_vec(),
                stderr: "boom".into(),
                success,
                code: Some(i32::from(!success)),
            }),
        )
    }

    #[test]
    fn reads_the_list_and_only_three_fields_are_required() {
        let json = r#"[
            {"id":1,"pid":10,"title":"Untitled - Notepad","path":"C:\\Windows\\notepad.exe","class":"Notepad",
             "bounds":{"x":-100,"y":0,"width":800,"height":600},"focused":true,"minimized":false,"elevated":false},
            {"id":2,"pid":11,"title":"Mail"}
        ]"#;
        let windows = lister(json, true).list().unwrap();
        assert_eq!(windows.len(), 2);
        assert!(windows[0].focused && windows[0].bounds.is_some());
        assert!(!windows[1].focused && windows[1].bounds.is_none() && windows[1].path.is_none());
        assert_eq!(lister("[]", true).list().unwrap(), vec![]);
    }

    #[test]
    fn failures_and_garbage_are_errors() {
        for (stdout, success) in [
            ("", true),
            ("null", true),
            ("{}", true),
            ("[{}]", true),
            ("[]", false),
        ] {
            assert!(
                lister(stdout, success).list().is_err(),
                "{stdout:?} {success}"
            );
        }
    }

    #[test]
    fn a_window_matches_by_title_executable_or_class_but_not_by_directory() {
        let window = WindowInfo {
            id: 1,
            pid: 1,
            title: "Untitled - Notepad".into(),
            path: Some(r"C:\Windows\System32\notepad.exe".into()),
            class: Some("Notepad".into()),
            bounds: None,
            focused: false,
            minimized: false,
            elevated: None,
        };
        assert!(window.matches("UNTITLED"));
        assert!(window.matches("notepad.exe"));
        assert!(window.matches("notepad"));
        assert!(!window.matches("system32"), "the directory is not the app");
        assert!(!window.matches("calc"));
    }
}
