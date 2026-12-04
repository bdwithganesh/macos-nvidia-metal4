//! Regression tests for the GPU-stack arithmetic-overflow panics found by the fuzz
//! lane on 2026-11-28. All are now fixed in the owning crates; this file
//! pins the exact inputs so they cannot come back.
//!
//! The workspace release profile sets `overflow-checks = true`, so before the
//! fix these inputs aborted the process. Each assertion below checks both "no
//! panic" and the intended bounded result.

use nvgsp_display::ramht::ctxdma_words;
use nvgsp_fifo::ring::{Ring, RingRole};

#[test]
fn arithmetic_overflow_regressions_are_fixed() {
    // 1. display ctxdma: `start + end_bias` (was an add overflow).
    let d = ctxdma_words(u64::MAX, 1);
    assert_eq!(d[1], (u64::MAX >> 8) as u32);
    assert_eq!(
        d[3],
        (u64::MAX >> 8) as u32,
        "saturates at the top of the VA space"
    );

    // 2. fifo build_host_batch: `pb_va + pb_off` (was an add overflow).
    {
        let mut ring = Ring::new(RingRole::SharedGr, 4096, u64::MAX, 0).expect("ring");
        ring.commit_host_submit(256, false).expect("commit");
        let batch = ring.build_host_batch(0, 0);
        assert_eq!(batch.tail_va, u64::MAX, "saturating VA");
    }

    // 3. fifo commit_segments: `n + 1 + coherent` (was an add overflow).
    {
        let mut ring = Ring::new(RingRole::SharedGr, 256, 0x1_0400_0000, 0).expect("ring");
        ring.commit_segments(u32::MAX, true).expect("slot fits");
        assert_eq!(ring.outstanding, u32::MAX, "outstanding saturates");
    }
}
