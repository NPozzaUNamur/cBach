//! # Time Source
//!
//! The engine's monotonic clock and one-shot scheduler, behind a single trait so
//! that time can be driven deterministically in tests.
//!
//! A [`TimeSource`] exposes two primitives — [`now`](TimeSource::now) and
//! [`arm`](TimeSource::arm) (run a task once at a deadline) — from which
//! [`sleep_until`](TimeSource::sleep_until) is derived. Deadlines are an
//! [`Instant`]: an opaque count of milliseconds on a monotonic timeline (no shared
//! zero, no wall-clock meaning), which is all the relative-duration model needs.
//!
//! - [`TokioTimeSource`] is the production implementation: `now` tracks real
//!   elapsed time and `arm` spawns a Tokio timer.
//! - [`ManualTimeSource`] is the test implementation: `now` is a virtual counter
//!   advanced explicitly with [`advance`](ManualTimeSource::advance), which fires
//!   every task whose deadline has passed — so a timed test never sleeps and never
//!   flakes.

use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

/// A point on the engine's monotonic timeline, in milliseconds.
///
/// Opaque on purpose: two instants may be compared and a duration added, but the
/// value has no wall-clock meaning and no shared zero across machines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instant {
    millis: u64,
}

impl Instant {
    /// The instant `millis` milliseconds from the timeline's origin.
    pub fn from_millis(millis: u64) -> Self {
        Self { millis }
    }

    /// This instant's offset from the origin, in milliseconds.
    pub fn as_millis(&self) -> u64 {
        self.millis
    }

    /// The instant `millis` milliseconds after this one (saturating).
    pub fn plus_millis(&self, millis: u64) -> Self {
        Self { millis: self.millis.saturating_add(millis) }
    }
}

/// A one-shot task run when its deadline passes.
pub type TimerTask = Box<dyn FnOnce() + Send + 'static>;

/// The engine's clock and scheduler.
///
/// Shared as `Arc<dyn TimeSource>` by the engine (deadline resolution, `wait`) and
/// the blackboards (expiry and timeout timers).
pub trait TimeSource: Send + Sync {
    /// The current instant on the monotonic timeline.
    fn now(&self) -> Instant;

    /// Run `task` once, at `deadline` (or as soon as possible after it).
    fn arm(&self, deadline: Instant, task: TimerTask);

    /// A future that completes at `deadline`. Derived from [`arm`](Self::arm): it
    /// arms a wake-up and awaits it, so it fires under the same mechanism (a real
    /// timer in production, an explicit `advance` in tests).
    fn sleep_until(&self, deadline: Instant) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.arm(deadline, Box::new(move || {
            let _ = tx.send(());
        }));
        Box::pin(async move {
            let _ = rx.await;
        })
    }
}

/// Production time source: real elapsed time and Tokio timers.
pub struct TokioTimeSource {
    base: std::time::Instant,
}

impl TokioTimeSource {
    /// Start a time source whose origin is now.
    pub fn new() -> Self {
        Self { base: std::time::Instant::now() }
    }
}

impl Default for TokioTimeSource {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeSource for TokioTimeSource {
    fn now(&self) -> Instant {
        Instant::from_millis(self.base.elapsed().as_millis() as u64)
    }

    fn arm(&self, deadline: Instant, task: TimerTask) {
        let delay = deadline.as_millis().saturating_sub(self.now().as_millis());
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
            task();
        });
    }
}

// The virtual clock's mutable state: the current instant and the pending tasks.
struct ManualState {
    now: u64,
    pending: Vec<(u64, TimerTask)>,
}

/// Test time source: a virtual clock advanced explicitly.
///
/// ## Example
///
/// ```rust
/// use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
/// use cbach_engine::time::{ManualTimeSource, TimeSource};
///
/// let source = ManualTimeSource::new();
/// let fired = Arc::new(AtomicBool::new(false));
/// let flag = Arc::clone(&fired);
/// source.arm(source.now().plus_millis(100), Box::new(move || flag.store(true, Ordering::SeqCst)));
///
/// source.advance(50);
/// assert!(!fired.load(Ordering::SeqCst)); // not due yet
/// source.advance(50);
/// assert!(fired.load(Ordering::SeqCst));  // deadline reached
/// ```
pub struct ManualTimeSource {
    state: Mutex<ManualState>,
}

impl ManualTimeSource {
    /// A virtual clock at instant zero.
    pub fn new() -> Self {
        Self { state: Mutex::new(ManualState { now: 0, pending: Vec::new() }) }
    }

    /// Advance the clock by `millis`, firing every task whose deadline has passed.
    ///
    /// Tasks fire in deadline order, outside the state lock, so a fired task may
    /// arm further tasks (which are picked up on the next drain).
    pub fn advance(&self, millis: u64) {
        {
            let mut state = self.state.lock().unwrap();
            state.now = state.now.saturating_add(millis);
        }
        loop {
            let mut due: Vec<(u64, TimerTask)> = {
                let mut state = self.state.lock().unwrap();
                let now = state.now;
                let mut due = Vec::new();
                let mut i = 0;
                while i < state.pending.len() {
                    if state.pending[i].0 <= now {
                        due.push(state.pending.remove(i));
                    } else {
                        i += 1;
                    }
                }
                due
            };
            if due.is_empty() {
                break;
            }
            due.sort_by_key(|(deadline, _)| *deadline);
            for (_, task) in due {
                task();
            }
        }
    }
}

impl Default for ManualTimeSource {
    fn default() -> Self {
        Self::new()
    }
}

impl TimeSource for ManualTimeSource {
    fn now(&self) -> Instant {
        Instant::from_millis(self.state.lock().unwrap().now)
    }

    fn arm(&self, deadline: Instant, task: TimerTask) {
        self.state.lock().unwrap().pending.push((deadline.as_millis(), task));
    }
}

/// ===============
/// |    TESTS    |
/// ===============

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn instant_should_add_a_duration() {
        let base = Instant::from_millis(100);
        assert_eq!(base.plus_millis(50).as_millis(), 150);
    }

    #[test]
    fn instant_should_order_by_time() {
        assert!(Instant::from_millis(100) < Instant::from_millis(200));
    }

    #[test]
    fn manual_clock_should_start_at_zero() {
        assert_eq!(ManualTimeSource::new().now().as_millis(), 0);
    }

    #[test]
    fn manual_clock_should_fire_a_task_when_its_deadline_passes() {
        let source = ManualTimeSource::new();
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        source.arm(Instant::from_millis(100), Box::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        }));

        source.advance(99);
        assert_eq!(count.load(Ordering::SeqCst), 0, "must not fire early");
        source.advance(1);
        assert_eq!(count.load(Ordering::SeqCst), 1, "must fire at its deadline");
    }

    #[test]
    fn manual_clock_should_fire_tasks_armed_by_a_fired_task() {
        // A task that arms another must see the second fire on a later advance.
        let source = Arc::new(ManualTimeSource::new());
        let count = Arc::new(AtomicUsize::new(0));

        let src = Arc::clone(&source);
        let c = Arc::clone(&count);
        source.arm(Instant::from_millis(10), Box::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
            let c2 = Arc::clone(&c);
            src.arm(Instant::from_millis(20), Box::new(move || {
                c2.fetch_add(1, Ordering::SeqCst);
            }));
        }));

        source.advance(10);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        source.advance(10);
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn sleep_until_should_complete_when_the_clock_reaches_the_deadline() {
        let source = Arc::new(ManualTimeSource::new());
        let sleeper = source.sleep_until(Instant::from_millis(100));

        let src = Arc::clone(&source);
        let waker = tokio::spawn(async move {
            // Give the sleeper a chance to register, then advance past the deadline.
            tokio::task::yield_now().await;
            src.advance(100);
        });

        sleeper.await;
        waker.await.unwrap();
    }

    #[test]
    fn default_sources_should_construct() {
        let _ = TokioTimeSource::default();
        let _ = ManualTimeSource::default();
    }

    // --- production (Tokio) time source, over real time with generous margins ---

    #[tokio::test]
    async fn tokio_clock_now_should_advance_over_real_time() {
        let source = TokioTimeSource::new();
        let start = source.now();
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(source.now().as_millis() >= start.as_millis(), "the clock moves forward");
    }

    #[tokio::test]
    async fn tokio_clock_arm_should_fire_its_task_after_the_delay() {
        let source = TokioTimeSource::new();
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        let deadline = source.now().plus_millis(20);
        source.arm(deadline, Box::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        }));
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn tokio_clock_sleep_until_should_complete() {
        let source = TokioTimeSource::new();
        source.sleep_until(source.now().plus_millis(20)).await;
    }
}
