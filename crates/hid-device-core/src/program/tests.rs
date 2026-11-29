use super::*;
use crate::report::{keyboard_report, mouse_report, KEYBOARD_RELEASED};
use crate::{Button, Device, Hid, HidReports, Reply};

fn play(mut p: Program, stopped: bool) -> std::vec::Vec<Step> {
    let mut out = std::vec::Vec::new();
    while let Some(s) = p.next_step(stopped) {
        out.push(s);
    }
    out
}

fn recorded(f: impl FnOnce(&mut HidReports<Recorder>)) -> Program {
    let mut h = HidReports::new(Recorder::new());
    f(&mut h);
    h.usb().take()
}

#[test]
fn a_program_plays_back_in_order() {
    let p = recorded(|h| h.key_tap(0, 0x04));
    let steps = play(p, false);
    assert_eq!(steps[0], Step::Keyboard(keyboard_report(0, 0x04)));
    assert!(matches!(steps[1], Step::Wait(_)));
    assert_eq!(steps[2], Step::Keyboard(KEYBOARD_RELEASED));
}

#[test]
fn a_program_that_is_taken_leaves_the_recorder_empty() {
    let mut h = HidReports::new(Recorder::new());
    h.key_tap(0, 4);
    assert!(!h.usb().take().is_empty());
    assert!(h.usb().take().is_empty(), "taking resets it");
}

#[test]
fn a_stop_in_the_middle_of_a_shortcut_lets_go_of_the_keys() {
    // ctrl+c: modifier down, key down, key up (modifier still), release all
    let mut p = recorded(|h| h.key_tap(0x01, 0x06));
    let mut played = std::vec::Vec::new();
    // play the first two steps normally, then the stop arrives
    played.push(p.next_step(false).unwrap()); // ctrl down
    played.push(p.next_step(false).unwrap()); // the lead-in pause
                                              // stopped from here on: the key press is dropped, but the releases still go out
    while let Some(s) = p.next_step(true) {
        played.push(s);
    }
    let keyboard: std::vec::Vec<_> = played
        .iter()
        .filter_map(|s| {
            if let Step::Keyboard(r) = s {
                Some(*r)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        keyboard.first(),
        Some(&keyboard_report(0x01, 0)),
        "ctrl went down"
    );
    assert!(
        !keyboard.contains(&keyboard_report(0x01, 0x06)),
        "the key itself was never pressed"
    );
    assert_eq!(
        keyboard.last(),
        Some(&KEYBOARD_RELEASED),
        "and everything is released at the end"
    );
}

#[test]
fn while_stopped_nothing_that_presses_is_played() {
    let steps = play(recorded(|h| h.key_tap(0, 0x04)), true);
    assert_eq!(
        steps,
        vec![Step::Keyboard(KEYBOARD_RELEASED)],
        "only the release survives"
    );

    let steps = play(
        recorded(|h| {
            h.mouse_move(100, 100);
            h.mouse_click(Button::Left, 2);
            h.scroll(0, 5);
        }),
        true,
    );
    // the moves, presses and wheel movements are gone; only button-up reports remain
    assert!(
        steps
            .iter()
            .all(|s| matches!(s, Step::Mouse(r) if r[0] == 0 && r[5] == 0 && r[6] == 0)),
        "{steps:?}"
    );
    assert!(
        steps.iter().all(|s| !matches!(s, Step::Wait(_))),
        "no pauses while stopped"
    );
}

#[test]
fn a_stopped_program_ends() {
    let mut p = recorded(|h| h.key_tap(0, 4));
    while p.next_step(true).is_some() {}
    assert_eq!(p.next_step(true), None);
    assert_eq!(p.next_step(false), None, "the cursor stays at the end");
}

#[test]
fn an_empty_program_plays_nothing() {
    assert!(play(Program::new(), false).is_empty());
    assert!(play(Program::new(), true).is_empty());
}

#[test]
fn the_largest_command_fits() {
    // 32 shortcuts with a modifier: the worst case for key_taps
    let p = recorded(|h| {
        for _ in 0..32 {
            h.key_tap(0x0F, 0x73);
        }
    });
    assert!(!p.overflowed(), "{} steps", p.len());
    assert!(p.len() <= PROGRAM_CAPACITY);
}

#[test]
fn the_largest_scroll_fits() {
    let p = recorded(|h| h.scroll(i32::MAX, i32::MIN));
    assert!(!p.overflowed(), "{} steps", p.len());
}

#[test]
fn a_program_too_big_is_flagged_not_silently_cut() {
    let p = recorded(|h| {
        for _ in 0..80 {
            h.key_tap(0x0F, 0x73);
        }
    });
    assert!(p.overflowed());
    assert_eq!(p.len(), PROGRAM_CAPACITY);
}

#[test]
fn a_device_command_records_a_program_the_firmware_can_play() {
    let mut device = Device::new("t", "t");
    let mut h = HidReports::new(Recorder::new());
    let mut reply = Reply::new();
    device.handle_line(
        br#"{"id":1,"cmd":"hello","protocol":1}"#,
        0,
        &mut h,
        &mut reply,
    );
    h.usb().take();
    device.handle_line(
        br#"{"id":2,"cmd":"mouse_move","x":1000,"y":2000}"#,
        1,
        &mut h,
        &mut reply,
    );
    let steps = play(h.usb().take(), false);
    assert_eq!(steps, vec![Step::Mouse(mouse_report(0, 1000, 2000, 0, 0))]);
    assert!(reply.contains(r#""ok":true"#));
}

#[test]
fn the_emergency_stop_records_a_release_that_survives_the_stop() {
    let mut device = Device::new("t", "t");
    let mut h = HidReports::new(Recorder::new());
    let mut reply = Reply::new();
    device.handle_line(
        br#"{"id":1,"cmd":"hello","protocol":1}"#,
        0,
        &mut h,
        &mut reply,
    );
    device.handle_line(
        br#"{"id":2,"cmd":"mouse_button","button":"left","pressed":true}"#,
        0,
        &mut h,
        &mut reply,
    );
    h.usb().take();

    device.press_stop(&mut h, &mut reply);
    // the release must be playable even though the device is now stopped
    let steps = play(h.usb().take(), true);
    assert_eq!(
        steps,
        vec![
            Step::Keyboard(KEYBOARD_RELEASED),
            Step::Mouse(mouse_report(0, 0, 0, 0, 0))
        ]
    );
}
