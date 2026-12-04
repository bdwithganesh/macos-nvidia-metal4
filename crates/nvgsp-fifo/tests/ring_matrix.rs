//! Ring capacity edge matrix: PB offsets at every boundary, slot counts
//! 1..=8, the 384-entry outstanding gates, and wrap-safe sequence compares.
//!
//! Every expected value is derived from the documented rules, not from the
//! implementation: host bytes are `(count + 8) * 4`, every submission consumes
//! whole 256-byte slots, a host submission wraps when
//! `pb_off + bytes > pb_bytes`, a segment submission wraps when
//! `pb_off + 64 > pb_bytes`, and the outstanding gates are `> 384` (host,
//! shared GR only) and `outstanding + n > 384` (segments, both rings).

use nvgsp_fifo::ring::{SEGMENT_TAIL_RESERVE_BYTES, slot_align};
use nvgsp_fifo::{
    Engine, GpuStamp, MAX_OUTSTANDING, MockFenceRing, PB_SLOT_BYTES, Ring, RingError, RingRole,
    RingScheduler, Segment, VirtualClock, fence_reached,
};

const PB_VA: u64 = 0x1_0699_0000;
const SEM_VA: u64 = 0x1_069f_f000;
const STAMP_VA: u64 = 0x1_0400_0000 + 0x29F_0000;

fn ring(cap: u32) -> Ring {
    Ring::new(RingRole::SharedGr, cap, PB_VA, SEM_VA).unwrap()
}

fn assert_slot_state(ring: &Ring, cap: u32) {
    assert_eq!(
        ring.pb_off % PB_SLOT_BYTES,
        0,
        "pb_off {} is not 256-aligned",
        ring.pb_off
    );
    assert!(
        ring.pb_off <= cap,
        "pb_off {} left capacity {cap}",
        ring.pb_off
    );
}

fn segments(n: u32) -> Vec<Segment> {
    (0..n)
        .map(|i| Segment::new(0x1041_0000 + u64::from(i) * 0x1000, 4 + i, i % 2))
        .collect()
}

#[test]
fn host_plan_boundary_matrix() {
    for &cap in &[256u32, 512, 1024, 0x60000] {
        for &off in &[0, PB_SLOT_BYTES, cap - PB_SLOT_BYTES, cap] {
            for count in 1..=8u32 {
                let mut r = ring(cap);
                r.pb_off = off;
                let before = r.clone();

                let plan = r.plan_host_submit(count).unwrap();
                assert_eq!(r, before, "planning must not mutate the ring");

                let bytes = (count + 8) * 4;
                let wrap = off + bytes > cap;
                assert_eq!(plan.bytes, bytes, "cap {cap} off {off} count {count}");
                assert_eq!(plan.slot_bytes, PB_SLOT_BYTES);
                assert_eq!(plan.wrap, wrap, "cap {cap} off {off} count {count}");
                assert_eq!(plan.drain, wrap, "empty ring: only a wrap drains");
                assert!(bytes <= cap, "1..=8 dwords always fit in 256 bytes");

                r.finish_host_plan(&plan);
                let seq = r.begin_host_submit();
                assert_eq!(seq, 1);
                r.commit_host_submit(plan.bytes, false).unwrap();

                let expected = if wrap {
                    PB_SLOT_BYTES
                } else {
                    off + PB_SLOT_BYTES
                };
                assert_eq!(r.pb_off, expected, "cap {cap} off {off} count {count}");
                assert_eq!(r.outstanding, 0, "sync submits add no outstanding entry");
                assert_slot_state(&r, cap);
            }
        }
    }
}

#[test]
fn segment_plan_boundary_matrix() {
    for &cap in &[256u32, 512, 1024, 0x60000] {
        for coherent in [false, true] {
            for &off in &[0, PB_SLOT_BYTES, cap - PB_SLOT_BYTES, cap] {
                for n in 1..=8u32 {
                    let mut r = ring(cap);
                    r.pb_off = off;
                    let before = r.clone();

                    let plan = r.plan_segments(n).unwrap();
                    assert_eq!(r, before, "planning must not mutate the ring");

                    let wrap = off + SEGMENT_TAIL_RESERVE_BYTES > cap;
                    assert_eq!(plan.wrap, wrap, "cap {cap} off {off} n {n}");
                    assert_eq!(plan.drain, wrap, "empty ring: only a wrap drains");

                    r.finish_segment_plan(&plan);
                    let segs = segments(n);
                    let seq = r.begin_segment_submit();
                    let batch = r
                        .build_segment_batch(&segs, coherent, None, seq, false)
                        .unwrap();

                    let add = n + 1 + u32::from(coherent);
                    assert_eq!(batch.slot_bytes, PB_SLOT_BYTES);
                    assert_eq!(batch.outstanding_add, add);
                    assert_eq!(
                        batch.entries.len() as u32,
                        add,
                        "prologue + segments + tail entries"
                    );
                    assert_eq!(
                        batch.tail_va,
                        if wrap { PB_VA } else { PB_VA + u64::from(off) },
                        "the tail is built after the wrap reset"
                    );

                    r.commit_segments(n, coherent).unwrap();
                    let expected = if wrap {
                        PB_SLOT_BYTES
                    } else {
                        off + PB_SLOT_BYTES
                    };
                    assert_eq!(r.pb_off, expected, "cap {cap} off {off} n {n}");
                    assert_eq!(r.outstanding, add);
                    assert_slot_state(&r, cap);
                }
            }
        }
    }
}

#[test]
fn host_outstanding_gate_is_strict_and_shared_gr_only() {
    for (outstanding, drain) in [
        (0u32, false),
        (1, false),
        (MAX_OUTSTANDING - 1, false),
        (MAX_OUTSTANDING, false),
        (MAX_OUTSTANDING + 1, true),
        (u32::MAX, true),
    ] {
        let mut gr = ring(0x60000);
        gr.outstanding = outstanding;
        assert_eq!(
            gr.plan_host_submit(1).unwrap().drain,
            drain,
            "GR outstanding {outstanding}"
        );

        let mut ce = Ring::new(RingRole::SharedCe, 0x1E0000, 0, 0).unwrap();
        ce.outstanding = outstanding;
        assert!(
            !ce.plan_host_submit(1).unwrap().drain,
            "CE must ignore the GR outstanding gate (outstanding {outstanding})"
        );
    }

    // A wrap drain zeroes asyncOutstanding_ for GR only; CE keeps its count.
    let mut gr = ring(512);
    gr.pb_off = 512;
    gr.outstanding = 500;
    let plan = gr.plan_host_submit(1).unwrap();
    assert!(plan.drain && plan.wrap);
    gr.finish_host_plan(&plan);
    assert_eq!(gr.pb_off, 0);
    assert_eq!(gr.outstanding, 0);

    let mut ce = Ring::new(RingRole::SharedCe, 512, 0, 0).unwrap();
    ce.pb_off = 512;
    ce.outstanding = 500;
    let plan = ce.plan_host_submit(1).unwrap();
    assert!(plan.drain && plan.wrap);
    ce.finish_host_plan(&plan);
    assert_eq!(ce.pb_off, 0);
    assert_eq!(ce.outstanding, 500, "submitRing only clears the GR counter");
}

#[test]
fn segment_outstanding_gate_boundary_matrix() {
    for n in 1..=8u32 {
        for outstanding in [
            MAX_OUTSTANDING - n,
            MAX_OUTSTANDING - n + 1,
            MAX_OUTSTANDING,
            u32::MAX,
        ] {
            let expected = outstanding.saturating_add(n) > MAX_OUTSTANDING;
            let mut gr = ring(0x60000);
            gr.outstanding = outstanding;
            assert_eq!(
                gr.plan_segments(n).unwrap().drain,
                expected,
                "GR outstanding {outstanding} + n {n}"
            );

            let mut ce = Ring::new(RingRole::SharedCe, 0x1E0000, 0, 0).unwrap();
            ce.outstanding = outstanding;
            assert_eq!(
                ce.plan_segments(n).unwrap().drain,
                expected,
                "CE outstanding {outstanding} + n {n}"
            );
        }
    }

    // The exact 384 boundary does not drain; one more does.
    let mut r = ring(0x60000);
    r.outstanding = 383;
    assert!(!r.plan_segments(1).unwrap().drain);
    r.outstanding = 384;
    assert!(r.plan_segments(1).unwrap().drain);

    // A wrap drain zeroes outstanding on both rings (submitSegments path).
    let mut ce = Ring::new(RingRole::SharedCe, 512, 0, 0).unwrap();
    ce.pb_off = 512;
    ce.outstanding = 100;
    let plan = ce.plan_segments(1).unwrap();
    assert!(plan.drain && plan.wrap);
    ce.finish_segment_plan(&plan);
    assert_eq!(ce.pb_off, 0);
    assert_eq!(ce.outstanding, 0);
}

#[test]
fn host_submission_fills_exactly_one_ring_and_nothing_more() {
    for &cap in &[256u32, 1024, 0x60000] {
        let mut r = ring(cap);
        let count = cap / 4 - 8;
        let plan = r.plan_host_submit(count).unwrap();
        assert_eq!(plan.bytes, cap);
        assert!(!plan.wrap);
        assert!(!plan.drain);

        r.commit_host_submit(plan.bytes, false).unwrap();
        assert_eq!(r.pb_off, cap);
        assert_slot_state(&r, cap);

        let next = r.plan_host_submit(1).unwrap();
        assert!(next.wrap && next.drain, "cap {cap}: full ring must wrap");

        assert_eq!(r.plan_host_submit(count + 1), Err(RingError::NoSpace));
        assert_eq!(r.plan_host_submit(u32::MAX), Err(RingError::NoSpace));
    }
}

#[test]
fn slot_alignment_matrix() {
    for (bytes, slot) in [
        (0u32, 0),
        (1, 256),
        (255, 256),
        (256, 256),
        (257, 512),
        (511, 512),
        (512, 512),
        (0x60000, 0x60000),
        (u32::MAX, 0xFFFF_FF00),
    ] {
        assert_eq!(slot_align(bytes), slot, "slot_align({bytes})");
    }
}

#[test]
fn ring_capacity_acceptance_matrix() {
    for cap in 0..=1024u32 {
        let accepted = cap > 0 && cap % PB_SLOT_BYTES == 0;
        assert_eq!(
            Ring::new(RingRole::SharedGr, cap, 0, 0).is_ok(),
            accepted,
            "capacity {cap}"
        );
    }
    for cap in [0x60000u32, 0x1E0000, 0x1E0000 + 256] {
        assert!(Ring::new(RingRole::SharedGr, cap, 0, 0).is_ok());
    }
    for cap in [0x60000 + 1, 0x60000 + 128, 0x1E0001] {
        assert_eq!(
            Ring::new(RingRole::SharedGr, cap, 0, 0),
            Err(RingError::BadCapacity)
        );
    }
}

#[test]
fn sequence_wrap_from_u32_max_and_landing_on_zero() {
    let mut r = ring(1024);
    r.seq = u32::MAX;
    assert_eq!(r.begin_host_submit(), 0);
    assert_eq!(r.begin_segment_submit(), 1);

    let batch = r.build_host_batch(1, 0);
    assert_eq!(batch.tail[3], 0, "the tail releases the wrapped sequence");
    assert_eq!(batch.entry.va, PB_VA);

    assert!(fence_reached(0, u32::MAX));
    assert!(fence_reached(1, u32::MAX));
    assert!(!fence_reached(u32::MAX, 0));
    assert!(!fence_reached(u32::MAX, 1));

    // End to end: the ring wraps its next sequence to 0 and a semaphore that
    // also wrapped to 0 is a landed fence, not a future one.
    let mut ring = ring(1024);
    ring.seq = u32::MAX;
    let mut sched = RingScheduler::new(Some(ring), None);
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM_VA, 0);

    let out = sched
        .submit_host(Engine::Gr, 1, true, &mut clock, &mut probe)
        .unwrap();
    assert_eq!(out.seq, 0);
    assert!(out.pending);
    assert_eq!(out.batch.tail[3], 0);
    assert_eq!(sched.gr.as_ref().unwrap().gpfifo.put(), 1);

    let waited = sched
        .wait_fence(Engine::Gr, 0, 1_000, &mut probe, &mut clock)
        .unwrap();
    assert!(waited.reached);
    assert_eq!(waited.completed, 0);
    assert!(waited.outstanding_cleared);
    assert_eq!(sched.gr.as_ref().unwrap().outstanding, 0);
}

#[test]
fn signed_semaphore_compare_matrix_across_wrap() {
    let sequences = [
        0u32,
        1,
        0x7fff_fffe,
        0x7fff_ffff,
        0x8000_0000,
        0x8000_0001,
        u32::MAX - 1,
        u32::MAX,
    ];
    // Distances with a non-negative i32 difference: at or ahead of seq.
    let ahead = [0u32, 1, 2, 100, 0x7fff_ffff];
    // Distances with a negative i32 difference: behind seq.
    let behind = [0x8000_0000u32, 0x8000_0001, 0xffff_ffff];

    for &seq in &sequences {
        for &delta in &ahead {
            let value = seq.wrapping_add(delta);
            assert!(
                fence_reached(value, seq),
                "value {value:#x} should be at/past seq {seq:#x} (delta {delta:#x})"
            );
        }
        for &delta in &behind {
            let value = seq.wrapping_add(delta);
            assert!(
                !fence_reached(value, seq),
                "value {value:#x} should be behind seq {seq:#x} (delta {delta:#x})"
            );
        }
    }

    // The two half-range edges named in the source comments.
    assert!(fence_reached(0x7fff_ffff, 0));
    assert!(!fence_reached(0x8000_0000, 0));
}

#[test]
fn last_slot_fits_the_maximum_segment_tail_plus_prologue() {
    for &cap in &[512u32, 1024, 0x60000] {
        let mut r = ring(cap);
        r.pb_off = cap - PB_SLOT_BYTES;

        let plan = r.plan_segments(1).unwrap();
        assert!(!plan.wrap, "the last 256-byte slot is still usable");

        let segs = segments(1);
        let batch = r
            .build_segment_batch(
                &segs,
                true,
                Some(GpuStamp::new(STAMP_VA + 0x40, 1)),
                1,
                false,
            )
            .unwrap();
        let written = batch.tail_words.len() as u32 * 4 + 3 * 4;
        assert_eq!(written, 72, "15-word tail plus the 3-word prologue");
        assert!(
            r.pb_off + written <= cap,
            "cap {cap}: 72 bytes at offset {} cross the PB end",
            r.pb_off
        );
        assert_eq!(batch.tail_va, PB_VA + u64::from(r.pb_off));
    }
}
