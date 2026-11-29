//! A test with a real device on a real Windows desktop: input reaches the window the allow list
//! names and is refused while another window has the focus. It needs the USB HID device, `input.exe`
//! and PowerShell, and it types into a throw-away window, so it is ignored by default:
//!
//! ```text
//! HID_SERIAL_PORT=COM5 INPUT_EXE=C:\path\to\input.exe cargo test -p computer-use-mcp --test real_window -- --ignored --nocapture
//! ```
//!
//! `HELLO` is typed, and the pointer is moved onto the window's button and clicks it once; both only
//! while the allow list accepts the foreground window.

#![cfg(windows)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use computer_use_core::mock::{sample_monitors, MockCapture};
use computer_use_core::{Error, HidSpace, InputBackend, MouseButton, Point};
use computer_use_mcp::foreground::CommandWindows;
use computer_use_mcp::safety::{SafeInput, SafetyPolicy, SystemClock, WindowRule};
use hid_serial::{HidClient, HidInput};

const WINDOW_SCRIPT: &str = include_str!("../../../scripts/hid-test-window.ps1");

#[test]
#[ignore = "needs the USB HID device, input.exe and PowerShell (set HID_SERIAL_PORT and INPUT_EXE)"]
fn input_reaches_only_the_allowed_window() {
    let port = std::env::var("HID_SERIAL_PORT").expect("set HID_SERIAL_PORT");
    let input_exe = std::env::var("INPUT_EXE").expect("set INPUT_EXE");

    // The script goes to a temporary directory: PowerShell will not run a script from a network path.
    let dir = std::env::temp_dir().join(format!("hid-test-window-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("hid-test-window.ps1");
    std::fs::File::create(&script)
        .and_then(|mut f| f.write_all(WINDOW_SCRIPT.as_bytes()))
        .unwrap();

    let mut window = Command::new("powershell.exe")
        .args(["-NoProfile", "-File"])
        .arg(&script)
        .stdout(Stdio::piped())
        .spawn()
        .expect("start PowerShell");
    let mut lines = BufReader::new(window.stdout.take().unwrap()).lines();
    // Anything before the "ready" line is noise of PowerShell's; skip it.
    let ready = loop {
        let line = lines
            .next()
            .expect("the window never said it was ready")
            .unwrap();
        if line.contains("ready") {
            break line;
        }
    };
    let field = |name: &str| -> i32 {
        let rest = &ready[ready.find(name).expect(name) + name.len()..];
        let digits: String = rest
            .trim_start_matches(|c: char| !c.is_ascii_digit() && c != '-')
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        digits.parse().expect(name)
    };
    let (bx, by) = (field("\"bx\""), field("\"by\""));
    std::thread::sleep(Duration::from_millis(800));

    let device = HidInput::new(
        HidClient::serial(port),
        Arc::new(MockCapture::new(sample_monitors())),
        HidSpace::Primary,
    );
    let policy = SafetyPolicy {
        allow_windows: vec![WindowRule {
            exe: None,
            title: Some("hid-test-window".into()),
        }],
        max_per_second: 0,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    };
    let safe = SafeInput::new(Arc::new(device), policy, Arc::new(SystemClock::default()))
        .unwrap()
        .with_window_source(Arc::new(CommandWindows::new(vec![
            input_exe,
            "foreground".into(),
        ])));

    // The test window has the focus: this goes through.
    safe.type_text("HELLO")
        .expect("typing into the allowed window");

    // The pointer goes onto the button (the window sits on the primary monitor) and clicks it.
    safe.mouse_move(Point { x: bx, y: by })
        .expect("moving into the allowed window");
    safe.mouse_click(MouseButton::Left, 1)
        .expect("clicking in the allowed window");

    // Another window takes the focus: the same call is refused, and nothing is sent.
    let mut other = Command::new("notepad.exe").spawn().expect("start Notepad");
    std::thread::sleep(Duration::from_millis(1500));
    let refused = safe.type_text("NOPE");
    let _ = other.kill();
    let _ = other.wait();
    match refused {
        Err(Error::Blocked(message)) => {
            assert!(message.contains("allow_windows"), "{message}");
            eprintln!("refused as expected: {message}");
        }
        other => panic!("expected a refusal while Notepad has the focus, got {other:?}"),
    }

    // What the text box holds at the end: what was typed while it was allowed, and nothing else.
    let summary = lines.next().expect("the window's summary").unwrap();
    let _ = window.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(summary.contains("HELLO"), "{summary}");
    assert!(!summary.contains("NOPE"), "{summary}");
    assert!(summary.contains("\"clicks\":1"), "{summary}");
}
