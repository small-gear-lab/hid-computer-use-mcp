use super::*;

/// Feeds a level every `step` ms from `from` to `to` (inclusive) and returns the actions.
fn hold(
    b: &mut StopButtons,
    key1: bool,
    key2: bool,
    from: u64,
    to: u64,
    step: u64,
) -> Vec<ButtonAction> {
    let mut actions = Vec::new();
    let mut t = from;
    while t <= to {
        if let Some(a) = b.update(key1, key2, t) {
            actions.push(a);
        }
        t += step;
    }
    actions
}

#[test]
fn nothing_happens_while_nothing_is_pressed() {
    let mut b = StopButtons::new();
    assert!(hold(&mut b, false, false, 0, 10_000, 10).is_empty());
    assert!(!b.any_held());
}

#[test]
fn key1_stops_once_after_the_debounce_time() {
    let mut b = StopButtons::new();
    let actions = hold(&mut b, true, false, 0, 1_000, 10);
    assert_eq!(
        actions,
        vec![ButtonAction::Stop],
        "once, however long it is held"
    );
    assert!(b.any_held());
}

#[test]
fn key2_resumes() {
    let mut b = StopButtons::new();
    assert_eq!(
        hold(&mut b, false, true, 0, 500, 10),
        vec![ButtonAction::Resume]
    );
}

#[test]
fn the_press_is_believed_only_after_the_debounce_time() {
    let mut b = StopButtons::new();
    assert_eq!(
        b.update(true, false, 100),
        None,
        "first sight of the new level"
    );
    assert_eq!(
        b.update(true, false, 100 + DEBOUNCE_MS - 1),
        None,
        "not long enough"
    );
    assert_eq!(
        b.update(true, false, 100 + DEBOUNCE_MS),
        Some(ButtonAction::Stop),
        "exactly the debounce time"
    );
}

#[test]
fn contact_bounce_does_not_trigger_or_repeat() {
    let mut b = StopButtons::new();
    // a noisy press: flickers for 20 ms, then settles
    let mut t = 0;
    for level in [true, false, true, false, true, false, true] {
        assert_eq!(b.update(level, false, t), None, "at {t}");
        t += 3;
    }
    // settles low: no press was ever believed
    assert!(hold(&mut b, false, false, t, t + 200, 5).is_empty());
    // a genuine press afterwards is a single stop
    assert_eq!(
        hold(&mut b, true, false, t + 300, t + 600, 5),
        vec![ButtonAction::Stop]
    );
}

#[test]
fn a_short_blip_shorter_than_the_debounce_time_is_ignored() {
    let mut b = StopButtons::new();
    assert_eq!(b.update(true, false, 0), None);
    assert_eq!(b.update(true, false, DEBOUNCE_MS - 10), None);
    assert_eq!(
        b.update(false, false, DEBOUNCE_MS - 5),
        None,
        "released before it counted"
    );
    assert!(hold(&mut b, false, false, 100, 500, 5).is_empty());
    assert!(!b.any_held());
}

#[test]
fn releasing_and_pressing_again_acts_again() {
    let mut b = StopButtons::new();
    let mut all = hold(&mut b, true, false, 0, 200, 10);
    all.extend(hold(&mut b, false, false, 210, 400, 10));
    all.extend(hold(&mut b, true, false, 410, 600, 10));
    assert_eq!(all, vec![ButtonAction::Stop, ButtonAction::Stop]);
}

#[test]
fn stop_and_resume_in_turn() {
    let mut b = StopButtons::new();
    let mut all = hold(&mut b, true, false, 0, 100, 10);
    all.extend(hold(&mut b, false, false, 110, 300, 10));
    all.extend(hold(&mut b, false, true, 310, 500, 10));
    assert_eq!(all, vec![ButtonAction::Stop, ButtonAction::Resume]);
}

#[test]
fn if_both_are_pressed_together_the_stop_wins() {
    let mut b = StopButtons::new();
    let actions = hold(&mut b, true, true, 0, 500, 10);
    assert_eq!(
        actions.first(),
        Some(&ButtonAction::Stop),
        "stop is the safe choice"
    );
}

#[test]
fn a_button_held_from_power_on_still_acts_once() {
    // pressed already at the first sample (for example held while plugging in)
    let mut b = StopButtons::new();
    let actions = hold(&mut b, true, false, 5_000, 6_000, 10);
    assert_eq!(actions, vec![ButtonAction::Stop]);
}

#[test]
fn a_huge_timestamp_does_not_overflow() {
    let mut b = StopButtons::new();
    assert!(hold(&mut b, true, false, u64::MAX - 1_000, u64::MAX - 1, 10).len() <= 1);
}

#[test]
fn held_says_which_buttons_are_down() {
    let mut b = StopButtons::new();
    hold(&mut b, true, false, 0, 100, 10);
    assert_eq!(b.held(), (true, false));
    hold(&mut b, true, true, 110, 300, 10);
    assert_eq!(b.held(), (true, true));
    hold(&mut b, false, false, 310, 500, 10);
    assert_eq!(b.held(), (false, false));
}

/// Feeds the gesture a level every 10 ms; returns the times at which it fired.
fn gesture(g: &mut MenuGesture, key1: bool, key2: bool, from: u64, to: u64) -> Vec<u64> {
    (from..=to)
        .step_by(10)
        .filter(|t| g.update(key1, key2, *t))
        .collect()
}

#[test]
fn both_buttons_held_long_enough_open_the_menu_once() {
    let mut g = MenuGesture::new();
    let fired = gesture(&mut g, true, true, 0, 10_000);
    assert_eq!(fired, vec![MENU_HOLD_MS]);
}

#[test]
fn one_button_or_a_short_hold_never_opens_the_menu() {
    let mut g = MenuGesture::new();
    assert!(gesture(&mut g, true, false, 0, 10_000).is_empty());
    assert!(gesture(&mut g, false, true, 10_010, 20_000).is_empty());
    // both, but let go just before the time is up
    assert!(gesture(&mut g, true, true, 20_010, 20_010 + MENU_HOLD_MS - 10).is_empty());
}

#[test]
fn letting_go_of_one_button_starts_the_time_again() {
    let mut g = MenuGesture::new();
    assert!(gesture(&mut g, true, true, 0, MENU_HOLD_MS - 10).is_empty());
    assert!(gesture(&mut g, true, false, MENU_HOLD_MS, MENU_HOLD_MS + 100).is_empty());
    let start = MENU_HOLD_MS + 110;
    let fired = gesture(&mut g, true, true, start, start + 5_000);
    assert_eq!(fired, vec![start + MENU_HOLD_MS]);
}

#[test]
fn the_gesture_can_fire_again_after_both_buttons_are_let_go() {
    let mut g = MenuGesture::new();
    assert_eq!(gesture(&mut g, true, true, 0, 3_000).len(), 1);
    assert!(gesture(&mut g, false, false, 3_010, 3_100).is_empty());
    assert_eq!(gesture(&mut g, true, true, 3_110, 6_000).len(), 1);
}
