use super::*;
use crate::report::{keyboard_report, mouse_report, rel_mouse_report};
use crate::MOUSE_MAX;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Out {
    Key([u8; KEYBOARD_REPORT_LEN]),
    Mouse([u8; MOUSE_REPORT_LEN]),
    Rel([u8; REL_MOUSE_REPORT_LEN]),
    Wait(u32),
}

#[derive(Default)]
struct Log(Vec<Out>);

impl UsbOut for Log {
    fn keyboard(&mut self, report: [u8; KEYBOARD_REPORT_LEN]) {
        self.0.push(Out::Key(report));
    }
    fn mouse(&mut self, report: [u8; MOUSE_REPORT_LEN]) {
        self.0.push(Out::Mouse(report));
    }
    fn rel_mouse(&mut self, report: [u8; REL_MOUSE_REPORT_LEN]) {
        self.0.push(Out::Rel(report));
    }
    fn delay_ms(&mut self, ms: u32) {
        self.0.push(Out::Wait(ms));
    }
}

fn hid() -> HidReports<Log> {
    HidReports::new(Log::default())
}

fn out(h: &mut HidReports<Log>) -> Vec<Out> {
    std::mem::take(&mut h.usb().0)
}

const CTRL: u8 = 0x01;

// ---- keyboard --------------------------------------------------------------------

#[test]
fn a_plain_key_is_pressed_held_and_released() {
    let mut h = hid();
    h.key_tap(0, 0x04);
    assert_eq!(
        out(&mut h),
        vec![
            Out::Key(keyboard_report(0, 0x04)),
            Out::Wait(HOLD_MS),
            Out::Key(KEYBOARD_RELEASED),
            Out::Wait(GAP_MS),
        ]
    );
}

#[test]
fn a_shortcut_presses_the_modifier_before_the_key_and_releases_in_reverse() {
    let mut h = hid();
    h.key_tap(CTRL, 0x06); // ctrl+c
    assert_eq!(
        out(&mut h),
        vec![
            Out::Key(keyboard_report(CTRL, 0)),
            Out::Wait(MODIFIER_LEAD_MS),
            Out::Key(keyboard_report(CTRL, 0x06)),
            Out::Wait(HOLD_MS),
            Out::Key(keyboard_report(CTRL, 0)),
            Out::Key(KEYBOARD_RELEASED),
            Out::Wait(GAP_MS),
        ]
    );
}

#[test]
fn a_lone_modifier_is_pressed_and_released() {
    let mut h = hid();
    h.key_tap(0x08, 0); // the Windows key alone
    assert_eq!(
        out(&mut h),
        vec![
            Out::Key(keyboard_report(0x08, 0)),
            Out::Wait(HOLD_MS),
            Out::Key(KEYBOARD_RELEASED),
            Out::Wait(GAP_MS),
        ]
    );
}

#[test]
fn every_key_tap_ends_with_everything_released() {
    for (modifiers, usage) in [(0, 4), (CTRL, 6), (0x0F, 0x73), (0x02, 0x1E), (0x08, 0)] {
        let mut h = hid();
        h.key_tap(modifiers, usage);
        let reports: Vec<_> = out(&mut h)
            .into_iter()
            .filter_map(|o| if let Out::Key(r) = o { Some(r) } else { None })
            .collect();
        assert_eq!(
            *reports.last().unwrap(),
            KEYBOARD_RELEASED,
            "{modifiers:#x} {usage:#x}"
        );
        // never more than one key slot is used
        assert!(reports.iter().all(|r| r[3..].iter().all(|b| *b == 0)));
    }
}

#[test]
fn typed_text_has_a_gap_between_keys() {
    let mut h = hid();
    h.key_tap(0, 0x0B);
    h.key_tap(0, 0x0B); // the same letter twice must be released in between
    let keys: Vec<_> = out(&mut h)
        .into_iter()
        .filter_map(|o| if let Out::Key(r) = o { Some(r) } else { None })
        .collect();
    assert_eq!(
        keys,
        vec![
            keyboard_report(0, 0x0B),
            KEYBOARD_RELEASED,
            keyboard_report(0, 0x0B),
            KEYBOARD_RELEASED
        ]
    );
}

// ---- pointer ----------------------------------------------------------------------

#[test]
fn a_move_sends_the_absolute_position() {
    let mut h = hid();
    h.mouse_move(16384, 100);
    assert_eq!(
        out(&mut h),
        vec![Out::Mouse(mouse_report(0, 16384, 100, 0, 0))]
    );
}

#[test]
fn the_position_is_kept_when_a_button_changes() {
    let mut h = hid();
    h.mouse_move(1000, 2000);
    out(&mut h);
    h.mouse_button(Button::Left, true);
    assert_eq!(
        out(&mut h),
        vec![Out::Mouse(mouse_report(1, 1000, 2000, 0, 0))]
    );
    h.mouse_button(Button::Left, false);
    assert_eq!(
        out(&mut h),
        vec![Out::Mouse(mouse_report(0, 1000, 2000, 0, 0))]
    );
}

#[test]
fn a_drag_carries_the_button_while_the_pointer_moves() {
    let mut h = hid();
    h.mouse_move(100, 100);
    h.mouse_button(Button::Left, true);
    h.mouse_move(900, 700);
    h.mouse_button(Button::Left, false);
    assert_eq!(
        out(&mut h),
        vec![
            Out::Mouse(mouse_report(0, 100, 100, 0, 0)),
            Out::Mouse(mouse_report(1, 100, 100, 0, 0)),
            Out::Mouse(mouse_report(1, 900, 700, 0, 0)),
            Out::Mouse(mouse_report(0, 900, 700, 0, 0)),
        ]
    );
}

#[test]
fn buttons_are_independent() {
    let mut h = hid();
    h.mouse_button(Button::Left, true);
    h.mouse_button(Button::Right, true);
    h.mouse_button(Button::Middle, true);
    h.mouse_button(Button::Left, false);
    let last = out(&mut h).pop().unwrap();
    assert_eq!(last, Out::Mouse(mouse_report(0b110, 0, 0, 0, 0)));
}

#[test]
fn a_click_is_a_press_a_hold_and_a_release() {
    let mut h = hid();
    h.mouse_move(5, 6);
    out(&mut h);
    h.mouse_click(Button::Right, 1);
    assert_eq!(
        out(&mut h),
        vec![
            Out::Mouse(mouse_report(2, 5, 6, 0, 0)),
            Out::Wait(HOLD_MS),
            Out::Mouse(mouse_report(0, 5, 6, 0, 0)),
        ]
    );
}

#[test]
fn a_double_click_has_a_short_gap_between_the_clicks() {
    let mut h = hid();
    h.mouse_click(Button::Left, 2);
    assert_eq!(
        out(&mut h),
        vec![
            Out::Mouse(mouse_report(1, 0, 0, 0, 0)),
            Out::Wait(HOLD_MS),
            Out::Mouse(mouse_report(0, 0, 0, 0, 0)),
            Out::Wait(GAP_MS),
            Out::Mouse(mouse_report(1, 0, 0, 0, 0)),
            Out::Wait(HOLD_MS),
            Out::Mouse(mouse_report(0, 0, 0, 0, 0)),
        ]
    );
}

// A double click must stay far inside the system double-click time (500 ms by default).
const _: () = assert!(2 * HOLD_MS + GAP_MS < 200);

#[test]
fn a_triple_click_has_three_presses() {
    let mut h = hid();
    h.mouse_click(Button::Left, 3);
    let presses = out(&mut h)
        .into_iter()
        .filter(|o| matches!(o, Out::Mouse(r) if r[0] == 1))
        .count();
    assert_eq!(presses, 3);
}

// ---- scrolling --------------------------------------------------------------------

fn wheel_reports(h: &mut HidReports<Log>) -> Vec<(i8, i8)> {
    out(h)
        .into_iter()
        .filter_map(|o| {
            if let Out::Mouse(r) = o {
                Some((r[5] as i8, r[6] as i8))
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn scrolling_down_is_a_negative_wheel_value() {
    let mut h = hid();
    h.scroll(0, 3); // three notches down
    assert_eq!(wheel_reports(&mut h), vec![(-3, 0)]);
    h.scroll(0, -2); // two notches up
    assert_eq!(wheel_reports(&mut h), vec![(2, 0)]);
}

#[test]
fn scrolling_right_is_a_positive_pan_value() {
    let mut h = hid();
    h.scroll(4, 0);
    assert_eq!(wheel_reports(&mut h), vec![(0, 4)]);
    h.scroll(-1, 0);
    assert_eq!(wheel_reports(&mut h), vec![(0, -1)]);
}

#[test]
fn a_long_scroll_is_split_into_steps_a_report_can_carry() {
    let mut h = hid();
    h.scroll(0, 300);
    assert_eq!(wheel_reports(&mut h), vec![(-127, 0), (-127, 0), (-46, 0)]);
    h.scroll(0, -254);
    assert_eq!(wheel_reports(&mut h), vec![(127, 0), (127, 0)]);
    h.scroll(1000, 0);
    let steps = wheel_reports(&mut h);
    assert_eq!(steps.iter().map(|s| s.1 as i32).sum::<i32>(), 1000);
    // 1000 = 7 full steps of 127 and a remainder of 111
    let pans: Vec<i8> = steps.iter().map(|s| s.1).collect();
    assert_eq!(pans, vec![127, 127, 127, 127, 127, 127, 127, 111]);
}

#[test]
fn scrolling_in_both_directions_does_both() {
    let mut h = hid();
    h.scroll(2, 3);
    assert_eq!(wheel_reports(&mut h), vec![(-3, 0), (0, 2)]);
}

#[test]
fn scrolling_nothing_sends_nothing() {
    let mut h = hid();
    h.scroll(0, 0);
    assert!(out(&mut h).is_empty());
}

#[test]
fn an_absurd_scroll_is_cut_off_instead_of_keeping_the_device_busy() {
    let mut h = hid();
    // a slip of a few digits, or the extremes: must neither panic nor send millions of reports
    for (dx, dy) in [
        (0, 100_000),
        (0, -100_000),
        (100_000, 0),
        (i32::MIN, i32::MAX),
        (i32::MAX, i32::MIN),
    ] {
        h.scroll(dx, dy);
        let steps = wheel_reports(&mut h);
        assert!(!steps.is_empty(), "{dx} {dy}");
        assert!(
            steps.len() as u32 <= 2 * MAX_WHEEL_REPORTS,
            "{dx} {dy}: {} reports",
            steps.len()
        );
        assert!(steps
            .iter()
            .all(|s| s.0.unsigned_abs() <= 127 && s.1.unsigned_abs() <= 127));
    }
}

#[test]
fn the_cut_off_is_far_beyond_any_real_scroll() {
    let mut h = hid();
    let limit = (MAX_WHEEL_REPORTS as i32) * 127;
    h.scroll(0, limit);
    let steps = wheel_reports(&mut h);
    assert_eq!(
        steps.iter().map(|s| -(s.0 as i32)).sum::<i32>(),
        limit,
        "all of it is sent"
    );
    h.scroll(0, limit + 500);
    let total: i32 = wheel_reports(&mut h).iter().map(|s| -(s.0 as i32)).sum();
    assert_eq!(total, limit, "only the part up to the limit");
}

#[test]
fn scrolling_keeps_the_pointer_where_it_is() {
    let mut h = hid();
    h.mouse_move(777, 888);
    out(&mut h);
    h.scroll(0, 1);
    assert_eq!(
        out(&mut h),
        vec![Out::Mouse(mouse_report(0, 777, 888, -1, 0))]
    );
}

// ---- release ----------------------------------------------------------------------

#[test]
fn release_all_lets_go_of_keys_and_buttons_but_keeps_the_position() {
    let mut h = hid();
    h.mouse_move(MOUSE_MAX, 123);
    h.mouse_button(Button::Left, true);
    h.mouse_button(Button::Right, true);
    out(&mut h);
    h.release_all();
    assert_eq!(
        out(&mut h),
        vec![
            Out::Key(KEYBOARD_RELEASED),
            Out::Mouse(mouse_report(0, MOUSE_MAX, 123, 0, 0))
        ]
    );
    // and the held state is really gone: the next move carries no button
    h.mouse_move(1, 1);
    assert_eq!(out(&mut h), vec![Out::Mouse(mouse_report(0, 1, 1, 0, 0))]);
}

// ---- together with the protocol layer -----------------------------------------------

#[test]
fn a_device_drives_the_reports_end_to_end() {
    use crate::{Device, Reply};

    let mut device = Device::new("t", "t");
    let mut h = hid();
    let mut reply = Reply::new();
    for (line, now) in [
        (r#"{"id":1,"cmd":"hello","protocol":1}"#, 0),
        (r#"{"id":2,"cmd":"mouse_move","x":32767,"y":0}"#, 1),
        (
            r#"{"id":3,"cmd":"mouse_button","button":"left","pressed":true}"#,
            2,
        ),
        (r#"{"id":4,"cmd":"key_tap","modifiers":1,"usage":6}"#, 3),
    ] {
        device.handle_line(line.as_bytes(), now, &mut h, &mut reply);
        assert!(reply.contains(r#""ok":true"#), "{line}: {reply}");
    }
    out(&mut h);

    // a held button that nobody releases is let go after ten quiet seconds
    assert!(!device.tick(5_000, &mut h));
    assert!(device.tick(12_003, &mut h));
    assert_eq!(
        out(&mut h),
        vec![
            Out::Key(KEYBOARD_RELEASED),
            Out::Mouse(mouse_report(0, MOUSE_MAX, 0, 0, 0))
        ]
    );
}

#[test]
fn the_emergency_stop_releases_through_the_reports() {
    use crate::{Device, Reply};

    let mut device = Device::new("t", "t");
    let mut h = hid();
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
    out(&mut h);
    device.press_stop(&mut h, &mut reply);
    assert_eq!(
        out(&mut h),
        vec![
            Out::Key(KEYBOARD_RELEASED),
            Out::Mouse(mouse_report(0, 0, 0, 0, 0))
        ],
        "the button is released the moment the stop is pressed"
    );
}

#[test]
fn a_move_to_the_exact_corner_is_never_an_all_zero_report() {
    // Windows ignores an all-zero report, so the pointer would stay put (measured on a unit).
    let mut h = hid();
    h.mouse_move(0, 0);
    assert_eq!(out(&mut h), vec![Out::Mouse(mouse_report(0, 0, 1, 0, 0))]);
    // Elsewhere, and with a button held, the position is exactly what was asked for.
    h.mouse_move(0, 5);
    assert_eq!(out(&mut h), vec![Out::Mouse(mouse_report(0, 0, 5, 0, 0))]);
    h.mouse_button(Button::Left, true);
    out(&mut h);
    h.mouse_move(0, 0);
    assert_eq!(out(&mut h), vec![Out::Mouse(mouse_report(1, 0, 0, 0, 0))]);
}

// ---- relative mouse -------------------------------------------------------------------

#[test]
fn a_small_relative_move_is_one_report() {
    let mut h = hid();
    h.mouse_move_rel(10, -5);
    assert_eq!(
        out(&mut h),
        vec![
            Out::Rel(rel_mouse_report(0, 10, -5, 0)),
            Out::Wait(REL_GAP_MS)
        ]
    );
}

#[test]
fn a_large_relative_move_is_split_into_reports_a_byte_can_carry() {
    let mut h = hid();
    h.mouse_move_rel(300, -130);
    let reports: Vec<_> = out(&mut h)
        .into_iter()
        .filter_map(|o| match o {
            Out::Rel(r) => Some((r[1] as i8, r[2] as i8)),
            _ => None,
        })
        .collect();
    assert_eq!(reports, vec![(127, -127), (127, -3), (46, 0)]);
    assert_eq!(reports.iter().map(|r| r.0 as i32).sum::<i32>(), 300);
    assert_eq!(reports.iter().map(|r| r.1 as i32).sum::<i32>(), -130);
}

#[test]
fn a_relative_move_of_nothing_sends_nothing() {
    let mut h = hid();
    h.mouse_move_rel(0, 0);
    assert!(out(&mut h).is_empty());
}

#[test]
fn a_relative_move_carries_the_held_buttons_for_a_drag() {
    let mut h = hid();
    h.mouse_button(Button::Left, true);
    out(&mut h);
    h.mouse_move_rel(5, 0);
    assert_eq!(out(&mut h)[0], Out::Rel(rel_mouse_report(1, 5, 0, 0)));
}

#[test]
fn a_huge_relative_move_is_cut_off_instead_of_keeping_the_device_busy() {
    let mut h = hid();
    h.mouse_move_rel(i32::MAX, 0);
    let reports = out(&mut h)
        .into_iter()
        .filter(|o| matches!(o, Out::Rel(_)))
        .count();
    assert_eq!(reports as u32, MAX_REL_REPORTS);
}
