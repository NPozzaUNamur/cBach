//! # Backoff
//!
//! The delay a forwarder waits before retrying a step that failed on the link.
//!
//! The schedule is exponential with **equal jitter**: the ceiling doubles per
//! consecutive failure up to a maximum, and the actual delay is half that ceiling
//! plus a random share of the other half. The fixed half guarantees the retry loop
//! cannot spin; the random half is what stops a floor's worth of gateways from
//! reconnecting to a recovered parent in lockstep.
//!
//! ## Example
//!
//! ```rust
//! use std::time::Duration;
//! use cbach_client_kit::backoff::Backoff;
//!
//! let mut backoff = Backoff::new(Duration::from_millis(100), Duration::from_secs(30));
//! let first = backoff.next_delay();
//! assert!(first >= Duration::from_millis(50) && first <= Duration::from_millis(100));
//!
//! // A success resets the schedule.
//! backoff.reset();
//! ```

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Default first-retry ceiling.
pub const DEFAULT_BASE: Duration = Duration::from_millis(250);
/// Default ceiling the schedule saturates at.
pub const DEFAULT_MAX: Duration = Duration::from_secs(30);

/// An exponential, jittered retry schedule.
///
/// ## Example
///
/// ```rust
/// use cbach_client_kit::backoff::Backoff;
///
/// // The default schedule: 250 ms doubling up to 30 s.
/// let mut backoff = Backoff::default();
/// assert!(backoff.next_delay() <= cbach_client_kit::backoff::DEFAULT_BASE);
/// ```
#[derive(Debug, Clone)]
pub struct Backoff {
    base: Duration,
    max: Duration,
    failures: u32,
}

impl Backoff {
    /// A schedule starting at `base` and saturating at `max`.
    pub fn new(base: Duration, max: Duration) -> Self {
        Self { base, max, failures: 0 }
    }

    /// Forget the accumulated failures, so the next delay starts from `base`.
    ///
    /// Called after a step succeeds: a link that works must not stay penalised
    /// for having failed an hour ago.
    pub fn reset(&mut self) {
        self.failures = 0;
    }

    /// The delay to wait before the next attempt, advancing the schedule.
    ///
    /// # Returns
    ///
    /// A duration in `[ceiling/2, ceiling]`, where `ceiling` is
    /// `min(base · 2^failures, max)`.
    pub fn next_delay(&mut self) -> Duration {
        let ceiling = self.ceiling();
        self.failures = self.failures.saturating_add(1);

        let ceiling_ms = ceiling.as_millis() as u64;
        let fixed = ceiling_ms / 2;
        let spread = ceiling_ms - fixed;
        Duration::from_millis(fixed + jitter(spread))
    }

    // The un-jittered ceiling for the current failure count, saturating at `max`.
    fn ceiling(&self) -> Duration {
        self.base
            .checked_mul(1u32.checked_shl(self.failures).unwrap_or(u32::MAX))
            .unwrap_or(self.max)
            .min(self.max)
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new(DEFAULT_BASE, DEFAULT_MAX)
    }
}

// A value in `[0, spread]`, drawn from the clock's sub-millisecond noise.
//
// This needs to decorrelate peers, not to be cryptographic, so the nanosecond
// field of the wall clock is enough and saves a dependency.
fn jitter(spread: u64) -> u64 {
    if spread == 0 {
        return 0;
    }
    let noise = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| u64::from(since.subsec_nanos()))
        .unwrap_or(0);
    noise % (spread + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_delay_should_stay_within_the_first_ceiling() {
        let mut backoff = Backoff::new(Duration::from_millis(100), Duration::from_secs(10));
        let delay = backoff.next_delay();

        assert!(delay >= Duration::from_millis(50), "at least half the ceiling: {delay:?}");
        assert!(delay <= Duration::from_millis(100), "at most the ceiling: {delay:?}");
    }

    #[test]
    fn next_delay_should_double_the_ceiling_on_each_failure() {
        let mut backoff = Backoff::new(Duration::from_millis(100), Duration::from_secs(10));

        // Ceilings are 100, 200, 400 — so each delay's lower bound doubles too.
        backoff.next_delay();
        assert!(backoff.next_delay() >= Duration::from_millis(100));
        assert!(backoff.next_delay() >= Duration::from_millis(200));
    }

    #[test]
    fn next_delay_should_saturate_at_the_maximum() {
        let mut backoff = Backoff::new(Duration::from_millis(100), Duration::from_millis(400));

        for _ in 0..40 {
            assert!(backoff.next_delay() <= Duration::from_millis(400));
        }
    }

    #[test]
    fn next_delay_should_not_overflow_after_many_failures() {
        let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(30));

        // Shifting by ≥32 would overflow a naive `1 << failures`.
        for _ in 0..100 {
            let delay = backoff.next_delay();
            assert!(delay <= Duration::from_secs(30));
        }
    }

    #[test]
    fn reset_should_return_the_schedule_to_the_base() {
        let mut backoff = Backoff::new(Duration::from_millis(100), Duration::from_secs(10));
        for _ in 0..5 {
            backoff.next_delay();
        }

        backoff.reset();

        assert!(backoff.next_delay() <= Duration::from_millis(100));
    }

    #[test]
    fn next_delay_should_be_zero_for_a_zero_schedule() {
        // The configuration unit tests use, so retries cost no wall-clock time.
        let mut backoff = Backoff::new(Duration::ZERO, Duration::ZERO);
        assert_eq!(backoff.next_delay(), Duration::ZERO);
    }

    #[test]
    fn default_should_use_the_documented_schedule() {
        let mut backoff = Backoff::default();
        assert!(backoff.next_delay() <= DEFAULT_BASE);
    }

    #[test]
    fn jitter_should_stay_within_the_spread() {
        assert_eq!(jitter(0), 0);
        for _ in 0..100 {
            assert!(jitter(10) <= 10);
        }
    }
}
