//! Time abstraction used by every wait in the scheduling core.
//!
//! The kernel uses `clock_get_uptime`, `IODelay` and
//! `sleepLk(..., deadline, THREAD_UNINT)`. Those are behind [`TimeSource`] so
//! the policy can run against a virtual clock in tests.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};

/// Monotonic microsecond clock plus the two delay primitives.
///
/// `delay_us` is the `IODelay`/busy spin, `sleep_us` is the interruptible
/// sleep slice (`sleepLk` with a deadline). Both advance the clock. The
/// kernel measures stalls in nanoseconds; this crate uses microseconds, which
/// is the granularity of every configured timeout (20 000 us, 2 000 000 us,
/// 5 s = 5 000 000 us).
pub trait TimeSource {
    /// Current monotonic time in microseconds. Never goes backwards.
    fn now_us(&self) -> u64;

    /// Busy-wait for `us` microseconds.
    fn delay_us(&mut self, us: u32);

    /// Sleep for `us` microseconds, interruptible by an engine wake.
    fn sleep_us(&mut self, us: u32);
}

/// Deterministic clock for tests.
///
/// The current time is shared through an [`Arc<AtomicU64>`] so a mock register
/// file can make a fence land "at" a virtual time while the policy is running.
#[derive(Clone, Debug, Default)]
pub struct VirtualClock {
    now: Arc<AtomicU64>,
    delays: Arc<AtomicU64>,
    delay_us: Arc<AtomicU64>,
    sleeps: Arc<AtomicU64>,
    sleep_us: Arc<AtomicU64>,
}

impl VirtualClock {
    /// Clock starting at `start_us`.
    #[must_use]
    pub fn new(start_us: u64) -> Self {
        Self {
            now: Arc::new(AtomicU64::new(start_us)),
            ..Self::default()
        }
    }

    /// Handle for mocks that need to observe (or seed) virtual time.
    #[must_use]
    pub fn handle(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.now)
    }

    /// Advance time without counting it as a delay.
    pub fn advance(&self, us: u64) {
        self.now.fetch_add(us, Ordering::SeqCst);
    }

    /// Number of [`TimeSource::delay_us`] calls.
    #[must_use]
    pub fn delay_calls(&self) -> u64 {
        self.delays.load(Ordering::SeqCst)
    }

    /// Total microseconds spent in [`TimeSource::delay_us`].
    #[must_use]
    pub fn delayed_us(&self) -> u64 {
        self.delay_us.load(Ordering::SeqCst)
    }

    /// Number of [`TimeSource::sleep_us`] calls.
    #[must_use]
    pub fn sleep_calls(&self) -> u64 {
        self.sleeps.load(Ordering::SeqCst)
    }

    /// Total microseconds spent in [`TimeSource::sleep_us`].
    #[must_use]
    pub fn slept_us(&self) -> u64 {
        self.sleep_us.load(Ordering::SeqCst)
    }
}

impl TimeSource for VirtualClock {
    fn now_us(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }

    fn delay_us(&mut self, us: u32) {
        self.delays.fetch_add(1, Ordering::SeqCst);
        self.delay_us.fetch_add(u64::from(us), Ordering::SeqCst);
        self.now.fetch_add(u64::from(us), Ordering::SeqCst);
    }

    fn sleep_us(&mut self, us: u32) {
        self.sleeps.fetch_add(1, Ordering::SeqCst);
        self.sleep_us.fetch_add(u64::from(us), Ordering::SeqCst);
        self.now.fetch_add(u64::from(us), Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_clock_advances_and_counts() {
        let mut clock = VirtualClock::new(100);
        assert_eq!(clock.now_us(), 100);
        clock.delay_us(5);
        clock.sleep_us(200);
        assert_eq!(clock.now_us(), 305);
        assert_eq!(clock.delay_calls(), 1);
        assert_eq!(clock.delayed_us(), 5);
        assert_eq!(clock.sleep_calls(), 1);
        assert_eq!(clock.slept_us(), 200);
    }

    #[test]
    fn handle_observes_advance() {
        let clock = VirtualClock::new(0);
        let handle = clock.handle();
        clock.advance(42);
        assert_eq!(handle.load(Ordering::SeqCst), 42);
        assert_eq!(clock.now_us(), 42);
    }
}
