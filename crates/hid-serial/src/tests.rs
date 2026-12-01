use std::sync::Arc;
use std::time::Duration;

use computer_use_core::mock::{sample_monitors, MockCapture};
use computer_use_core::{
    Capabilities, Error, HidSpace, InputBackend, MonitorReach, MouseButton, Point,
};
use serde_json::Value;

use crate::protocol::*;
use crate::sim::{Action, SimulatedDevice};
use crate::usage::SHIFT;
use crate::{HidClient, HidInput};

const SAMPLES: &str = include_str!("../../../docs/protocol-samples.ndjson");

fn client(device: &SimulatedDevice) -> HidClient {
    let device = device.clone();
    HidClient::new(move || device.connect()).timeout(Duration::from_millis(50))
}

fn input(device: &SimulatedDevice, space: HidSpace) -> HidInput {
    HidInput::new(
        client(device),
        Arc::new(MockCapture::new(sample_monitors())),
        space,
    )
}

// ---- the sample file, shared with the firmware ---------------------------------

/// `expect` is a subset of the response: every field it names must match.
fn is_subset(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => e
            .iter()
            .all(|(k, v)| a.get(k).is_some_and(|av| is_subset(v, av))),
        _ => expected == actual,
    }
}

#[test]
fn the_sample_messages_work_against_the_simulated_device() {
    let device = SimulatedDevice::new();
    let mut seen = 0;
    for line in SAMPLES.lines().filter(|l| !l.trim().is_empty()) {
        let sample: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{line}: {e}"));
        let reply = device
            .process_line(&sample["send"].to_string())
            .expect("the device answers");
        let reply: Value = serde_json::from_str(&reply).unwrap();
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

#[test]
fn every_sample_request_is_one_the_host_can_build() {
    for line in SAMPLES.lines().filter(|l| !l.trim().is_empty()) {
        let sample: Value = serde_json::from_str(line).unwrap();
        let send = sample["send"].to_string();
        // requests the host would never send (bad arguments, unknown commands) do not parse
        if sample["expect"]["ok"] == true {
            let request: Request =
                serde_json::from_str(&send).unwrap_or_else(|e| panic!("{send}: {e}"));
            assert!(encode(&request).unwrap().len() <= MAX_LINE_BYTES);
        }
    }
}

// ---- protocol ---------------------------------------------------------------------

#[test]
fn requests_have_the_documented_shape() {
    let line = encode(&Request {
        id: 7,
        command: Command::MouseMove { x: 16384, y: 16384 },
    })
    .unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["id"], 7);
    assert_eq!(v["cmd"], "mouse_move");
    assert_eq!(v["x"], 16384);

    let tap: Value = serde_json::from_str(
        &encode(&Request {
            id: 1,
            command: Command::KeyTaps {
                taps: vec![(2, 11), (0, 8)],
            },
        })
        .unwrap(),
    )
    .unwrap();
    assert_eq!(tap["taps"], serde_json::json!([[2, 11], [0, 8]]));
}

#[test]
fn all_commands_round_trip() {
    for command in [
        Command::Hello { protocol: 1 },
        Command::Ping,
        Command::MouseMove { x: 1, y: 2 },
        Command::MouseButton {
            button: Button::Middle,
            pressed: true,
        },
        Command::MouseClick {
            button: Button::Right,
            count: 3,
        },
        Command::Scroll { dx: -1, dy: 5 },
        Command::KeyTap {
            modifiers: 3,
            usage: 23,
        },
        Command::KeyTaps {
            taps: vec![(0, 4), (2, 5)],
        },
        Command::ReleaseAll,
    ] {
        let request = Request { id: 9, command };
        let line = encode(&request).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&line).unwrap(), request);
    }
}

#[test]
fn an_over_long_request_is_refused_before_sending() {
    let request = Request {
        id: 1,
        command: Command::KeyTaps {
            taps: vec![(255, 255); 200],
        },
    };
    assert!(encode(&request).unwrap_err().contains("line limit"));
}

#[test]
fn incoming_lines_are_responses_or_events() {
    assert!(matches!(
        parse_incoming(r#"{"id":3,"ok":true}"#).unwrap(),
        Incoming::Response(r) if r.id == 3 && r.ok
    ));
    assert!(matches!(
        parse_incoming(r#"{"id":3,"ok":false,"error":{"code":"bad_args","message":"x"}}"#).unwrap(),
        Incoming::Response(r) if r.error.as_ref().unwrap().code == "bad_args"
    ));
    assert_eq!(
        parse_incoming(r#"{"event":"stop"}"#).unwrap(),
        Incoming::Event(Event::Stop)
    );
    assert_eq!(
        parse_incoming(r#"{"event":"party"}"#).unwrap(),
        Incoming::UnknownEvent("party".into())
    );
    assert!(parse_incoming("garbage").is_err());
}

// ---- client -----------------------------------------------------------------------

#[test]
fn the_client_says_hello_first_and_reports_the_device() {
    let device = SimulatedDevice::new();
    let c = client(&device);
    assert!(c.device_info().is_none());
    c.call(Command::Ping).unwrap();
    let info = c.device_info().unwrap();
    assert_eq!(info.protocol, PROTOCOL_VERSION);
    assert_eq!(info.device, "simulator");
    assert!(info.features.contains(&"keyboard".to_string()));
    assert_eq!(device.hello_count(), 1);
    c.call(Command::Ping).unwrap();
    assert_eq!(device.hello_count(), 1, "one handshake per connection");
}

#[test]
fn another_protocol_version_is_refused() {
    let device = SimulatedDevice::speaking(2);
    let err = client(&device).call(Command::Ping).unwrap_err().to_string();
    assert!(err.contains("unsupported_protocol"), "{err}");
    assert!(device.actions().is_empty());
}

#[test]
fn a_silent_device_times_out_and_a_late_answer_is_skipped() {
    let device = SimulatedDevice::new();
    let c = client(&device);
    c.call(Command::Ping).unwrap();

    device.drop_next_reply();
    let err = c
        .call(Command::MouseMove { x: 1, y: 1 })
        .unwrap_err()
        .to_string();
    assert!(err.contains("did not answer"), "{err}");

    // the connection is still good, and ids keep the answers apart
    c.call(Command::MouseMove { x: 2, y: 2 }).unwrap();
    assert_eq!(device.connections(), 1);
}

#[test]
fn a_broken_connection_is_reopened_for_the_next_call_not_retried() {
    let device = SimulatedDevice::new();
    let c = client(&device);
    c.call(Command::Ping).unwrap();

    device.break_connection();
    let err = c
        .call(Command::MouseClick {
            button: Button::Left,
            count: 1,
        })
        .unwrap_err();
    assert!(matches!(err, Error::Backend(_)));
    assert!(
        device.actions().is_empty(),
        "the failed click is not repeated"
    );
    assert_eq!(device.connections(), 1);

    c.call(Command::Ping).unwrap();
    assert_eq!(device.connections(), 2);
    assert_eq!(device.hello_count(), 2, "a new connection says hello again");
}

#[test]
fn an_unplugged_device_is_a_clear_error_and_recovers() {
    let device = SimulatedDevice::new();
    let c = client(&device);
    device.set_plugged(false);
    let err = c.call(Command::Ping).unwrap_err().to_string();
    assert!(err.contains("cannot open the device"), "{err}");
    device.set_plugged(true);
    c.call(Command::Ping).unwrap();
}

#[test]
fn the_emergency_stop_blocks_input_until_it_is_released() {
    let device = SimulatedDevice::new();
    let c = client(&device);
    c.call(Command::Ping).unwrap();

    device.press_stop();
    let err = c
        .call(Command::MouseMove { x: 5, y: 5 })
        .unwrap_err()
        .to_string();
    assert!(err.contains("emergency stop"), "{err}");
    // refused by the host without even sending
    assert_eq!(device.actions(), vec![Action::ReleaseAll]);
    // a ping still works while stopped
    c.call(Command::Ping).unwrap();

    device.release_stop();
    c.call(Command::MouseMove { x: 5, y: 5 }).unwrap();
    assert_eq!(device.actions().last(), Some(&Action::Move(5, 5)));
}

#[test]
fn unknown_events_are_ignored() {
    let device = SimulatedDevice::new();
    let c = client(&device);
    c.call(Command::Ping).unwrap();
    device.send_unknown_event();
    c.call(Command::MouseMove { x: 1, y: 1 }).unwrap();
}

#[test]
fn a_refusal_from_the_device_carries_its_code() {
    let device = SimulatedDevice::new();
    let err = client(&device)
        .call(Command::MouseMove { x: 40000, y: 0 })
        .unwrap_err()
        .to_string();
    assert!(err.contains("bad_args"), "{err}");
}

// ---- the backend ---------------------------------------------------------------------

#[test]
fn moving_converts_desktop_pixels_into_the_device_range() {
    let device = SimulatedDevice::new();
    // the primary monitor is 1920x1080 at the desktop origin
    input(&device, HidSpace::Primary)
        .mouse_move(Point { x: 960, y: 540 })
        .unwrap();
    input(&device, HidSpace::Primary)
        .mouse_move(Point { x: 0, y: 0 })
        .unwrap();
    // each backend is new, so each first move goes through a neighbouring position first: [nudge, move, nudge, move]
    let actions = device.actions();
    let Action::Move(x, y) = actions[1] else {
        panic!()
    };
    assert!(
        // the centre of pixel 960 of 1920 is just right of the middle of the range
        (16385..=16400).contains(&x) && (16390..=16405).contains(&y),
        "{x},{y}"
    );
    let Action::Move(x0, y0) = actions[3] else {
        panic!()
    };
    // the centre of the first pixel: 32767 / (2 * 1920) and 32767 / (2 * 1080)
    assert_eq!((x0, y0), (8, 15));
}

#[test]
fn the_virtual_desktop_space_spans_both_monitors() {
    let device = SimulatedDevice::new();
    let hid = input(&device, HidSpace::VirtualDesktop);
    // the 4K monitor's bottom-right pixel: at the right edge of the desktop, and 2160 of
    // the 2593 desktop rows down (the primary monitor does not reach that far down)
    hid.mouse_move(Point { x: 5759, y: 646 }).unwrap();
    // the primary monitor's origin is in the middle-left of the desktop
    hid.mouse_move(Point { x: 0, y: 0 }).unwrap();
    // [the neighbouring position the first move goes through, the first move, the second move]
    let actions = device.actions();
    let Action::Move(x, y) = actions[1] else {
        panic!()
    };
    assert!(x > 32700, "{x}");
    assert!((27000..27600).contains(&y), "{y}");
    let Action::Move(x, y) = actions[2] else {
        panic!()
    };
    assert!(x < 10, "{x}");
    assert!(
        (19000..20000).contains(&y),
        "the origin is 1513/2593 of the way down: {y}"
    );
}

#[test]
fn a_move_to_the_position_last_sent_goes_through_a_neighbouring_one() {
    // The target drops an absolute position equal to the last one, so a pointer something else has moved would not
    // come back: the same position again is reached from one count away (measured on GNOME, with the device's last
    // position A, the portal's pointer moved to B, and A sent again: the pointer stayed at B).
    let device = SimulatedDevice::new();
    let hid = input(&device, HidSpace::Primary);
    let here = Point { x: 960, y: 540 };
    hid.mouse_move(here).unwrap();
    hid.mouse_move(here).unwrap();
    let moves: Vec<(u16, u16)> = device
        .actions()
        .into_iter()
        .filter_map(|a| match a {
            Action::Move(x, y) => Some((x, y)),
            _ => None,
        })
        .collect();
    let (x, y) = moves[1];
    // [neighbour, target] for the first move (nothing was sent yet), and again for the same target
    assert_eq!(moves, vec![(x + 1, y), (x, y), (x + 1, y), (x, y)]);
}

#[test]
fn a_move_to_another_position_is_a_single_move() {
    let device = SimulatedDevice::new();
    let hid = input(&device, HidSpace::Primary);
    hid.mouse_move(Point { x: 960, y: 540 }).unwrap(); // nudge + move
    hid.mouse_move(Point { x: 100, y: 100 }).unwrap(); // a change by itself: one move
    hid.mouse_move(Point { x: 960, y: 540 }).unwrap(); // back: one move
    let count = device
        .actions()
        .iter()
        .filter(|a| matches!(a, Action::Move(..)))
        .count();
    assert_eq!(count, 4);
}

#[test]
fn a_specific_monitor_space() {
    let device = SimulatedDevice::new();
    let hid = input(&device, HidSpace::Monitor(0));
    hid.mouse_move(Point { x: 1920, y: -1513 }).unwrap();
    let Action::Move(x, y) = device.actions()[0] else {
        panic!()
    };
    assert!(x < 10 && y < 10, "{x},{y}");
    // a space that matches no monitor is an error, nothing is sent
    let none = input(&SimulatedDevice::new(), HidSpace::Monitor(9));
    assert!(none.mouse_move(Point { x: 0, y: 0 }).is_err());
}

#[test]
fn capabilities_follow_hid_space() {
    let device = SimulatedDevice::new();
    let caps = |space| input(&device, space).capabilities();
    assert_eq!(caps(HidSpace::Primary).monitors, MonitorReach::PrimaryOnly);
    assert_eq!(caps(HidSpace::VirtualDesktop).monitors, MonitorReach::All);
    assert_eq!(
        caps(HidSpace::Monitor(1)).monitors,
        MonitorReach::Only(vec![1])
    );
    let c: Capabilities = caps(HidSpace::Primary);
    assert!(c.secure_desktop && c.pre_boot && !c.needs_target_software);
    assert_eq!(c.hid_space, Some(HidSpace::Primary));
}

#[test]
fn clicks_buttons_and_scrolling_pass_through() {
    let device = SimulatedDevice::new();
    let hid = input(&device, HidSpace::Primary);
    hid.mouse_click(MouseButton::Right, 2).unwrap();
    hid.mouse_button(MouseButton::Left, true).unwrap();
    hid.mouse_button(MouseButton::Left, false).unwrap();
    hid.scroll(0, 3).unwrap();
    hid.scroll(0, 0).unwrap(); // nothing to do, nothing sent
    assert_eq!(
        device.actions(),
        vec![
            Action::Click(Button::Right, 2),
            Action::Button(Button::Left, true),
            Action::Button(Button::Left, false),
            Action::Scroll(0, 3),
        ]
    );
}

#[test]
fn a_relative_move_reaches_the_device_and_a_slip_of_digits_does_not() {
    let device = SimulatedDevice::new();
    let hid = input(&device, HidSpace::Primary);
    hid.move_relative(300, -40).unwrap();
    hid.move_relative(0, 0).unwrap(); // nothing to do, nothing sent
    let err = hid.move_relative(MAX_REL + 1, 0).unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)), "{err:?}");
    assert_eq!(device.actions(), vec![Action::MoveRel(300, -40)]);
}

#[test]
fn the_simulated_device_refuses_a_relative_move_out_of_range() {
    let device = SimulatedDevice::new();
    let client = client(&device);
    client
        .call(Command::MouseMoveRel {
            dx: MAX_REL + 1,
            dy: 0,
        })
        .unwrap_err();
    assert!(device.actions().is_empty());
}

#[test]
fn key_combinations_become_modifier_masks_and_usages() {
    let device = SimulatedDevice::new();
    let hid = input(&device, HidSpace::Primary);
    hid.key(&"ctrl+c".parse().unwrap()).unwrap();
    hid.key(&"meta".parse().unwrap()).unwrap();
    assert!(hid.key(&"!".parse().unwrap()).is_err());
    assert_eq!(
        device.actions(),
        vec![Action::KeyTap(0x01, 0x06), Action::KeyTap(0x08, 0)]
    );
}

#[test]
fn text_is_typed_as_taps_on_a_us_layout() {
    let device = SimulatedDevice::new();
    input(&device, HidSpace::Primary).type_text("Hi!").unwrap();
    assert_eq!(
        device.actions(),
        vec![
            Action::KeyTap(SHIFT, 0x0B),
            Action::KeyTap(0, 0x0C),
            Action::KeyTap(SHIFT, 0x1E),
        ]
    );
}

#[test]
fn long_text_is_sent_in_chunks_that_fit_a_line() {
    let device = SimulatedDevice::new();
    let text = "x".repeat(100);
    input(&device, HidSpace::Primary).type_text(&text).unwrap();
    assert_eq!(device.actions().len(), 100);
    assert!(device
        .actions()
        .iter()
        .all(|a| *a == Action::KeyTap(0, 0x1B)));
}

#[test]
fn text_with_an_untypeable_character_sends_nothing() {
    let device = SimulatedDevice::new();
    let err = input(&device, HidSpace::Primary)
        .type_text("hello 日本語")
        .unwrap_err();
    assert!(matches!(err, Error::InvalidArgument(_)));
    assert!(err.to_string().contains("日"), "{err}");
    assert!(
        device.actions().is_empty(),
        "nothing is typed before the check"
    );
    input(&device, HidSpace::Primary).type_text("").unwrap();
}

/// Needs the real device: `HID_SERIAL_PORT=/dev/ttyACM0 cargo test -p hid-serial -- --ignored`
#[test]
#[ignore = "needs the USB HID device (set HID_SERIAL_PORT)"]
fn real_device_answers_hello_and_ping() {
    let port = std::env::var("HID_SERIAL_PORT").expect("set HID_SERIAL_PORT");
    let client = HidClient::serial(port);
    client.call(Command::Ping).unwrap();
    let info = client.device_info().unwrap();
    eprintln!("device: {info:?}");
    assert_eq!(info.protocol, PROTOCOL_VERSION);
}

// ---- checks (the doctor tool) ----------------------------------------------------

#[test]
fn checks_report_a_device_that_answers_and_say_what_it_is() {
    let device = SimulatedDevice::new();
    let checks = input(&device, HidSpace::Primary).checks();
    let by_name = |name: &str| checks.iter().find(|c| c.name == name).unwrap().clone();
    assert_eq!(by_name("hid.device").status, computer_use_core::Health::Ok);
    assert!(
        by_name("hid.device").detail.contains("protocol"),
        "{}",
        by_name("hid.device").detail
    );
    assert_eq!(by_name("hid.space").status, computer_use_core::Health::Ok);
    assert!(
        device.actions().is_empty(),
        "a check moves and types nothing"
    );
}

#[test]
fn checks_fail_for_an_unplugged_device_and_for_a_hid_space_that_matches_no_monitor() {
    let device = SimulatedDevice::new();
    device.set_plugged(false);
    let checks = input(&device, HidSpace::Monitor(7)).checks();
    let status = |name: &str| checks.iter().find(|c| c.name == name).unwrap().status;
    assert_eq!(status("hid.device"), computer_use_core::Health::Fail);
    assert_eq!(status("hid.space"), computer_use_core::Health::Fail);
}

#[test]
fn hello_tells_the_host_about_an_emergency_stop_that_was_engaged_before_it_connected() {
    let device = SimulatedDevice::new();
    device.press_stop();
    let client = client(&device);
    client.call(Command::Ping).unwrap();
    assert!(client.is_stopped(), "learned from hello, not from an event");
    assert_eq!(client.device_info().unwrap().stopped, Some(true));
    // so a gated command is refused here, without being sent
    let refused = client
        .call(Command::MouseClick {
            button: Button::Left,
            count: 1,
        })
        .unwrap_err();
    assert!(refused.to_string().contains("emergency stop"), "{refused}");
    assert!(!device.commands().iter().any(|c| c == "mouse_click"));
    // released: the resume event clears it
    device.release_stop();
    client.call(Command::Ping).unwrap();
    assert!(!client.is_stopped());
}

#[test]
fn checks_see_an_emergency_stop_from_hello_and_send_no_probe() {
    let device = SimulatedDevice::new();
    device.press_stop();
    let backend = input(&device, HidSpace::Primary);
    let checks = backend.checks();
    let by_name = |name: &str| checks.iter().find(|c| c.name == name).unwrap().clone();
    assert_eq!(by_name("hid.device").status, computer_use_core::Health::Ok);
    assert_eq!(by_name("hid.stop").status, computer_use_core::Health::Fail);
    assert!(
        by_name("hid.stop").detail.contains("KEY2"),
        "{}",
        by_name("hid.stop").detail
    );
    assert_eq!(device.commands(), ["hello", "ping"], "asked, not probed");

    device.release_stop();
    let checks = backend.checks();
    assert_eq!(
        checks.iter().find(|c| c.name == "hid.stop").unwrap().status,
        computer_use_core::Health::Ok
    );
    // and one pressed while the host is connected arrives as an event
    device.press_stop();
    let checks = backend.checks();
    assert_eq!(
        checks.iter().find(|c| c.name == "hid.stop").unwrap().status,
        computer_use_core::Health::Fail
    );
    assert!(
        !device.commands().iter().any(|c| c == "mouse_move_rel"),
        "no probe was sent"
    );
    assert_eq!(
        device.actions(),
        vec![Action::ReleaseAll, Action::ReleaseAll]
    );
}

#[test]
fn firmware_that_predates_the_field_is_asked_with_the_zero_length_move() {
    let device = SimulatedDevice::new().without_stopped_in_hello();
    device.press_stop();
    let backend = input(&device, HidSpace::Primary);
    let checks = backend.checks();
    let by_name = |name: &str| checks.iter().find(|c| c.name == name).unwrap().clone();
    // hello did not say, so a ping cannot tell and the probe is what finds the stop
    assert_eq!(by_name("hid.stop").status, computer_use_core::Health::Fail);
    assert!(device.commands().iter().any(|c| c == "mouse_move_rel"));
    assert_eq!(
        device.actions(),
        vec![Action::ReleaseAll],
        "the probe moved nothing"
    );

    device.release_stop();
    assert_eq!(
        backend
            .checks()
            .iter()
            .find(|c| c.name == "hid.stop")
            .unwrap()
            .status,
        computer_use_core::Health::Ok
    );
    assert_eq!(device.actions(), vec![Action::ReleaseAll]);
}

#[test]
fn a_device_that_does_not_say_leaves_the_field_unknown_not_false() {
    let device = SimulatedDevice::new().without_stopped_in_hello();
    let client = client(&device);
    client.call(Command::Ping).unwrap();
    assert_eq!(client.device_info().unwrap().stopped, None);
    assert!(!client.is_stopped());
}
