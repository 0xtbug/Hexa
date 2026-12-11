//! A plugin's timers, kept without a clock of their own so the worker can
//! drive them with real time and the test harness with fake time.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The shortest interval a plugin may ask for.
pub const MIN_INTERVAL: Duration = Duration::from_millis(250);

struct Timer {
    due: Instant,
    /// `Some` for an interval, re-armed after each firing.
    every: Option<Duration>,
}

#[derive(Default)]
pub struct Timers {
    timers: BTreeMap<u32, Timer>,
    next_id: u32,
}

impl Timers {
    /// Arms a timer `ms` after `now` and returns its id. Intervals are
    /// raised to [`MIN_INTERVAL`].
    pub fn set(&mut self, now: Instant, ms: u32, repeat: bool) -> u32 {
        let mut wait = Duration::from_millis(u64::from(ms));
        if repeat {
            wait = wait.max(MIN_INTERVAL);
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let id = self.next_id;
        self.timers.insert(
            id,
            Timer {
                due: now + wait,
                every: repeat.then_some(wait),
            },
        );
        id
    }

    pub fn clear(&mut self, id: u32) {
        self.timers.remove(&id);
    }

    /// When the earliest timer is due.
    pub fn next_due(&self) -> Option<Instant> {
        self.timers.values().map(|t| t.due).min()
    }

    /// The ids due at `now`, earliest first. Each fires at most once per
    /// call; an interval is re-armed from when it was due, so it keeps its
    /// rhythm, and a timeout is removed.
    pub fn take_due(&mut self, now: Instant) -> Vec<u32> {
        let mut due: Vec<(Instant, u32)> = self
            .timers
            .iter()
            .filter(|(_, t)| t.due <= now)
            .map(|(id, t)| (t.due, *id))
            .collect();
        due.sort();
        for (_, id) in &due {
            let Some(timer) = self.timers.get_mut(id) else {
                continue;
            };
            match timer.every {
                Some(every) => timer.due += every,
                None => {
                    self.timers.remove(id);
                }
            }
        }
        due.into_iter().map(|(_, id)| id).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn interval_floor_is_250ms() {
        let t0 = Instant::now();
        let mut timers = Timers::default();
        let id = timers.set(t0, 10, true);
        assert_eq!(timers.next_due(), Some(t0 + ms(250)));
        assert!(timers.take_due(t0 + ms(249)).is_empty());
        assert_eq!(timers.take_due(t0 + ms(250)), vec![id]);
    }

    #[test]
    fn timeout_fires_once() {
        let t0 = Instant::now();
        let mut timers = Timers::default();
        let id = timers.set(t0, 100, false);
        assert_eq!(timers.take_due(t0 + ms(100)), vec![id]);
        assert!(timers.take_due(t0 + ms(1000)).is_empty());
        assert_eq!(timers.next_due(), None);
    }

    #[test]
    fn cleared_timer_never_fires() {
        let t0 = Instant::now();
        let mut timers = Timers::default();
        let id = timers.set(t0, 300, true);
        timers.clear(id);
        assert!(timers.take_due(t0 + ms(5000)).is_empty());
        assert_eq!(timers.next_due(), None);
    }

    #[test]
    fn interval_rearms_from_due_time() {
        let t0 = Instant::now();
        let mut timers = Timers::default();
        let id = timers.set(t0, 250, true);
        assert_eq!(timers.take_due(t0 + ms(300)), vec![id]);
        assert_eq!(timers.next_due(), Some(t0 + ms(500)));
    }

    #[test]
    fn due_ids_come_in_due_order_once_each() {
        let t0 = Instant::now();
        let mut timers = Timers::default();
        let slow = timers.set(t0, 400, false);
        let fast = timers.set(t0, 250, true);
        // Late by a lot: the interval still fires once per call.
        assert_eq!(timers.take_due(t0 + ms(1000)), vec![fast, slow]);
    }
}
