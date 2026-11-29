//! Whether the firmware's tasks are still going round: the condition for feeding the watchdog.
//!
//! The power-management chip resets the whole device when it is not fed for a while (see
//! `docs/firmware/m5sticks3-hardware.md`). A feed from a timer of its own would go on while the
//! tasks that matter were stuck, and the reset would never come. So each task adds one to a counter
//! whenever it goes round its loop, and the task that does the feeding feeds only while the counters
//! of the tasks that have something to do keep moving.

/// How long a task's counter may stand still before the task counts as stuck. It is longer than the
/// longest an idle loop sleeps (the serial task's is one second).
pub const STALE_MS: u64 = 5_000;

#[derive(Clone, Copy)]
struct Watch {
    mark: u32,
    since: u64,
}

/// Watches the counters of `N` tasks.
pub struct Liveness<const N: usize> {
    watches: [Option<Watch>; N],
}

impl<const N: usize> Default for Liveness<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Liveness<N> {
    pub const fn new() -> Self {
        Self { watches: [None; N] }
    }

    /// `marks[i]` is task `i`'s counter, or `None` while that task has nothing to do (the serial
    /// task, with no host connected, waits for one for as long as it takes). True while every task
    /// that has something to do has moved its counter within [`STALE_MS`]. A task that was waiting
    /// and starts again gets the full time from then on.
    pub fn alive(&mut self, now_ms: u64, marks: [Option<u32>; N]) -> bool {
        let mut alive = true;
        for (watch, mark) in self.watches.iter_mut().zip(marks) {
            match (mark, *watch) {
                (None, _) => *watch = None,
                (Some(mark), Some(seen)) if seen.mark == mark => {
                    if now_ms.saturating_sub(seen.since) > STALE_MS {
                        alive = false;
                    }
                }
                (Some(mark), _) => {
                    *watch = Some(Watch {
                        mark,
                        since: now_ms,
                    })
                }
            }
        }
        alive
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_that_keep_moving_are_alive_for_ever() {
        let mut live = Liveness::<2>::new();
        for step in 0..100u32 {
            let now = step as u64 * 1_000;
            assert!(live.alive(now, [Some(step), Some(step * 3)]), "at {now}");
        }
    }

    #[test]
    fn a_counter_that_stands_still_is_stuck_after_the_limit_and_not_before() {
        let mut live = Liveness::<1>::new();
        assert!(live.alive(1_000, [Some(7)]));
        assert!(live.alive(1_000 + STALE_MS, [Some(7)]), "exactly the limit");
        assert!(
            !live.alive(1_001 + STALE_MS, [Some(7)]),
            "one millisecond over"
        );
    }

    #[test]
    fn moving_again_makes_it_alive_at_once() {
        let mut live = Liveness::<1>::new();
        assert!(live.alive(0, [Some(1)]));
        assert!(!live.alive(STALE_MS + 1, [Some(1)]));
        assert!(live.alive(STALE_MS + 2, [Some(2)]));
    }

    #[test]
    fn one_stuck_task_among_moving_ones_is_enough() {
        let mut live = Liveness::<2>::new();
        assert!(live.alive(0, [Some(0), Some(0)]));
        let mut now = 0;
        let mut alive = true;
        for step in 1..=8u32 {
            now += 1_000;
            alive = live.alive(now, [Some(step), Some(0)]);
        }
        assert!(!alive, "the second counter has not moved for {now} ms");
    }

    #[test]
    fn a_task_with_nothing_to_do_is_never_stuck_and_starts_fresh() {
        let mut live = Liveness::<2>::new();
        assert!(live.alive(0, [Some(0), None]));
        assert!(
            live.alive(1_000_000, [Some(1), None]),
            "waiting for ever is fine"
        );
        // It gets something to do after a long wait: the time is counted from now.
        assert!(live.alive(2_000_000, [Some(2), Some(40)]));
        assert!(live.alive(2_000_000 + STALE_MS, [Some(3), Some(40)]));
        assert!(!live.alive(2_000_001 + STALE_MS, [Some(4), Some(40)]));
        // And it goes back to waiting: nothing is held against it.
        assert!(live.alive(3_000_000, [Some(5), None]));
        assert!(
            live.alive(3_000_001 + STALE_MS, [Some(6), Some(40)]),
            "the same value, a new start"
        );
    }

    #[test]
    fn a_clock_that_goes_back_does_not_panic_or_mark_anything_stuck() {
        let mut live = Liveness::<1>::new();
        assert!(live.alive(10_000, [Some(1)]));
        assert!(live.alive(5_000, [Some(1)]));
    }
}
