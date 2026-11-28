//! Runs an external command with a timeout. A trait, so tests can substitute a fake.

use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use computer_use_core::{Error, Result};

/// What a finished command produced.
#[derive(Clone, Debug, Default)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub success: bool,
    pub code: Option<i32>,
}

/// Runs an external command. A trait so tests can substitute a fake.
pub trait CommandRunner: Send + Sync {
    fn run(&self, argv: &[String], timeout: Duration) -> Result<Output>;
}

/// Runs real processes, killing them if they exceed the timeout.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessRunner;

impl CommandRunner for ProcessRunner {
    fn run(&self, argv: &[String], timeout: Duration) -> Result<Output> {
        let (program, args) = argv
            .split_first()
            .ok_or_else(|| Error::Backend("command is empty".into()))?;

        let mut child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Error::Backend(format!("failed to start {program}: {e}")))?;

        // Drain both pipes on threads so a large PNG cannot fill the pipe and
        // deadlock the child while we wait for it to exit.
        let mut out = child.stdout.take().expect("stdout is piped");
        let mut err = child.stderr.take().expect("stderr is piped");
        let out_thread = thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = out.read_to_end(&mut buf);
            buf
        });
        let err_thread = thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = err.read_to_end(&mut buf);
            buf
        });

        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() >= timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Backend(format!(
                        "{program} did not finish within {timeout:?}"
                    )));
                }
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(e) => return Err(Error::Backend(format!("waiting for {program}: {e}"))),
            }
        };

        Ok(Output {
            stdout: out_thread.join().unwrap_or_default(),
            stderr: String::from_utf8_lossy(&err_thread.join().unwrap_or_default()).into_owned(),
            success: status.success(),
            code: status.code(),
        })
    }
}
