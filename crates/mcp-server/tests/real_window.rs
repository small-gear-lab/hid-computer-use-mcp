//! Tests with a real device on a real Windows desktop: input reaches the window the allow list names
//! and is refused while another window has the focus. They need the USB HID device, `input.exe` and
//! PowerShell, and they type into and click on a throw-away window, so they are ignored by default:
//!
//! ```text
//! HID_SERIAL_PORT=COM5 INPUT_EXE=C:\path\to\input.exe cargo test -p computer-use-mcp --test real_window -- --ignored --nocapture
//! ```
//!
//! The first test assumes the device's range is the primary monitor's; with the `drivers/mousevdesk`
//! filter installed set `HID_SPACE=virtual_desktop` and `CAPTURE_EXE`. The second test puts the window on a monitor that is not the primary one; it also needs the
//! `drivers/mousevdesk` filter and `CAPTURE_EXE`. `HELLO` is typed, and the pointer is moved onto the
//! window's button and clicks it once, then right-clicks, double-clicks, drags and scrolls on a pad; all of
//! it only while the allow list accepts the foreground window.

#![cfg(windows)]

use std::io::{BufRead, BufReader, Lines, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use computer_use_core::mock::{sample_monitors, MockCapture};
use computer_use_core::{
    Error, HidSpace, InputBackend, KeyCombo, Monitor, MouseButton, Point, Rect,
};
use computer_use_mcp::foreground::CommandWindows;
use computer_use_mcp::safety::{SafeInput, SafetyPolicy, SystemClock, WindowRule};
use hid_serial::{HidClient, HidInput, Layout};

const WINDOW_SCRIPT: &str = include_str!("../../../scripts/hid-test-window.ps1");

/// The throw-away window, started where `origin` says (physical pixels), and the position of its button.
struct TestWindow {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
    dir: std::path::PathBuf,
    button: Point,
    /// The centre of the pad that counts right clicks, double clicks, a drag and the wheel.
    pad: Point,
}

impl TestWindow {
    fn start(origin: Point) -> Self {
        // The script goes to a temporary directory: PowerShell will not run a script from a network path.
        let dir = std::env::temp_dir().join(format!("hid-test-window-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("hid-test-window.ps1");
        std::fs::File::create(&script)
            .and_then(|mut f| f.write_all(WINDOW_SCRIPT.as_bytes()))
            .unwrap();

        let mut child = Command::new("powershell.exe")
            .args(["-NoProfile", "-File"])
            .arg(&script)
            .arg(format!("-X:{}", origin.x))
            .arg(format!("-Y:{}", origin.y))
            .stdout(Stdio::piped())
            .spawn()
            .expect("start PowerShell");
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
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
        let button = Point {
            x: field("\"bx\""),
            y: field("\"by\""),
        };
        let pad = Point {
            x: field("\"px\""),
            y: field("\"py\""),
        };
        std::thread::sleep(Duration::from_millis(800));
        TestWindow {
            child,
            lines,
            dir,
            button,
            pad,
        }
    }

    /// Waits for the window's summary line and cleans up.
    fn summary(mut self) -> String {
        let summary = self.lines.next().expect("the window's summary").unwrap();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
        summary
    }
}

fn safe_input(device: HidInput, input_exe: String) -> SafeInput {
    let policy = SafetyPolicy {
        allow_windows: vec![WindowRule {
            exe: None,
            title: Some("hid-test-window".into()),
        }],
        max_per_second: 0,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    };
    SafeInput::new(Arc::new(device), policy, Arc::new(SystemClock::default()))
        .unwrap()
        .with_window_source(Arc::new(CommandWindows::new(vec![
            input_exe,
            "foreground".into(),
        ])))
}

/// Whether the IME of the window that has the focus is on (`input.exe ime`); `None` if it cannot be read.
fn ime_open() -> Option<bool> {
    let exe = std::env::var("INPUT_EXE").expect("INPUT_EXE names input.exe");
    let out = Command::new(exe)
        .arg("ime")
        .output()
        .expect("input.exe ime");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    json["open"].as_bool()
}

/// The process IDs of the Notepad windows that are open now.
fn notepad_pids() -> Vec<u32> {
    let out = Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq Notepad.exe", "/FO", "CSV", "/NH"])
        .output()
        .expect("tasklist");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.split(',').nth(1))
        .filter_map(|pid| pid.trim_matches('"').parse().ok())
        .collect()
}

/// Closes the Notepad windows that were not there in `before`. Windows 11's Notepad keeps running
/// after the `notepad.exe` that started it has been killed, so the window has to be closed by its own
/// process; one the person had open already is left alone. The close is asked for first (an empty
/// untitled tab then leaves nothing behind) and forced only if the process is still there after a few
/// seconds: a force-killed Notepad keeps its session on disk and opens those windows again, empty ones
/// and typed text included, the next time it starts (four stacked windows once came from that).
fn close_notepads_opened_since(before: &[u32]) {
    std::thread::sleep(Duration::from_millis(500));
    let ours = || -> Vec<u32> {
        notepad_pids()
            .into_iter()
            .filter(|p| !before.contains(p))
            .collect()
    };
    for pid in ours() {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string()])
            .output();
    }
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end && !ours().is_empty() {
        std::thread::sleep(Duration::from_millis(250));
    }
    for pid in ours() {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .output();
    }
}

/// Gets the IME of the focused window on or off, whatever it was: 半角/全角 only toggles it, so the state is
/// read after each press and the key is pressed again until it is the wanted one (at most three times: on
/// the unit the first press after ひらがな did nothing). `false` if it never got there or cannot be read.
fn set_ime(safe: &SafeInput, want: bool) -> bool {
    let zenkaku: KeyCombo = "zenkaku".parse().unwrap();
    for _ in 0..3 {
        match ime_open() {
            Some(now) if now == want => return true,
            Some(_) => {
                safe.key(&zenkaku).expect("半角/全角");
                std::thread::sleep(Duration::from_millis(300));
            }
            None => return false,
        }
    }
    ime_open() == Some(want)
}

/// Types into the allowed window, clicks its button, then shows that Notepad in front is refused.
fn exercise(safe: &SafeInput, window: TestWindow) {
    // The test window has the focus: this goes through.
    safe.type_text("HELLO")
        .expect("typing into the allowed window");

    // The Japanese keyboard's own keys, only when the target treats the device as a Japanese keyboard
    // (HID_JIS_KEYS=1, see docs/setup.md): otherwise Windows does not pass 変換, 無変換 and ひらがな on at
    // all. The window records the key codes it receives. On the unit, 無変換 and ひらがな changed the IME's
    // conversion mode (what it types) and left its on/off state alone, and 半角/全角 toggles the on/off
    // state; so that is not assumed but read (`input.exe ime`): the IME is switched on and then off again,
    // by whatever number of presses that takes. It ends off, as the window needs: when the key sequence
    // used to end with the IME on, the window did not count the next click (clicks:0).
    let jis_keys = std::env::var("HID_JIS_KEYS").as_deref() == Ok("1");
    if jis_keys {
        eprintln!("the IME before the keys: {:?}", ime_open());
        for key in ["henkan", "muhenkan", "hiragana"] {
            safe.key(&key.parse::<KeyCombo>().unwrap())
                .unwrap_or_else(|e| panic!("{key}: {e}"));
            std::thread::sleep(Duration::from_millis(300));
        }
        // `None` (the IME cannot be read, an app that keeps its own state): the key codes below are the check.
        for want in [true, false] {
            if ime_open().is_some() {
                assert!(
                    set_ime(safe, want),
                    "the IME did not go {}",
                    if want { "on" } else { "off" }
                );
            }
        }
    }

    // 英数 is a key that sets a state instead of toggling one, if the IME's key settings say so (Google
    // Japanese Input can map it to "turn the IME off"; Microsoft's does something else). That depends on
    // the person's IME settings, so it is only looked at: the IME is switched on, 英数 pressed, and what
    // the IME is then is printed. Not judged.
    if jis_keys && ime_open().is_some() && set_ime(safe, true) {
        safe.key(&"eisu".parse::<KeyCombo>().unwrap())
            .expect("英数");
        std::thread::sleep(Duration::from_millis(300));
        eprintln!("the IME after 英数, from on: {:?}", ime_open());
        assert!(set_ime(safe, false), "the IME did not go off");
    }

    // The pointer goes onto the button and clicks it.
    safe.mouse_move(window.button)
        .expect("moving into the allowed window");
    safe.mouse_click(MouseButton::Left, 1)
        .expect("clicking in the allowed window");

    // On the pad: a right click, a double click, a drag to the right and a scroll down.
    let pad = window.pad;
    let pause = || std::thread::sleep(Duration::from_millis(300));
    safe.mouse_move(pad).expect("moving onto the pad");
    pause();
    safe.mouse_click(MouseButton::Right, 1)
        .expect("right click on the pad");
    pause();
    safe.mouse_click(MouseButton::Left, 2)
        .expect("double click on the pad");
    pause();
    safe.mouse_move(Point {
        x: pad.x - 100,
        y: pad.y,
    })
    .expect("moving to the start of the drag");
    pause();
    safe.mouse_button(MouseButton::Left, true)
        .expect("pressing for the drag");
    safe.mouse_move(Point {
        x: pad.x + 100,
        y: pad.y,
    })
    .expect("dragging");
    safe.mouse_button(MouseButton::Left, false)
        .expect("letting go after the drag");
    pause();
    safe.mouse_move(pad).expect("moving back onto the pad");
    pause();
    safe.scroll(0, 3).expect("scrolling down");
    pause();

    // Another window takes the focus: the same call is refused, and nothing is sent.
    let notepads_before = notepad_pids();
    let mut other = Command::new("notepad.exe").spawn().expect("start Notepad");
    std::thread::sleep(Duration::from_millis(1500));
    let refused = safe.type_text("NOPE");
    let _ = other.kill();
    let _ = other.wait();
    close_notepads_opened_since(&notepads_before);
    match refused {
        Err(Error::Blocked(message)) => {
            assert!(message.contains("allow_windows"), "{message}");
            eprintln!("refused as expected: {message}");
        }
        other => panic!("expected a refusal while Notepad has the focus, got {other:?}"),
    }

    // What the text box holds at the end: what was typed while it was allowed, and nothing else.
    let summary = window.summary();
    assert!(summary.contains("HELLO"), "{summary}");
    assert!(!summary.contains("NOPE"), "{summary}");
    assert!(summary.contains("\"clicks\":1"), "{summary}");
    let counted: serde_json::Value = serde_json::from_str(summary.trim()).expect(&summary);
    assert_eq!(counted["right"], 1, "right clicks: {summary}");
    assert_eq!(counted["doubles"], 1, "double clicks: {summary}");
    let dragged = counted["dragdx"].as_i64().unwrap();
    assert!(
        (190..=210).contains(&dragged),
        "the drag should be about 200 px to the right: {summary}"
    );
    // The Japanese keys: Windows (and the IME, which turns some of them into VK_PROCESSKEY, 229) decides
    // which key codes the text box sees, so only count the key events: HELLO makes 10 (Shift and the
    // letter, five times) and each of the Japanese keys one more (at least four). The codes are printed.
    let keys: Vec<i64> = counted["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap())
        .collect();
    eprintln!("key codes the text box saw: {keys:?}");
    if jis_keys {
        assert!(
            keys.len() >= 10 + 4,
            "the Japanese keys did not all arrive: {summary}"
        );
    }
    // Scrolling down is a negative wheel delta (120 per notch).
    assert!(
        counted["wheel"].as_i64().unwrap() < 0,
        "scrolling down: {summary}"
    );
}

#[test]
#[ignore = "needs the USB HID device, input.exe and PowerShell (set HID_SERIAL_PORT and INPUT_EXE)"]
fn input_reaches_only_the_allowed_window() {
    let port = std::env::var("HID_SERIAL_PORT").expect("set HID_SERIAL_PORT");
    let input_exe = std::env::var("INPUT_EXE").expect("set INPUT_EXE");

    // With the mousevdesk filter installed the device's range spans the whole virtual desktop, so the
    // position has to be worked out for that: set HID_SPACE=virtual_desktop (and CAPTURE_EXE, for the
    // real monitor layout). Without the filter the range is the primary monitor's.
    let (monitors, space) = match std::env::var("HID_SPACE").as_deref() {
        Ok("virtual_desktop") => (
            monitors(&std::env::var("CAPTURE_EXE").expect("set CAPTURE_EXE")),
            HidSpace::VirtualDesktop,
        ),
        _ => (sample_monitors(), HidSpace::Primary),
    };
    let window = TestWindow::start(Point { x: 300, y: 300 });
    let device = HidInput::new(
        HidClient::serial(port),
        Arc::new(MockCapture::new(monitors)),
        space,
    );
    exercise(&safe_input(device, input_exe), window);
}

#[test]
#[ignore = "needs the USB HID device with the mousevdesk driver, two monitors, input.exe, capture.exe and PowerShell"]
fn input_reaches_a_window_on_the_secondary_monitor() {
    let port = std::env::var("HID_SERIAL_PORT").expect("set HID_SERIAL_PORT");
    let input_exe = std::env::var("INPUT_EXE").expect("set INPUT_EXE");
    let capture_exe = std::env::var("CAPTURE_EXE").expect("set CAPTURE_EXE");

    let monitors = monitors(&capture_exe);
    let secondary = monitors
        .iter()
        .find(|m| !m.primary)
        .expect("this test needs a second monitor");
    let window = TestWindow::start(Point {
        x: secondary.rect.x + 300,
        y: secondary.rect.y + 300,
    });
    assert!(
        window.button.x >= secondary.rect.x
            && window.button.x < secondary.rect.x + secondary.rect.width as i32,
        "the window did not open on the secondary monitor: {:?}",
        window.button
    );
    let device = HidInput::new(
        HidClient::serial(port),
        Arc::new(MockCapture::new(monitors.clone())),
        HidSpace::VirtualDesktop,
    );
    exercise(&safe_input(device, input_exe), window);
}

/// Every printable ASCII character is typed on the JIS layout and read back from the window's text box.
/// A HID usage is a key position, so what comes out depends on the target's keyboard type: this needs a
/// target set up as a Japanese (JIS) keyboard (on Windows the keyboard type 7, 106/109 keys). The IME is
/// switched off first, because with it on the keys make kana.
#[test]
#[ignore = "needs the USB HID device, a target whose keyboard is set to JIS, input.exe and PowerShell (set HID_SERIAL_PORT and INPUT_EXE)"]
fn the_jis_symbols_are_typed_as_written() {
    let port = std::env::var("HID_SERIAL_PORT").expect("set HID_SERIAL_PORT");
    let input_exe = std::env::var("INPUT_EXE").expect("set INPUT_EXE");
    let window = TestWindow::start(Point { x: 300, y: 300 });
    let device = HidInput::new(
        HidClient::serial(port),
        Arc::new(MockCapture::new(sample_monitors())),
        HidSpace::Primary,
    )
    .with_layout(Layout::Jis);
    let safe = safe_input(device, input_exe);

    if ime_open().is_some() {
        assert!(set_ime(&safe, false), "the IME did not go off");
    }
    let typed: String = (0x20u8..0x7F).map(char::from).collect();
    safe.type_text(&typed)
        .expect("typing every printable character");

    let summary = window.summary();
    let counted: serde_json::Value = serde_json::from_str(summary.trim()).expect(&summary);
    let text = counted["text"].as_str().expect(&summary);
    eprintln!("typed {typed:?}\n   got {text:?}");
    let got: Vec<char> = text.chars().collect();
    let wrong: Vec<String> = typed
        .chars()
        .enumerate()
        .filter(|(i, want)| got.get(*i) != Some(want))
        .map(|(i, want)| format!("{want:?} (position {i}) came out as {:?}", got.get(i)))
        .collect();
    assert!(
        wrong.is_empty() && got.len() == typed.chars().count(),
        "the JIS layout typed the wrong characters: {wrong:#?}"
    );
}

fn monitors(capture_exe: &str) -> Vec<Monitor> {
    let out = Command::new(capture_exe)
        .arg("--list")
        .output()
        .expect("capture.exe --list");
    let list: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    list.as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let n = |k: &str| m[k].as_i64().unwrap() as i32;
            Monitor {
                index: n("index") as usize,
                name: m["name"].as_str().unwrap().to_string(),
                rect: Rect {
                    x: n("x"),
                    y: n("y"),
                    width: n("width") as u32,
                    height: n("height") as u32,
                },
                scale_factor: m["scale_factor"].as_f64().unwrap(),
                primary: m["primary"].as_bool().unwrap(),
            }
        })
        .collect()
}
