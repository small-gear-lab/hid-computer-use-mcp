use std::sync::Mutex;

use computer_use_core::{Error, Key, KeyCombo, Modifier};

use super::*;

struct Fake {
    result: Mutex<Output>,
    calls: Mutex<Vec<Vec<String>>>,
}

impl Fake {
    fn ok() -> Self {
        Self::returning(Output {
            success: true,
            code: Some(0),
            ..Output::default()
        })
    }
    fn returning(out: Output) -> Self {
        Self {
            result: Mutex::new(out),
            calls: Mutex::new(Vec::new()),
        }
    }
    fn calls(&self) -> Vec<Vec<String>> {
        self.calls.lock().unwrap().clone()
    }
}

impl CommandRunner for &Fake {
    fn run(&self, argv: &[String], _: Duration) -> Result<Output> {
        self.calls.lock().unwrap().push(argv.to_vec());
        Ok(self.result.lock().unwrap().clone())
    }
}

fn backend(fake: &Fake) -> CommandInput<&Fake> {
    CommandInput::with_runner(vec!["input.exe".into()], sendinput_capabilities(), fake)
}

fn args(fake: &Fake) -> Vec<String> {
    let calls = fake.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0][0], "input.exe");
    calls[0][1..].to_vec()
}

#[test]
fn move_passes_desktop_coordinates_including_negative_ones() {
    let fake = Fake::ok();
    backend(&fake)
        .mouse_move(Point { x: 3840, y: -433 })
        .unwrap();
    assert_eq!(args(&fake), ["move", "3840", "-433"]);
}

#[test]
fn click_and_button_arguments() {
    let fake = Fake::ok();
    backend(&fake).mouse_click(MouseButton::Right, 2).unwrap();
    assert_eq!(args(&fake), ["click", "--button", "right", "--count", "2"]);

    let fake = Fake::ok();
    backend(&fake)
        .mouse_button(MouseButton::Left, true)
        .unwrap();
    assert_eq!(args(&fake), ["button", "left", "down"]);

    let fake = Fake::ok();
    backend(&fake)
        .mouse_button(MouseButton::Middle, false)
        .unwrap();
    assert_eq!(args(&fake), ["button", "middle", "up"]);
}

#[test]
fn scroll_arguments() {
    let fake = Fake::ok();
    backend(&fake).scroll(-1, 3).unwrap();
    assert_eq!(args(&fake), ["scroll", "-1", "3"]);
}

#[test]
fn keys_are_sent_in_the_canonical_form() {
    let fake = Fake::ok();
    let combo = KeyCombo {
        modifiers: vec![Modifier::Ctrl, Modifier::Shift],
        key: Key::Char('t'),
    };
    backend(&fake).key(&combo).unwrap();
    assert_eq!(args(&fake), ["key", "--", "ctrl+shift+t"]);
}

#[test]
fn text_is_passed_as_one_argument_after_a_separator() {
    let fake = Fake::ok();
    backend(&fake).type_text("-rf \"a b\"\n日本語").unwrap();
    assert_eq!(args(&fake), ["type", "--", "-rf \"a b\"\n日本語"]);
}

#[test]
fn empty_text_runs_nothing() {
    let fake = Fake::ok();
    backend(&fake).type_text("").unwrap();
    assert!(fake.calls().is_empty());
}

#[test]
fn a_failing_helper_reports_status_and_stderr() {
    let fake = Fake::returning(Output {
        stderr: "SendInput sent 0 of 2 events\n".into(),
        success: false,
        code: Some(1),
        ..Output::default()
    });
    let err = backend(&fake)
        .mouse_click(MouseButton::Left, 1)
        .unwrap_err();
    let msg = err.to_string();
    assert!(matches!(err, Error::Backend(_)));
    assert!(
        msg.contains("status 1") && msg.contains("SendInput sent 0"),
        "{msg}"
    );
}

#[test]
fn sendinput_reaches_every_monitor_but_not_the_secure_desktop() {
    let caps = CommandInput::sendinput(vec!["input.exe".into()]).capabilities();
    assert_eq!(caps.monitors, MonitorReach::All);
    assert!(!caps.secure_desktop && !caps.pre_boot);
    assert!(caps.needs_target_software);
}

#[cfg(unix)]
#[test]
fn a_missing_helper_is_reported() {
    let b = CommandInput::sendinput(vec!["/nonexistent/input.exe".into()]);
    let msg = b.mouse_move(Point { x: 0, y: 0 }).unwrap_err().to_string();
    assert!(msg.contains("failed to start"), "{msg}");
}

/// Needs the real helpers and moves the pointer (it is put back afterwards). Targets are
/// the corner and centre of every monitor reported by capture.exe:
/// `INPUT_EXE=.../input.exe CAPTURE_EXE=.../capture.exe cargo test -p input-command -- --ignored`
#[cfg(unix)]
#[test]
#[ignore = "moves the real pointer (set INPUT_EXE and CAPTURE_EXE)"]
fn real_input_exe_moves_the_pointer_exactly() {
    use capture_command::CommandCapture;
    use computer_use_core::CaptureBackend;

    let exe = std::env::var("INPUT_EXE").expect("set INPUT_EXE");
    let capture_exe = std::env::var("CAPTURE_EXE").expect("set CAPTURE_EXE");
    let monitors = CommandCapture::new(vec![capture_exe.clone()])
        .list_command(vec![capture_exe, "--list".into()])
        .monitors()
        .unwrap();

    let cursor = || {
        let out = ProcessRunner
            .run(&[exe.clone(), "cursor".into()], Duration::from_secs(10))
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        // {"x":1,"y":2}
        let num = |key: &str| -> i32 {
            let rest = &text[text.find(key).unwrap() + key.len()..];
            rest.split(|c: char| c != '-' && !c.is_ascii_digit())
                .find(|s| !s.is_empty())
                .unwrap()
                .parse()
                .unwrap()
        };
        Point {
            x: num("\"x\""),
            y: num("\"y\""),
        }
    };

    let backend = CommandInput::sendinput(vec![exe.clone()]);
    let original = cursor();
    let mut failures = Vec::new();
    for m in &monitors {
        let r = m.rect;
        let targets = [
            Point { x: r.x, y: r.y },
            Point {
                x: r.x + r.width as i32 / 2,
                y: r.y + r.height as i32 / 2,
            },
            Point {
                x: r.x + r.width as i32 - 1,
                y: r.y + r.height as i32 - 1,
            },
        ];
        for to in targets {
            backend.mouse_move(to).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            let got = cursor();
            eprintln!("monitor {} move {to:?} -> {got:?}", m.index);
            if got != to {
                failures.push((m.index, to, got));
            }
        }
    }
    backend.mouse_move(original).unwrap();
    assert!(
        failures.is_empty(),
        "pointer did not land exactly: {failures:?}"
    );
}
