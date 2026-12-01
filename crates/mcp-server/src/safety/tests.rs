use std::sync::atomic::{AtomicU64, Ordering};

use computer_use_core::mock::{InputEvent, MockInput};
use computer_use_core::{Error, Key, KeyCombo, Modifier};
use serde_json::Value;

use super::*;

struct FakeClock(AtomicU64);

impl FakeClock {
    fn new() -> Arc<Self> {
        Arc::new(Self(AtomicU64::new(1_000_000)))
    }
    fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl Clock for Arc<FakeClock> {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct Rig {
    safe: SafeInput,
    mock: Arc<MockInput>,
    clock: Arc<FakeClock>,
}

fn rig(policy: SafetyPolicy) -> Rig {
    let mock = Arc::new(MockInput::reaching_all());
    let clock = FakeClock::new();
    let safe = SafeInput::new(mock.clone(), policy, Arc::new(clock.clone())).unwrap();
    Rig { safe, mock, clock }
}

fn unlimited() -> SafetyPolicy {
    SafetyPolicy {
        max_per_second: 0,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    }
}

/// Unlimited, with the keys that used to be refused by default refused explicitly.
fn blocking() -> SafetyPolicy {
    SafetyPolicy {
        blocked_keys: default_confirm_keys(),
        ..unlimited()
    }
}

fn combo(s: &str) -> KeyCombo {
    s.parse().unwrap()
}

fn at(x: i32) -> Point {
    Point { x, y: 0 }
}

fn blocked(r: Result<()>) -> String {
    match r {
        Err(Error::Blocked(message)) => message,
        other => panic!("expected a safety refusal, got {other:?}"),
    }
}

// ---- defaults ------------------------------------------------------------------

#[test]
fn the_defaults_are_on_and_the_default_keys_parse() {
    let p = SafetyPolicy::default();
    assert_eq!(p.max_per_second, DEFAULT_MAX_PER_SECOND);
    assert_eq!(p.max_per_minute, DEFAULT_MAX_PER_MINUTE);
    assert!(
        p.blocked_keys.is_empty(),
        "nothing is refused outright by default"
    );
    assert_eq!(default_confirm_keys().len(), DEFAULT_CONFIRM_KEYS.len());
    assert!(!p.log_text, "typed text is not logged unless asked");
    assert!(p.log.is_none() && p.stop_file.is_none());
}

#[test]
fn capabilities_are_the_wrapped_backends() {
    let r = rig(unlimited());
    assert_eq!(r.safe.capabilities(), r.mock.capabilities());
}

// ---- blocked keys --------------------------------------------------------------

#[test]
fn blocked_keys_never_reach_the_backend() {
    let r = rig(blocking());
    for blocked_combo in [
        "ctrl+alt+delete",
        "alt+f4",
        "meta+l",
        "meta+r",
        "ctrl+shift+esc",
    ] {
        let message = blocked(r.safe.key(&combo(blocked_combo)));
        assert!(message.contains("blocked_keys"), "{message}");
        assert!(message.contains(blocked_combo), "{message}");
    }
    assert!(r.mock.events().is_empty());
}

#[test]
fn aliases_and_modifier_order_do_not_get_around_the_list() {
    let r = rig(blocking());
    // the same combinations written differently: another alias, case, or modifier order
    for same in [
        "win+l",
        "super+l",
        "CMD+L",
        "alt+ctrl+delete",
        "delete", /* alone is not blocked, see below */
    ] {
        let c = combo(same);
        if same == "delete" {
            assert!(
                r.safe.key(&c).is_ok(),
                "a lone delete key is not on the list"
            );
        } else {
            assert!(r.safe.key(&c).is_err(), "{same}");
        }
    }
    assert!(
        r.safe.key(&combo("shift+ctrl+escape")).is_err(),
        "order and alias"
    );
    assert!(r.safe.key(&combo("option+f4")).is_err(), "option is alt");
    assert_eq!(
        r.mock.events().len(),
        1,
        "only the lone delete went through"
    );
}

#[test]
fn only_the_listed_combinations_are_blocked() {
    let r = rig(blocking());
    for fine in [
        "ctrl+c",
        "f4",
        "alt+tab",
        "meta+d",
        "ctrl+alt+f4",
        "enter",
        "meta",
    ] {
        r.safe
            .key(&combo(fine))
            .unwrap_or_else(|e| panic!("{fine}: {e}"));
    }
    assert_eq!(r.mock.events().len(), 7);
}

#[test]
fn the_list_can_be_replaced_or_emptied() {
    let custom = SafetyPolicy {
        blocked_keys: vec![combo("ctrl+w")],
        ..unlimited()
    };
    let r = rig(custom);
    assert!(r.safe.key(&combo("ctrl+w")).is_err());
    r.safe.key(&combo("alt+f4")).expect("no longer in the list");

    let none = rig(SafetyPolicy {
        blocked_keys: vec![],
        ..unlimited()
    });
    none.safe.key(&combo("ctrl+alt+delete")).unwrap();
}

#[test]
fn a_blocked_key_does_not_count_against_the_rate_limit() {
    let r = rig(SafetyPolicy {
        max_per_second: 1,
        max_per_minute: 0,
        blocked_keys: vec![combo("alt+f4")],
        ..SafetyPolicy::default()
    });
    assert!(r.safe.key(&combo("alt+f4")).is_err());
    r.safe
        .mouse_move(at(1))
        .expect("the refused key used no quota");
}

// ---- rate limits ---------------------------------------------------------------

#[test]
fn the_per_second_limit_slides() {
    let r = rig(SafetyPolicy {
        max_per_second: 3,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    });
    for i in 0..3 {
        r.safe.mouse_move(at(i)).unwrap();
        r.clock.advance(100);
    }
    // t = +300 ms: three operations in the last second
    let message = blocked(r.safe.mouse_move(at(9)));
    assert!(message.contains("3 operations per second"), "{message}");
    assert!(message.contains("max_per_second"), "{message}");

    // the first one (t = 0) is exactly one second old at t = +1000 ms and no longer counts
    r.clock.advance(700);
    r.safe.mouse_move(at(10)).unwrap();
    assert_eq!(r.mock.events().len(), 4);
}

#[test]
fn a_refused_operation_does_not_extend_the_window() {
    let r = rig(SafetyPolicy {
        max_per_second: 1,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    });
    r.safe.mouse_move(at(1)).unwrap();
    for _ in 0..5 {
        r.clock.advance(150);
        assert!(r.safe.mouse_move(at(2)).is_err());
    }
    // 750 ms so far; the refusals did not restart the second
    r.clock.advance(250);
    r.safe.mouse_move(at(3)).unwrap();
}

#[test]
fn the_per_minute_limit_slides() {
    let r = rig(SafetyPolicy {
        max_per_second: 0,
        max_per_minute: 5,
        ..SafetyPolicy::default()
    });
    for i in 0..5 {
        r.safe.mouse_move(at(i)).unwrap();
        r.clock.advance(5_000);
    }
    // t = +25 s
    let message = blocked(r.safe.mouse_move(at(9)));
    assert!(message.contains("5 operations per minute"), "{message}");
    assert!(message.contains("max_per_minute"), "{message}");

    // the first operation leaves the window at +60 s
    r.clock.advance(34_999);
    assert!(r.safe.mouse_move(at(9)).is_err(), "59.999 s: still inside");
    r.clock.advance(1);
    r.safe.mouse_move(at(10)).unwrap();
}

#[test]
fn zero_means_no_limit() {
    let r = rig(unlimited());
    for i in 0..2_000 {
        r.safe.mouse_move(at(i)).unwrap();
    }
    assert_eq!(r.mock.events().len(), 2_000);
}

#[test]
fn every_kind_of_operation_counts() {
    let r = rig(SafetyPolicy {
        max_per_second: 5,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    });
    r.safe.mouse_move(at(1)).unwrap();
    r.safe.mouse_click(MouseButton::Left, 1).unwrap();
    r.safe.mouse_button(MouseButton::Left, true).unwrap();
    r.safe.scroll(0, 1).unwrap();
    r.safe.type_text("a").unwrap();
    assert!(
        r.safe.key(&combo("a")).is_err(),
        "the sixth operation in the second"
    );
}

// ---- releasing is always allowed -----------------------------------------------

#[test]
fn releasing_a_button_is_never_refused() {
    let r = rig(SafetyPolicy {
        max_per_second: 1,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    });
    r.safe.mouse_button(MouseButton::Left, true).unwrap();
    // the limit is used up, so another press is refused ...
    assert!(r.safe.mouse_button(MouseButton::Right, true).is_err());
    // ... but the release goes through, so a drag can never be left half done
    r.safe.mouse_button(MouseButton::Left, false).unwrap();
    assert_eq!(
        r.mock.events(),
        vec![
            InputEvent::Button(MouseButton::Left, true),
            InputEvent::Button(MouseButton::Left, false)
        ]
    );
}

#[test]
fn a_release_does_not_use_quota() {
    let r = rig(SafetyPolicy {
        max_per_second: 1,
        max_per_minute: 0,
        ..SafetyPolicy::default()
    });
    for _ in 0..10 {
        r.safe.mouse_button(MouseButton::Left, false).unwrap();
    }
    r.safe.mouse_move(at(1)).unwrap();
}

// ---- stop file -----------------------------------------------------------------

#[test]
fn while_the_stop_file_exists_nothing_is_sent() {
    let dir = tempfile::tempdir().unwrap();
    let stop = dir.path().join("STOP");
    let r = rig(SafetyPolicy {
        stop_file: Some(stop.clone()),
        ..unlimited()
    });

    r.safe.mouse_move(at(1)).unwrap();
    std::fs::write(&stop, "").unwrap();
    let message = blocked(r.safe.mouse_move(at(2)));
    assert!(
        message.contains("STOP") && message.contains("Remove it"),
        "{message}"
    );
    assert!(r.safe.key(&combo("a")).is_err());
    assert!(r.safe.type_text("x").is_err());
    assert!(r.safe.scroll(0, 1).is_err());
    assert!(r.safe.mouse_click(MouseButton::Left, 1).is_err());
    assert!(r.safe.mouse_button(MouseButton::Left, true).is_err());
    // letting go is still fine while stopped
    r.safe.mouse_button(MouseButton::Left, false).unwrap();
    assert_eq!(
        r.mock.events().len(),
        2,
        "only the first move and the release"
    );

    std::fs::remove_file(&stop).unwrap();
    r.safe
        .mouse_move(at(3))
        .expect("resumes as soon as the file is gone");
}

#[test]
fn a_stop_file_that_never_existed_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let r = rig(SafetyPolicy {
        stop_file: Some(dir.path().join("nope")),
        ..unlimited()
    });
    r.safe.mouse_move(at(1)).unwrap();
}

// ---- the log ---------------------------------------------------------------------

fn log_lines(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}")))
        .collect()
}

#[test]
fn every_operation_is_logged_before_and_after() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ops.jsonl");
    let r = rig(SafetyPolicy {
        log: Some(path.clone()),
        ..unlimited()
    });

    r.safe.mouse_move(Point { x: 5, y: -7 }).unwrap();
    r.clock.advance(250);
    r.safe.key(&combo("ctrl+c")).unwrap();

    let lines = log_lines(&path);
    assert_eq!(lines.len(), 4);
    assert_eq!(
        (lines[0]["op"].as_str(), lines[0]["result"].as_str()),
        (Some("mouse_move"), Some("attempted"))
    );
    assert_eq!(lines[0]["detail"], serde_json::json!({"x": 5, "y": -7}));
    assert_eq!(lines[1]["result"], "ok");
    assert_eq!(lines[2]["detail"], serde_json::json!({"combo": "ctrl+c"}));
    assert_eq!(lines[3]["result"], "ok");
    assert_eq!(lines[0]["ts_ms"], 1_000_000);
    assert_eq!(lines[2]["ts_ms"], 1_000_250);
}

#[test]
fn refused_operations_are_logged_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ops.jsonl");
    let r = rig(SafetyPolicy {
        log: Some(path.clone()),
        blocked_keys: vec![combo("alt+f4")],
        ..unlimited()
    });
    assert!(r.safe.key(&combo("alt+f4")).is_err());

    let lines = log_lines(&path);
    assert_eq!(lines.len(), 1, "a refusal is one line, with no attempt");
    assert_eq!(lines[0]["op"], "key");
    assert!(
        lines[0]["result"]
            .as_str()
            .unwrap()
            .starts_with("blocked: "),
        "{lines:?}"
    );
    assert!(lines[0]["result"].as_str().unwrap().contains("alt+f4"));
    assert!(r.mock.events().is_empty());
}

#[test]
fn a_backend_error_is_logged_and_returned() {
    struct Failing;
    impl InputBackend for Failing {
        fn capabilities(&self) -> Capabilities {
            MockInput::reaching_all().capabilities()
        }
        fn mouse_move(&self, _: Point) -> Result<()> {
            Err(Error::Backend("the cable is out".into()))
        }
        fn mouse_click(&self, _: MouseButton, _: u8) -> Result<()> {
            Ok(())
        }
        fn mouse_button(&self, _: MouseButton, _: bool) -> Result<()> {
            Ok(())
        }
        fn scroll(&self, _: i32, _: i32) -> Result<()> {
            Ok(())
        }
        fn key(&self, _: &KeyCombo) -> Result<()> {
            Ok(())
        }
        fn type_text(&self, _: &str) -> Result<()> {
            Ok(())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ops.jsonl");
    let safe = SafeInput::new(
        Arc::new(Failing),
        SafetyPolicy {
            log: Some(path.clone()),
            ..unlimited()
        },
        Arc::new(FakeClock::new().clone()),
    )
    .unwrap();
    let err = safe.mouse_move(at(1)).unwrap_err();
    assert!(
        matches!(err, Error::Backend(_)),
        "the backend's error is not rewritten"
    );
    let lines = log_lines(&path);
    assert!(
        lines[1]["result"]
            .as_str()
            .unwrap()
            .contains("the cable is out"),
        "{lines:?}"
    );
}

#[test]
fn typed_text_stays_out_of_the_log_unless_asked() {
    let dir = tempfile::tempdir().unwrap();
    let quiet = dir.path().join("quiet.jsonl");
    let r = rig(SafetyPolicy {
        log: Some(quiet.clone()),
        ..unlimited()
    });
    r.safe.type_text("hunter2").unwrap();
    let raw = std::fs::read_to_string(&quiet).unwrap();
    assert!(!raw.contains("hunter2"), "{raw}");
    assert_eq!(
        log_lines(&quiet)[0]["detail"],
        serde_json::json!({"chars": 7})
    );

    let loud = dir.path().join("loud.jsonl");
    let r = rig(SafetyPolicy {
        log: Some(loud.clone()),
        log_text: true,
        ..unlimited()
    });
    r.safe.type_text("日本語").unwrap();
    assert_eq!(
        log_lines(&loud)[0]["detail"],
        serde_json::json!({"chars": 3, "text": "日本語"})
    );
}

#[test]
fn the_log_is_appended_across_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ops.jsonl");
    for _ in 0..2 {
        let r = rig(SafetyPolicy {
            log: Some(path.clone()),
            ..unlimited()
        });
        r.safe.mouse_move(at(1)).unwrap();
    }
    assert_eq!(log_lines(&path).len(), 4);
}

#[test]
fn a_log_that_cannot_be_opened_stops_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("missing-dir").join("ops.jsonl");
    let mock = Arc::new(MockInput::reaching_all());
    let err = SafeInput::new(
        mock,
        SafetyPolicy {
            log: Some(bad.clone()),
            ..unlimited()
        },
        Arc::new(FakeClock::new().clone()),
    )
    .err()
    .expect("must fail");
    assert!(err.to_string().contains("operation log"), "{err}");
}

#[test]
fn input_is_refused_when_the_log_stops_working() {
    // /dev/full accepts the open and fails every write, like a full disk
    if !Path::new("/dev/full").exists() {
        return;
    }
    let mock = Arc::new(MockInput::reaching_all());
    let safe = SafeInput::new(
        mock.clone(),
        SafetyPolicy {
            log: Some("/dev/full".into()),
            ..unlimited()
        },
        Arc::new(FakeClock::new().clone()),
    )
    .unwrap();
    let message = blocked(safe.mouse_move(at(1)));
    assert!(message.contains("unlogged"), "{message}");
    assert!(
        mock.events().is_empty(),
        "nothing is sent that cannot be logged"
    );
}

#[test]
fn keys_parse_with_the_offending_one_named() {
    assert_eq!(
        parse_keys("blocked_keys", &["alt+f4".into(), "ctrl+w".into()])
            .unwrap()
            .len(),
        2
    );
    let err = parse_keys("blocked_keys", &["alt+f4".into(), "ctrl+banana".into()]).unwrap_err();
    assert!(
        err.contains("ctrl+banana") && err.contains("blocked_keys"),
        "{err}"
    );
    assert_eq!(
        parse_keys("blocked_keys", &["ctrl+c".into()]).unwrap(),
        vec![KeyCombo {
            modifiers: vec![Modifier::Ctrl],
            key: Key::Char('c')
        }]
    );
}

// ---- allowed windows -----------------------------------------------------------

struct FakeWindows(Mutex<Result<Option<Window>>>);

impl FakeWindows {
    fn showing(exe: Option<&str>, title: &str) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Ok(Some(Window {
            exe: exe.map(str::to_owned),
            title: title.to_owned(),
        })))))
    }
    fn set(&self, value: Result<Option<Window>>) {
        *self.0.lock().unwrap() = value;
    }
}

impl WindowSource for FakeWindows {
    fn foreground(&self) -> Result<Option<Window>> {
        match &*self.0.lock().unwrap() {
            Ok(w) => Ok(w.clone()),
            Err(e) => Err(Error::Backend(e.to_string())),
        }
    }
}

fn notepad_only() -> SafetyPolicy {
    SafetyPolicy {
        allow_windows: vec![WindowRule {
            exe: Some("notepad.exe".into()),
            title: None,
        }],
        ..unlimited()
    }
}

fn windowed(policy: SafetyPolicy, source: Arc<FakeWindows>) -> Rig {
    let mock = Arc::new(MockInput::reaching_all());
    let safe = SafeInput::new(mock.clone(), policy, Arc::new(FakeClock::new()))
        .unwrap()
        .with_window_source(source);
    Rig {
        safe,
        mock,
        clock: FakeClock::new(),
    }
}

#[test]
fn an_allowed_window_lets_input_through_and_another_does_not() {
    let source = FakeWindows::showing(Some(r"C:\Windows\System32\NOTEPAD.EXE"), "a.txt");
    let r = windowed(notepad_only(), source.clone());
    r.safe.type_text("hi").unwrap();

    source.set(Ok(Some(Window {
        exe: Some(r"C:\Program Files\Bank\bank.exe".into()),
        title: "Transfer".into(),
    })));
    let message = blocked(r.safe.type_text("secret"));
    assert!(
        message.contains("bank.exe") && message.contains("allow_windows"),
        "{message}"
    );
    assert_eq!(
        r.mock.events().len(),
        1,
        "only the first reached the backend"
    );
}

#[test]
fn an_undeterminable_window_fails_closed() {
    let source = FakeWindows::showing(Some("notepad.exe"), "x");
    let r = windowed(notepad_only(), source.clone());
    source.set(Ok(None));
    assert!(blocked(r.safe.mouse_move(at(1))).contains("no window"));
    source.set(Err(Error::Backend("boom".into())));
    assert!(blocked(r.safe.mouse_move(at(1))).contains("cannot tell"));
    // An elevated process whose path cannot be read does not match an exe rule.
    source.set(Ok(Some(Window {
        exe: None,
        title: "x".into(),
    })));
    blocked(r.safe.mouse_move(at(1)));
    assert!(r.mock.events().is_empty());
}

#[test]
fn without_a_window_source_an_allow_list_refuses_everything() {
    let r = rig(notepad_only());
    assert!(blocked(r.safe.mouse_move(at(1))).contains("window_command"));
}

#[test]
fn releasing_a_button_ignores_the_allow_list() {
    let source = FakeWindows::showing(Some("other.exe"), "x");
    let r = windowed(notepad_only(), source);
    r.safe.mouse_button(MouseButton::Left, false).unwrap();
}

#[test]
fn rules_match_every_field_they_set() {
    let w = Window {
        exe: Some("/usr/bin/Firefox".into()),
        title: "Docs - Mozilla".into(),
    };
    let rule = |exe: Option<&str>, title: Option<&str>| WindowRule {
        exe: exe.map(Into::into),
        title: title.map(Into::into),
    };
    assert!(rule(Some("firefox"), None).matches(&w));
    assert!(rule(None, Some("mozilla")).matches(&w));
    assert!(rule(Some("firefox"), Some("docs")).matches(&w));
    assert!(!rule(Some("firefox"), Some("mail")).matches(&w));
    assert!(
        !rule(Some("fire"), None).matches(&w),
        "the file name must match whole"
    );
}

// ---- checks (the doctor tool) ------------------------------------------------------

fn statuses(checks: &[Check]) -> Vec<(String, Health)> {
    checks.iter().map(|c| (c.name.clone(), c.status)).collect()
}

use computer_use_core::Health;

#[test]
fn checks_report_the_stop_file_as_engaged_only_while_it_exists() {
    let dir = tempfile::tempdir().unwrap();
    let stop = dir.path().join("stop");
    let r = rig(SafetyPolicy {
        stop_file: Some(stop.clone()),
        ..unlimited()
    });
    assert_eq!(
        statuses(&r.safe.checks()),
        [("safety.stop_file".to_string(), Health::Ok)]
    );
    std::fs::write(&stop, "").unwrap();
    let checks = r.safe.checks();
    assert_eq!(checks[0].status, Health::Fail);
    assert!(checks[0].detail.contains("stop"), "{}", checks[0].detail);
    std::fs::remove_file(&stop).unwrap();
    assert_eq!(r.safe.checks()[0].status, Health::Ok);
}

#[test]
fn the_guard_passes_on_why_the_backend_cannot_be_used() {
    // measured on the real session: without this the guard said nothing, and the model was told that a monitor was
    // out of reach when the permission dialog had been cancelled
    let why = "the session was not approved: Portal request was cancelled";
    let mock = Arc::new(MockInput::reaching_all().unavailable(why));
    let safe = SafeInput::new(mock, unlimited(), Arc::new(FakeClock::new())).unwrap();
    assert_eq!(safe.unavailable().as_deref(), Some(why));
    let usable = rig(unlimited());
    assert_eq!(usable.safe.unavailable(), None);
}

#[test]
fn checks_are_empty_without_a_stop_file_or_allowed_windows() {
    assert!(rig(unlimited()).safe.checks().is_empty());
}

#[test]
fn checks_tell_whether_the_focused_window_is_allowed_without_sending_anything() {
    let source = FakeWindows::showing(Some(r"C:\Windows\notepad.exe"), "a.txt");
    let r = windowed(notepad_only(), source.clone());
    assert_eq!(
        statuses(&r.safe.checks()),
        [("safety.allow_windows".to_string(), Health::Ok)]
    );
    source.set(Ok(Some(Window {
        exe: Some(r"C:\Bank\bank.exe".into()),
        title: "Transfer".into(),
    })));
    let checks = r.safe.checks();
    assert_eq!(checks[0].status, Health::Warn);
    assert!(
        checks[0].detail.contains("bank.exe"),
        "{}",
        checks[0].detail
    );
    // a window that cannot be determined is the same warning: input is refused now, and changes
    source.set(Err(Error::Backend("no helper".into())));
    assert_eq!(r.safe.checks()[0].status, Health::Warn);
    assert!(r.mock.events().is_empty(), "a check never sends input");
}

#[test]
fn allowed_windows_without_a_way_to_see_the_focus_warn_and_say_why() {
    let r = rig(notepad_only());
    let checks = r.safe.checks();
    assert_eq!(checks[0].status, Health::Warn);
    assert!(
        checks[0].detail.contains("window_command"),
        "{}",
        checks[0].detail
    );
}
