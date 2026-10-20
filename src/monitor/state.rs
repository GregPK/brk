//! Activity-counter state machine for the monitor loop.
//!
//! Lifted out of `monitor::run` so it's testable without an X server:
//! tick it with raw `idle_ms` values and assert on the returned events
//! and on `should_break`.

/// One tick worth of state transitions.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tick {
    /// True iff this tick caused the activity counter to reset to 0 after
    /// having been non-zero (first such tick only — repeated idle ticks
    /// don't re-log).
    pub log_idle_reset: bool,
}

#[derive(Debug, Default)]
pub struct ActivityCounter {
    active_secs: u32,
    announced_idle: bool,
}

impl ActivityCounter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Advance one tick. `idle_ms` is the idle reading right now (e.g. from
    /// XScreenSaver); `idle_threshold_secs` is the user's `--idle-reset-secs`.
    pub fn tick(&mut self, idle_ms: u32, idle_threshold_secs: u32) -> Tick {
        let mut tick = Tick::default();
        let threshold_ms = idle_threshold_secs.saturating_mul(1000);

        if idle_ms >= threshold_ms {
            if self.active_secs != 0 && !self.announced_idle {
                tick.log_idle_reset = true;
                self.announced_idle = true;
            }
            self.active_secs = 0;
        } else {
            self.active_secs += 1;
            self.announced_idle = false;
        }
        tick
    }

    /// True iff the activity counter has reached the activity threshold.
    pub fn should_break(&self, activity_threshold_secs: u32) -> bool {
        self.active_secs >= activity_threshold_secs
    }

    /// Zero the counter (post-break or post-suppression).
    pub fn reset(&mut self) {
        self.active_secs = 0;
        self.announced_idle = false;
    }

    pub fn active_secs(&self) -> u32 {
        self.active_secs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_counter_does_not_break() {
        let c = ActivityCounter::new();
        assert_eq!(c.active_secs(), 0);
        assert!(!c.should_break(1));
    }

    #[test]
    fn ticks_below_threshold_accumulate() {
        let mut c = ActivityCounter::new();
        for _ in 0..5 {
            assert!(!c.tick(100, 60).log_idle_reset);
        }
        assert_eq!(c.active_secs(), 5);
    }

    #[test]
    fn idle_above_threshold_resets() {
        let mut c = ActivityCounter::new();
        c.tick(100, 60);
        c.tick(100, 60);
        c.tick(100, 60);
        assert_eq!(c.active_secs(), 3);
        // 70_000 ms idle exceeds the 60-second threshold (=60_000 ms).
        let t = c.tick(70_000, 60);
        assert!(t.log_idle_reset);
        assert_eq!(c.active_secs(), 0);
    }

    #[test]
    fn repeated_idle_does_not_re_log_reset() {
        let mut c = ActivityCounter::new();
        c.tick(100, 60); // active
        let t = c.tick(70_000, 60);
        assert!(t.log_idle_reset, "first idle tick should log");
        let t = c.tick(70_000, 60);
        assert!(!t.log_idle_reset, "subsequent idle ticks must not re-log");
    }

    #[test]
    fn activity_after_idle_resumes_then_logs_again() {
        let mut c = ActivityCounter::new();
        c.tick(100, 60); // active
        c.tick(70_000, 60); // first idle (logs)
        c.tick(70_000, 60); // continued idle (no log)
        c.tick(100, 60); // resume activity → announced_idle cleared
        let t = c.tick(70_000, 60);
        assert!(
            t.log_idle_reset,
            "after fresh activity, idle should log again"
        );
    }

    #[test]
    fn should_break_once_threshold_hit() {
        let mut c = ActivityCounter::new();
        for _ in 0..2 {
            c.tick(100, 60);
        }
        assert!(!c.should_break(3));
        c.tick(100, 60); // active_secs = 3
        assert!(c.should_break(3));
    }

    #[test]
    fn reset_returns_to_initial_state() {
        let mut c = ActivityCounter::new();
        for _ in 0..5 {
            c.tick(100, 60);
        }
        c.reset();
        assert_eq!(c.active_secs(), 0);
        assert!(!c.should_break(1));
    }
}
