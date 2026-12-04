//! Queue-reset grace window state machine.
//!
//! Source: `NVGspCore/NVGspInitQueueReset.hpp` (whole file, 14 lines).
//!
//! "The first signed HS request resets the GSP processor's MMIO head to 0
//! temporarily after host consumed slot0. Only a pending, successful initial
//! HS handoff enables this finite grace window. Never move either cursor or
//! accept an empty packet as a firmware response."

/// `enum class InitQueueResetState` (`NVGspInitQueueReset.hpp:4`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitQueueResetState {
    /// Not in the reset window: keep parsing normally.
    Parse,
    /// Window is armed and the deadline has not passed: wait for the producer.
    AwaitProducer,
    /// Window was armed but expired.
    TimedOut,
}

/// `initQueueResetState` (`NVGspInitQueueReset.hpp:9-13`).
///
/// The window is only armed for a pending, successful initial handoff:
/// `read == 1` (host consumed slot 0) and `write == 0` (producer has not
/// published) with a non-zero deadline.
#[inline]
pub fn init_queue_reset_state(
    deadline: u64,
    now: u64,
    read: u32,
    write: u32,
) -> InitQueueResetState {
    if deadline == 0 || read != 1 || write != 0 {
        return InitQueueResetState::Parse;
    }
    if now < deadline {
        InitQueueResetState::AwaitProducer
    } else {
        InitQueueResetState::TimedOut
    }
}
