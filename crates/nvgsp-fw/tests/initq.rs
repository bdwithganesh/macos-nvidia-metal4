//! Queue-reset grace window (`NVGspInitQueueReset.hpp`).

use nvgsp_fw::initq::{InitQueueResetState, init_queue_reset_state};

#[test]
fn window_requires_pending_successful_handoff() {
    // No deadline: never armed.
    assert_eq!(
        init_queue_reset_state(0, 100, 1, 0),
        InitQueueResetState::Parse
    );
    // read != 1: host has not consumed slot 0.
    assert_eq!(
        init_queue_reset_state(1000, 500, 0, 0),
        InitQueueResetState::Parse
    );
    assert_eq!(
        init_queue_reset_state(1000, 500, 2, 0),
        InitQueueResetState::Parse
    );
    // write != 0: producer already published.
    assert_eq!(
        init_queue_reset_state(1000, 500, 1, 1),
        InitQueueResetState::Parse
    );
}

#[test]
fn armed_window_waits_then_times_out() {
    assert_eq!(
        init_queue_reset_state(1000, 999, 1, 0),
        InitQueueResetState::AwaitProducer
    );
    // `now < deadline` is strict: equality is already expired.
    assert_eq!(
        init_queue_reset_state(1000, 1000, 1, 0),
        InitQueueResetState::TimedOut
    );
    assert_eq!(
        init_queue_reset_state(1000, 1001, 1, 0),
        InitQueueResetState::TimedOut
    );
    assert_eq!(
        init_queue_reset_state(u64::MAX, u64::MAX - 1, 1, 0),
        InitQueueResetState::AwaitProducer
    );
}
