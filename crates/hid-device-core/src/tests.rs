use heapless::Vec as HVec;
use serde_json::Value;

use super::*;

const SAMPLES: &str = include_str!("../../../docs/protocol-samples.ndjson");

#[derive(Clone, Debug, PartialEq, Eq)]
enum Act {
    Move(u16, u16),
    Button(Button, bool),
    Click(Button, u8),
    Scroll(i32, i32),
    MoveRel(i32, i32),
    Tap(u8, u8),
    ReleaseAll,
}

#[derive(Default)]
struct Rec(std::vec::Vec<Act>);

impl Hid for Rec {
    fn mouse_move(&mut self, x: u16, y: u16) {
        self.0.push(Act::Move(x, y));
    }
    fn mouse_button(&mut self, b: Button, pressed: bool) {
        self.0.push(Act::Button(b, pressed));
    }
    fn mouse_click(&mut self, b: Button, count: u8) {
        self.0.push(Act::Click(b, count));
    }
    fn scroll(&mut self, dx: i32, dy: i32) {
        self.0.push(Act::Scroll(dx, dy));
    }
    fn mouse_move_rel(&mut self, dx: i32, dy: i32) {
        self.0.push(Act::MoveRel(dx, dy));
    }
    fn key_tap(&mut self, m: u8, u: u8) {
        self.0.push(Act::Tap(m, u));
    }
    fn release_all(&mut self) {
        self.0.push(Act::ReleaseAll);
    }
}

fn device() -> Device {
    Device::new("test", "test-device")
}

fn send(d: &mut Device, hid: &mut Rec, line: &str, now: u64) -> Value {
    let mut out = Reply::new();
    d.handle_line(line.as_bytes(), now, hid, &mut out);
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{out}: {e}"))
}

fn hello(d: &mut Device, hid: &mut Rec) {
    assert_eq!(
        send(d, hid, r#"{"id":1,"cmd":"hello","protocol":1}"#, 0)["ok"],
        true
    );
    hid.0.clear();
}

fn is_subset(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => e
            .iter()
            .all(|(k, v)| a.get(k).is_some_and(|av| is_subset(v, av))),
        _ => expected == actual,
    }
}

// ---- the shared sample file --------------------------------------------------------

#[test]
fn the_sample_messages_work_against_the_device_logic() {
    let mut d = device();
    let mut hid = Rec::default();
    let mut seen = 0;
    for line in SAMPLES.lines().filter(|l| !l.trim().is_empty()) {
        let sample: Value = serde_json::from_str(line).unwrap();
        let reply = send(&mut d, &mut hid, &sample["send"].to_string(), 0);
        assert!(
            is_subset(&sample["expect"], &reply),
            "sent {}\nexpected {}\ngot {reply}",
            sample["send"],
            sample["expect"]
        );
        seen += 1;
    }
    assert!(seen >= 10);
}

// ---- the host library and the device agree -----------------------------------------

#[test]
fn every_request_the_host_can_build_is_understood() {
    use hid_serial::protocol::{encode, Button as HButton, Command as HCommand, Request};

    let commands = [
        HCommand::Hello { protocol: 1 },
        HCommand::Ping,
        HCommand::MouseMove { x: 0, y: 32767 },
        HCommand::MouseButton {
            button: HButton::Middle,
            pressed: true,
        },
        HCommand::MouseClick {
            button: HButton::Right,
            count: 3,
        },
        HCommand::Scroll { dx: -4, dy: 7 },
        HCommand::KeyTap {
            modifiers: 0x0F,
            usage: 0x73,
        },
        HCommand::KeyTaps {
            taps: vec![(2, 11); 32],
        },
        HCommand::ReleaseAll,
    ];
    let mut d = device();
    let mut hid = Rec::default();
    for (i, command) in commands.into_iter().enumerate() {
        let line = encode(&Request {
            id: i as u32 + 1,
            command,
        })
        .unwrap();
        let reply = send(&mut d, &mut hid, &line, 0);
        assert_eq!(reply["ok"], true, "{line} -> {reply}");
        assert_eq!(reply["id"], i as u64 + 1);
    }
}

// ---- behaviour ---------------------------------------------------------------------

#[test]
fn commands_reach_the_hid_sink() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    for line in [
        r#"{"id":2,"cmd":"mouse_move","x":100,"y":200}"#,
        r#"{"id":3,"cmd":"mouse_button","button":"left","pressed":true}"#,
        r#"{"id":4,"cmd":"mouse_button","button":"left","pressed":false}"#,
        r#"{"id":5,"cmd":"mouse_click","button":"right","count":2}"#,
        r#"{"id":6,"cmd":"scroll","dx":1,"dy":-3}"#,
        r#"{"id":7,"cmd":"key_tap","modifiers":1,"usage":6}"#,
        r#"{"id":8,"cmd":"key_taps","taps":[[2,11],[0,8]]}"#,
        r#"{"id":9,"cmd":"release_all"}"#,
    ] {
        assert_eq!(send(&mut d, &mut hid, line, 0)["ok"], true, "{line}");
    }
    assert_eq!(
        hid.0,
        vec![
            Act::Move(100, 200),
            Act::Button(Button::Left, true),
            Act::Button(Button::Left, false),
            Act::Click(Button::Right, 2),
            Act::Scroll(1, -3),
            Act::Tap(1, 6),
            Act::Tap(2, 11),
            Act::Tap(0, 8),
            Act::ReleaseAll,
        ]
    );
}

#[test]
fn hello_reports_the_device_and_starts_from_nothing_pressed() {
    let mut d = device();
    let mut hid = Rec::default();
    let reply = send(
        &mut d,
        &mut hid,
        r#"{"id":1,"cmd":"hello","protocol":1}"#,
        0,
    );
    assert_eq!(reply["protocol"], 1);
    assert_eq!(reply["firmware"], "test");
    assert_eq!(reply["device"], "test-device");
    assert_eq!(
        reply["features"],
        serde_json::json!(["mouse_abs", "mouse_rel", "keyboard"])
    );
    assert_eq!(reply["stopped"], false);
    assert_eq!(hid.0, vec![Act::ReleaseAll]);
    assert!(d.is_ready());
}

#[test]
fn hello_says_whether_the_emergency_stop_is_engaged() {
    // The stop event is sent once, when the button is pressed. A host that connects later has to be
    // able to ask, and `hello` is the one command that is answered during a stop and starts a session.
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    let mut out = Reply::new();
    d.press_stop(&mut hid, &mut out);
    let reply = send(
        &mut d,
        &mut hid,
        r#"{"id":2,"cmd":"hello","protocol":1}"#,
        0,
    );
    assert_eq!(reply["ok"], true, "hello is answered during a stop");
    assert_eq!(reply["stopped"], true);
    d.release_stop(&mut out);
    let reply = send(
        &mut d,
        &mut hid,
        r#"{"id":3,"cmd":"hello","protocol":1}"#,
        0,
    );
    assert_eq!(reply["stopped"], false);
}

#[test]
fn another_protocol_is_refused_and_says_what_the_device_speaks() {
    let mut d = device();
    let mut hid = Rec::default();
    let reply = send(
        &mut d,
        &mut hid,
        r#"{"id":1,"cmd":"hello","protocol":2}"#,
        0,
    );
    assert_eq!(reply["error"]["code"], "unsupported_protocol");
    assert_eq!(reply["protocol"], 1);
    assert!(!d.is_ready());
    assert!(hid.0.is_empty());
}

#[test]
fn nothing_but_hello_and_ping_works_before_hello() {
    let mut d = device();
    let mut hid = Rec::default();
    assert_eq!(
        send(&mut d, &mut hid, r#"{"id":1,"cmd":"ping"}"#, 0)["ok"],
        true
    );
    let reply = send(
        &mut d,
        &mut hid,
        r#"{"id":2,"cmd":"mouse_move","x":1,"y":1}"#,
        0,
    );
    assert_eq!(reply["error"]["code"], "not_ready");
    assert!(hid.0.is_empty());
}

#[test]
fn the_emergency_stop_blocks_commands_until_released() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);

    let mut out = Reply::new();
    d.press_stop(&mut hid, &mut out);
    assert_eq!(out.as_str(), r#"{"event":"stop"}"#);
    assert_eq!(hid.0, vec![Act::ReleaseAll]);
    assert!(d.is_stopped());

    hid.0.clear();
    let reply = send(
        &mut d,
        &mut hid,
        r#"{"id":5,"cmd":"mouse_move","x":1,"y":1}"#,
        0,
    );
    assert_eq!(reply["error"]["code"], "stopped");
    assert_eq!(reply["id"], 5);
    assert!(hid.0.is_empty(), "nothing reaches the target while stopped");
    // ping and hello still answer
    assert_eq!(
        send(&mut d, &mut hid, r#"{"id":6,"cmd":"ping"}"#, 0)["ok"],
        true
    );

    d.release_stop(&mut out);
    assert_eq!(out.as_str(), r#"{"event":"resume"}"#);
    assert_eq!(
        send(
            &mut d,
            &mut hid,
            r#"{"id":7,"cmd":"mouse_move","x":1,"y":1}"#,
            0
        )["ok"],
        true
    );
}

#[test]
fn a_held_button_is_released_after_ten_quiet_seconds() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    send(
        &mut d,
        &mut hid,
        r#"{"id":2,"cmd":"mouse_button","button":"left","pressed":true}"#,
        1_000,
    );
    hid.0.clear();

    assert!(!d.tick(10_999, &mut hid), "not yet");
    assert!(hid.0.is_empty());
    assert!(d.tick(11_000, &mut hid));
    assert_eq!(hid.0, vec![Act::ReleaseAll]);
    assert!(!d.tick(30_000, &mut hid), "nothing is held any more");
}

#[test]
fn any_request_keeps_a_held_button_alive() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    send(
        &mut d,
        &mut hid,
        r#"{"id":2,"cmd":"mouse_button","button":"left","pressed":true}"#,
        0,
    );
    send(&mut d, &mut hid, r#"{"id":3,"cmd":"ping"}"#, 9_000);
    hid.0.clear();
    assert!(
        !d.tick(15_000, &mut hid),
        "the ping at 9 s restarted the timer"
    );
    assert!(d.tick(19_000, &mut hid));
}

#[test]
fn releasing_the_button_cancels_the_timeout() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    send(
        &mut d,
        &mut hid,
        r#"{"id":2,"cmd":"mouse_button","button":"left","pressed":true}"#,
        0,
    );
    send(
        &mut d,
        &mut hid,
        r#"{"id":3,"cmd":"mouse_button","button":"left","pressed":false}"#,
        1,
    );
    hid.0.clear();
    assert!(!d.tick(60_000, &mut hid));
    assert!(hid.0.is_empty());
}

#[test]
fn two_held_buttons_need_both_released() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    send(
        &mut d,
        &mut hid,
        r#"{"id":2,"cmd":"mouse_button","button":"left","pressed":true}"#,
        0,
    );
    send(
        &mut d,
        &mut hid,
        r#"{"id":3,"cmd":"mouse_button","button":"right","pressed":true}"#,
        0,
    );
    send(
        &mut d,
        &mut hid,
        r#"{"id":4,"cmd":"mouse_button","button":"left","pressed":false}"#,
        0,
    );
    assert!(d.tick(10_000, &mut hid), "the right button is still held");
}

#[test]
fn a_lost_host_releases_everything_and_needs_a_new_hello() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    send(
        &mut d,
        &mut hid,
        r#"{"id":2,"cmd":"mouse_button","button":"left","pressed":true}"#,
        0,
    );
    hid.0.clear();
    d.on_disconnect(&mut hid);
    assert_eq!(hid.0, vec![Act::ReleaseAll]);
    assert!(!d.is_ready());
    let reply = send(
        &mut d,
        &mut hid,
        r#"{"id":3,"cmd":"mouse_move","x":1,"y":1}"#,
        0,
    );
    assert_eq!(reply["error"]["code"], "not_ready");
}

#[test]
fn bad_input_is_answered_not_crashed_on() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    let code = |line: &str, d: &mut Device, hid: &mut Rec| -> std::string::String {
        send(d, hid, line, 0)["error"]["code"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(code("not json", &mut d, &mut hid), "bad_json");
    assert_eq!(code("[]", &mut d, &mut hid), "bad_json");
    assert_eq!(code(r#"{"cmd":"ping"}"#, &mut d, &mut hid), "bad_json");
    assert_eq!(code(r#"{"id":1}"#, &mut d, &mut hid), "bad_json");
    assert_eq!(
        code(r#"{"id":4,"cmd":"fly"}"#, &mut d, &mut hid),
        "unknown_cmd"
    );
    for bad in [
        r#"{"id":5,"cmd":"mouse_move","x":32768,"y":0}"#,
        r#"{"id":5,"cmd":"mouse_move","x":-1,"y":0}"#,
        r#"{"id":5,"cmd":"mouse_move","x":"1","y":0}"#,
        r#"{"id":5,"cmd":"mouse_move","y":0}"#,
        r#"{"id":5,"cmd":"mouse_click","button":"left","count":0}"#,
        r#"{"id":5,"cmd":"mouse_click","button":"left","count":4}"#,
        r#"{"id":5,"cmd":"mouse_click","button":"x","count":1}"#,
        r#"{"id":5,"cmd":"mouse_button","button":"left"}"#,
        r#"{"id":5,"cmd":"key_tap","modifiers":256,"usage":0}"#,
        r#"{"id":5,"cmd":"key_tap","modifiers":1}"#,
        r#"{"id":5,"cmd":"key_taps","taps":[[1,2,3]]}"#,
        r#"{"id":5,"cmd":"scroll","dx":99999999999,"dy":0}"#,
    ] {
        assert_eq!(code(bad, &mut d, &mut hid), "bad_args", "{bad}");
    }
    assert!(hid.0.is_empty(), "nothing is sent for a bad request");
}

#[test]
fn too_many_taps_are_refused() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    let taps = std::vec![[0, 4]; 33];
    let line = serde_json::json!({"id": 9, "cmd": "key_taps", "taps": taps}).to_string();
    let reply = send(&mut d, &mut hid, &line, 0);
    assert_eq!(reply["error"]["code"], "bad_args");
    assert!(hid.0.is_empty());
}

#[test]
fn the_id_is_echoed_even_in_errors_and_unknown_fields_are_ignored() {
    let mut d = device();
    let mut hid = Rec::default();
    hello(&mut d, &mut hid);
    let reply = send(
        &mut d,
        &mut hid,
        r#"{"id":4000000000,"cmd":"ping","future":{"a":[1]}}"#,
        0,
    );
    assert_eq!(reply["id"], 4_000_000_000u64);
    assert_eq!(reply["ok"], true);
}

#[test]
fn noise_never_panics_and_always_answers() {
    let mut d = device();
    let mut hid = Rec::default();
    let mut seed = 0x1234_5678u32;
    let mut next = move || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as u8
    };
    for _ in 0..5_000 {
        let len = next() as usize % 60;
        let line: std::vec::Vec<u8> = (0..len).map(|_| next()).filter(|b| *b != b'\n').collect();
        let mut out = Reply::new();
        d.handle_line(&line, 0, &mut hid, &mut out);
        assert!(!out.is_empty());
    }
}

// ---- line reader ---------------------------------------------------------------------

fn feed(reader: &mut LineReader, bytes: &[u8]) -> std::vec::Vec<std::string::String> {
    let mut lines = std::vec::Vec::new();
    for b in bytes {
        match reader.push(*b) {
            Some(Line::Complete(l)) => lines.push(std::string::String::from_utf8_lossy(l).into()),
            Some(Line::TooLong) => lines.push("<too long>".into()),
            None => {}
        }
    }
    lines
}

#[test]
fn lines_are_assembled_from_pieces_and_endings_are_stripped() {
    let mut r = LineReader::new();
    assert_eq!(
        feed(&mut r, b"{\"a\""),
        std::vec::Vec::<std::string::String>::new()
    );
    assert_eq!(
        feed(&mut r, b":1}\r\n{\"b\":2}\n"),
        vec![r#"{"a":1}"#, r#"{"b":2}"#]
    );
    assert_eq!(
        feed(&mut r, b"\n\r\n\n"),
        std::vec::Vec::<std::string::String>::new(),
        "blank lines are skipped"
    );
}

#[test]
fn an_over_long_line_is_reported_once_and_the_next_line_is_fine() {
    let mut r = LineReader::new();
    let mut input = vec![b'x'; MAX_LINE_BYTES + 50];
    input.push(b'\n');
    input.extend_from_slice(b"ok\n");
    assert_eq!(feed(&mut r, &input), vec!["<too long>", "ok"]);

    // exactly at the limit is fine
    let mut exact = vec![b'y'; MAX_LINE_BYTES];
    exact.push(b'\n');
    let lines = feed(&mut r, &exact);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].len(), MAX_LINE_BYTES);
}

#[test]
fn the_taps_type_is_what_the_protocol_allows() {
    let taps: HVec<(u8, u8), MAX_TAPS> = HVec::new();
    assert_eq!(taps.capacity(), 32);
}
