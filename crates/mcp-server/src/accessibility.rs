//! The accessibility backend that runs a helper command, like [`crate::ime::CommandIme`].
//!
//! The helper is started once per snapshot with the request as arguments appended to the
//! configured command, and prints the tree as JSON on stdout:
//!
//! ```text
//! <helper> [--app NAME] --max-nodes N
//! {"nodes":[{"index":0,"role":"window","name":"Settings",
//!            "bounds":{"x":700,"y":400,"width":400,"height":300}}, ...],"truncated":false}
//! ```
//!
//! `nodes[i].index` is `i`, a parent comes before its children, and bounds are desktop pixels
//! (see [`computer_use_core::accessibility`]). Only `index` and `role` are required of a node.

use std::time::Duration;

use computer_use_core::{AccessibilityBackend, Error, Result, UiRequest, UiTree};
use input_command::{CommandRunner, ProcessRunner};

/// Reading a big tree through a platform accessibility API is slow.
const TIMEOUT: Duration = Duration::from_secs(30);

pub struct CommandAccessibility<R = ProcessRunner> {
    command: Vec<String>,
    runner: R,
}

impl CommandAccessibility {
    pub fn new(command: Vec<String>) -> Self {
        Self::with_runner(command, ProcessRunner)
    }
}

impl<R: CommandRunner> CommandAccessibility<R> {
    pub fn with_runner(command: Vec<String>, runner: R) -> Self {
        Self { command, runner }
    }
}

fn parse(stdout: &[u8]) -> Result<UiTree> {
    let tree: UiTree = serde_json::from_slice(stdout).map_err(|e| {
        Error::Backend(format!(
            "the accessibility command printed invalid JSON: {e}"
        ))
    })?;
    tree.validate()?;
    Ok(tree)
}

impl<R: CommandRunner> AccessibilityBackend for CommandAccessibility<R> {
    fn snapshot(&self, request: &UiRequest) -> Result<UiTree> {
        let mut command = self.command.clone();
        if let Some(app) = &request.app {
            command.push("--app".into());
            command.push(app.clone());
        }
        command.push("--max-nodes".into());
        command.push(request.max_nodes.to_string());
        let out = self.runner.run(&command, TIMEOUT)?;
        if !out.success {
            return Err(Error::Backend(format!(
                "the accessibility command failed: {}",
                out.stderr.trim()
            )));
        }
        parse(&out.stdout)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use input_command::Output;

    struct Fake {
        out: Output,
        seen: Mutex<Vec<Vec<String>>>,
    }
    impl CommandRunner for &Fake {
        fn run(&self, command: &[String], _: Duration) -> Result<Output> {
            self.seen.lock().unwrap().push(command.to_vec());
            Ok(self.out.clone())
        }
    }

    fn fake(stdout: &str, success: bool) -> Fake {
        Fake {
            out: Output {
                stdout: stdout.as_bytes().to_vec(),
                stderr: "boom".into(),
                success,
                code: Some(i32::from(!success)),
            },
            seen: Mutex::default(),
        }
    }

    fn request(app: Option<&str>) -> UiRequest {
        UiRequest {
            app: app.map(Into::into),
            max_nodes: 50,
        }
    }

    const TREE: &str = r#"{"nodes":[
        {"index":0,"role":"window","name":"Settings","bounds":{"x":0,"y":0,"width":10,"height":10}},
        {"index":1,"parent":0,"depth":1,"role":"push button","name":"OK","actions":["click"],"states":["enabled"]}
    ],"truncated":true}"#;

    #[test]
    fn reads_a_tree_and_passes_the_request_as_arguments() {
        let f = fake(TREE, true);
        let backend = CommandAccessibility::with_runner(vec!["helper".into(), "tree".into()], &f);
        let tree = backend.snapshot(&request(Some("Settings"))).unwrap();
        assert_eq!(tree.nodes.len(), 2);
        assert!(tree.truncated);
        assert_eq!(tree.nodes[1].actions, vec!["click"]);
        assert_eq!(
            f.seen.lock().unwrap()[0],
            ["helper", "tree", "--app", "Settings", "--max-nodes", "50"]
        );
        backend.snapshot(&request(None)).unwrap();
        assert_eq!(
            f.seen.lock().unwrap()[1],
            ["helper", "tree", "--max-nodes", "50"]
        );
    }

    #[test]
    fn a_tree_whose_indices_do_not_match_is_an_error_not_repaired() {
        let bad = r#"{"nodes":[{"index":1,"role":"window"}]}"#;
        let f = fake(bad, true);
        assert!(CommandAccessibility::with_runner(vec!["h".into()], &f)
            .snapshot(&request(None))
            .is_err());
        let orphan = r#"{"nodes":[{"index":0,"role":"window","parent":0}]}"#;
        let f = fake(orphan, true);
        assert!(CommandAccessibility::with_runner(vec!["h".into()], &f)
            .snapshot(&request(None))
            .is_err());
    }

    #[test]
    fn failures_and_garbage_are_errors() {
        for (stdout, success) in [
            ("", true),
            ("null", true),
            (TREE, false),
            ("{\"nodes\":[{}]}", true),
        ] {
            let f = fake(stdout, success);
            assert!(
                CommandAccessibility::with_runner(vec!["h".into()], &f)
                    .snapshot(&request(None))
                    .is_err(),
                "{stdout:?} {success}"
            );
        }
    }
}
