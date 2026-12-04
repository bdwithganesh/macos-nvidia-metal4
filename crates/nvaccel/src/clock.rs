//! Nanosecond monotonic clock.
//!
//! The accelerator measures everything in nanoseconds: `absolutetime_to_nanoseconds`
//! for the pacing rings, `clock_interval_to_deadline(..., kSecondScale)` for the
//! gate, `100000000ULL` for the pending-transaction backstop. Deadlines are
//! therefore handled as absolute nanosecond values, exactly like
//! `mach_absolute_time()` plus `absolutetime_to_nanoseconds`.

use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic time source in nanoseconds.
///
/// The kernel reads `mach_absolute_time()`; tests use [`VirtualClock`]. No
/// implementation is allowed to go backwards: both the pacing statistics and the
/// signed sequence comparisons in [`crate::flip`] assume it.
pub trait Clock {
    /// Current monotonic time in nanoseconds.
    fn now_ns(&self) -> u64;
}

/// Deterministic clock for tests.
///
/// Time only moves when the test moves it, so a gate deadline is exercised
/// without sleeping.
#[derive(Debug, Default)]
pub struct VirtualClock {
    now: AtomicU64,
}

impl VirtualClock {
    /// Clock starting at `start_ns`.
    #[must_use]
    pub fn new(start_ns: u64) -> Self {
        Self {
            now: AtomicU64::new(start_ns),
        }
    }

    /// Advance time by `ns`.
    pub fn advance(&self, ns: u64) {
        self.now.fetch_add(ns, Ordering::SeqCst);
    }

    /// Move to an absolute time; ignores values in the past.
    pub fn advance_to(&self, ns: u64) {
        let now = self.now.load(Ordering::SeqCst);
        if ns > now {
            self.now.store(ns, Ordering::SeqCst);
        }
    }
}

impl Clock for VirtualClock {
    fn now_ns(&self) -> u64 {
        self.now.load(Ordering::SeqCst)
    }
}

/// Milliseconds to nanoseconds.
#[must_use]
pub const fn ms_to_ns(ms: u64) -> u64 {
    ms * 1_000_000
}

/// Microseconds to nanoseconds.
#[must_use]
pub const fn us_to_ns(us: u64) -> u64 {
    us * 1_000
}

/// Nanoseconds to whole microseconds (truncating, as the source's log lines do).
#[must_use]
pub const fn ns_to_us(ns: u64) -> u64 {
    ns / 1_000
}

/// Deadline `after_ns` from `now_ns`, saturating instead of wrapping.
#[must_use]
pub const fn deadline(now_ns: u64, after_ns: u64) -> u64 {
    now_ns.saturating_add(after_ns)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_are_exact() {
        assert_eq!(ms_to_ns(1), 1_000_000);
        assert_eq!(us_to_ns(20), 20_000);
        assert_eq!(ns_to_us(20_000), 20);
        assert_eq!(ns_to_us(19_999), 19);
        assert_eq!(deadline(u64::MAX - 1, 10), u64::MAX);
    }

    #[test]
    fn virtual_clock_moves_only_when_asked() {
        let clock = VirtualClock::new(1_000);
        assert_eq!(clock.now_ns(), 1_000);
        clock.advance(2_000);
        assert_eq!(clock.now_ns(), 3_000);
        clock.advance_to(10);
        assert_eq!(clock.now_ns(), 3_000);
        clock.advance_to(5_000);
        assert_eq!(clock.now_ns(), 5_000);
    }
}
