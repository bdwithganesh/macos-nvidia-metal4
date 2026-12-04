//! Host tests for `nv_gsp_fifo.h`.
//!
//! The ring and stamp-queue handles are statics, so every test takes the module
//! lock. Each scenario is replayed on the `nvgsp-fifo` types and the two
//! results are compared step by step.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use nvgsp_fifo::stamp::{PendingStamp, StampFence, StampFenceState, StampSink};
use nvgsp_fifo::{Ring, RingRole, Segment, StampQueue};

use super::*;

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

fn hdr(size: u32) -> NvAbi {
    NvAbi {
        size,
        ..NvAbi::default()
    }
}

// ---------------------------------------------------------------------------
// ABI and codec
// ---------------------------------------------------------------------------

#[test]
fn abi_info_and_function_count() {
    let _guard = lock();
    let mut abi = hdr(16);
    assert_eq!(nv_gsp_fifo_abi_info(&mut abi), NV_OK);
    assert_eq!(abi.crate_id, NV_CRATE_GSP_FIFO);
    assert_eq!(nv_gsp_fifo_function_count(), 25);
    assert_eq!(
        nv_gsp_fifo_abi_info(core::ptr::null_mut()),
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn entry_codec_matches_the_crate() {
    let _guard = lock();
    for va in [0u64, 0x1069_ff00, 0xffff_fffcu64, (1 << 40) - 4] {
        for dwords in [1u32, 2, 0x1f, 0x100, (1 << 21) - 1] {
            for flags in [0u32, 1] {
                let mut words = [0u32; 2];
                assert_eq!(
                    nv_gsp_fifo_entry_encode(va, dwords, flags, words.as_mut_ptr()),
                    NV_OK
                );
                assert_eq!(words, nvgsp_fifo::GpEntry::new(va, dwords, flags).encode());

                let mut entry = NvGspFifoGpEntry {
                    hdr: hdr(48),
                    words: [0; 2],
                    va: 0,
                    dwords: 0,
                    flags: 99,
                    sync_wait: 99,
                    reserved: 99,
                };
                assert_eq!(nv_gsp_fifo_entry_decode(words.as_ptr(), &mut entry), NV_OK);
                let expected = nvgsp_fifo::GpEntry::decode(words);
                assert_eq!(entry.words, words);
                assert_eq!(entry.va, expected.va);
                assert_eq!(entry.dwords, expected.dwords);
                assert_eq!(entry.flags, expected.flags);
                assert_eq!(entry.sync_wait, expected.sync_wait() as u32);
                assert_eq!(entry.hdr.size, 48);
            }
        }
    }
    let words = [0u32; 2];
    assert_eq!(
        nv_gsp_fifo_entry_encode(0, 1, 0, core::ptr::null_mut()),
        NV_ERR_BAD_ARGUMENT
    );
    let mut entry = NvGspFifoGpEntry {
        hdr: hdr(16),
        words: [0; 2],
        va: 0,
        dwords: 0,
        flags: 0,
        sync_wait: 0,
        reserved: 0,
    };
    assert_eq!(
        nv_gsp_fifo_entry_decode(words.as_ptr(), &mut entry),
        NV_ERR_ABI
    );
}

#[test]
fn segment_valid_matches_the_crate() {
    let _guard = lock();
    for va in [0u64, 1, 2, (1 << 40) - 4, 1 << 40] {
        for dwords in [0u32, 1, 16, 1 << 21] {
            for flags in [0u32, 1, 2] {
                let expected = nvgsp_fifo::exec_segment_valid(va, dwords, flags);
                let status = nv_gsp_fifo_segment_valid(va, dwords, flags);
                assert_eq!(status == NV_OK, expected, "{va:#x} {dwords} {flags}");
            }
        }
    }
}

#[test]
fn tail_words_match_the_crate() {
    let _guard = lock();
    let sem_va = 0x1069_f000u64 | 3;
    for wfi in [0i32, 1] {
        let mut words = [0u32; 8];
        assert_eq!(
            nv_gsp_fifo_tail_sem(sem_va, 7, wfi, words.as_mut_ptr()),
            NV_OK
        );
        let expected = if wfi != 0 {
            nvgsp_fifo::SemRelease::wfi(sem_va, 7).words()
        } else {
            nvgsp_fifo::SemRelease::no_wfi(sem_va, 7).words()
        };
        assert_eq!(words, expected);
    }
    let mut stamp_words = [0u32; 6];
    assert_eq!(
        nv_gsp_fifo_tail_stamp(0x1069_f043, 9, stamp_words.as_mut_ptr()),
        NV_OK
    );
    assert_eq!(
        stamp_words,
        nvgsp_fifo::GpuStamp::new(0x1069_f043, 9).words()
    );
}

#[test]
fn tail_segment_matches_the_crate() {
    let _guard = lock();
    let sem_va = 0x1069_f000;
    for coherent in [false, true] {
        for wfi in [false, true] {
            for has_stamp in [false, true] {
                let mut words = [0u32; MAX_SEGMENT_TAIL_WORDS];
                let mut count = 99u32;
                assert_eq!(
                    nv_gsp_fifo_tail_segment(
                        coherent as i32,
                        wfi as i32,
                        has_stamp as i32,
                        0x1069_f040,
                        7,
                        sem_va,
                        2,
                        words.as_mut_ptr(),
                        MAX_SEGMENT_TAIL_WORDS as u32,
                        &mut count,
                    ),
                    NV_OK
                );
                let fence = if wfi {
                    nvgsp_fifo::SemRelease::wfi(sem_va, 2)
                } else {
                    nvgsp_fifo::SemRelease::no_wfi(sem_va, 2)
                };
                let stamp = has_stamp.then(|| nvgsp_fifo::GpuStamp::new(0x1069_f040, 7));
                let expected = nvgsp_fifo::tail::segment_tail(coherent, stamp, fence);
                assert_eq!(count as usize, expected.len());
                assert_eq!(&words[..count as usize], expected.as_slice());
            }
        }
    }

    let mut words = [0u32; MAX_SEGMENT_TAIL_WORDS];
    let mut count = 0u32;
    assert_eq!(
        nv_gsp_fifo_tail_segment(1, 1, 1, 0, 0, 0, 0, words.as_mut_ptr(), 4, &mut count),
        NV_ERR_NO_SPACE
    );
    assert_eq!(count, 15);
}

#[test]
fn fence_reached_matches_the_crate() {
    let _guard = lock();
    for value in [0u32, 1, 0x7fff_ffff, 0x8000_0000, u32::MAX, 0xffff_fffe] {
        for seq in [0u32, 1, 2, 0x7fff_ffff, 0x8000_0000, u32::MAX] {
            let expected = if nvgsp_fifo::fence_reached(value, seq) {
                1
            } else {
                0
            };
            assert_eq!(nv_gsp_fifo_fence_reached(value, seq), expected);
        }
    }
}

#[test]
fn stamp_mode_matches_the_crate() {
    let _guard = lock();
    for stamp_present in [0i32, 1] {
        for engine_is_gr in [0i32, 1] {
            for any_client in [0i32, 1] {
                for queue_len in [0u32, 4095, 4096] {
                    let mut mode = 99u32;
                    assert_eq!(
                        nv_gsp_fifo_stamp_mode(
                            stamp_present,
                            engine_is_gr,
                            any_client,
                            queue_len,
                            &mut mode
                        ),
                        NV_OK
                    );
                    let expected = match nvgsp_fifo::stamp::select_stamp_mode(
                        stamp_present != 0,
                        engine_is_gr != 0,
                        any_client != 0,
                        queue_len,
                    ) {
                        nvgsp_fifo::StampMode::None => 0,
                        nvgsp_fifo::StampMode::Gpu => 1,
                        nvgsp_fifo::StampMode::Cpu => 2,
                    };
                    assert_eq!(mode, expected);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Ring
// ---------------------------------------------------------------------------

fn create_ring(role: u32, pb_bytes: u32, pb_va: u64, sem_va: u64) -> *mut NvGspFifoRing {
    let mut ring = core::ptr::null_mut();
    assert_eq!(
        nv_gsp_fifo_ring_create(role, pb_bytes, pb_va, sem_va, &mut ring),
        NV_OK
    );
    ring
}

/// Reads the private ring state; the test module is a child of `fifo`, so the
/// pool and its fields are in scope. This is how the ABI's scalar state is
/// compared with the crate without adding a getter to the C surface.
fn ring_state(handle: *mut NvGspFifoRing) -> (u32, u32, u32) {
    let index = ring_index(handle).expect("live ring");
    RINGS[index]
        .with(|state| (state.pb_off, state.outstanding, state.seq))
        .expect("live ring")
}

#[test]
fn ring_create_rejects_bad_arguments() {
    let _guard = lock();
    let mut ring = core::ptr::null_mut();
    assert_eq!(
        nv_gsp_fifo_ring_create(2, 0x1000, 0, 0, &mut ring),
        NV_ERR_BAD_ARGUMENT
    );
    assert_eq!(
        nv_gsp_fifo_ring_create(0, 0x1001, 0, 0, &mut ring),
        NV_ERR_BAD_ARGUMENT
    );
    assert_eq!(
        nv_gsp_fifo_ring_create(0, 0, 0, 0, &mut ring),
        NV_ERR_BAD_ARGUMENT
    );
    assert_eq!(
        nv_gsp_fifo_ring_create(0, 0x1000, 0, 0, core::ptr::null_mut()),
        NV_ERR_BAD_ARGUMENT
    );
    assert_eq!(
        nv_gsp_fifo_ring_plan_host(ring, 1, core::ptr::null_mut()),
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn ring_pool_exhaustion_and_destroy() {
    let _guard = lock();
    let mut rings = [core::ptr::null_mut(); 5];
    for handle in rings.iter_mut().take(4) {
        assert_eq!(nv_gsp_fifo_ring_create(1, 0x1000, 0, 0, handle), NV_OK);
    }
    assert_eq!(
        nv_gsp_fifo_ring_create(1, 0x1000, 0, 0, &mut rings[4]),
        NV_ERR_FULL
    );
    for handle in rings.iter().take(4) {
        assert_eq!(nv_gsp_fifo_ring_destroy(*handle), NV_OK);
        assert_eq!(nv_gsp_fifo_ring_destroy(*handle), NV_OK);
    }
    assert_eq!(
        nv_gsp_fifo_ring_create(1, 0x1000, 0, 0, &mut rings[4]),
        NV_OK
    );
    assert_eq!(nv_gsp_fifo_ring_destroy(rings[4]), NV_OK);
    let mut seq = 0u32;
    assert_eq!(
        nv_gsp_fifo_ring_begin_host(rings[4], &mut seq),
        NV_ERR_STATE
    );
}

#[test]
fn host_submission_matches_the_crate() {
    let _guard = lock();
    let pb_bytes = 0x1000;
    let pb_va = 0x1069_0000;
    let sem_va = 0x1069_f000;
    let ring = create_ring(0, pb_bytes, pb_va, sem_va);
    let mut reference = Ring::new(RingRole::SharedGr, pb_bytes, pb_va, sem_va).unwrap();

    let steps: [(u32, bool); 11] = [
        (10, false),
        (120, false),
        (1, true),
        (200, true),
        (1, false),
        (1, true),
        (1, false),
        (1, false),
        (200, false),
        (200, false),
        (2000, false),
    ];
    for (count_dwords, async_) in steps {
        let mut plan = NvGspFifoHostPlan {
            hdr: hdr(32),
            bytes: 0,
            slot_bytes: 0,
            drain: 99,
            wrap: 99,
        };
        let status = nv_gsp_fifo_ring_plan_host(ring, count_dwords, &mut plan);
        let reference_plan = reference.plan_host_submit(count_dwords);
        match reference_plan {
            Ok(expected) => {
                assert_eq!(status, NV_OK);
                assert_eq!(plan.bytes, expected.bytes);
                assert_eq!(plan.slot_bytes, expected.slot_bytes);
                assert_eq!(plan.drain, expected.drain as u32);
                assert_eq!(plan.wrap, expected.wrap as u32);

                let mut seq = 0u32;
                assert_eq!(nv_gsp_fifo_ring_begin_host(ring, &mut seq), NV_OK);
                assert_eq!(seq, reference.begin_host_submit());

                let mut batch = NvGspFifoHostBatch {
                    hdr: hdr(80),
                    tail: [0; 8],
                    tail_words: 0,
                    slot_bytes: 0,
                    tail_va: 0,
                    entry: NvGspFifoSegment::default(),
                };
                assert_eq!(
                    nv_gsp_fifo_ring_build_host(ring, count_dwords, seq, &mut batch),
                    NV_OK
                );
                let expected_batch = reference.build_host_batch(count_dwords, seq);
                assert_eq!(batch.tail, expected_batch.tail);
                assert_eq!(batch.tail_words, 8);
                assert_eq!(batch.tail_va, expected_batch.tail_va);
                assert_eq!(batch.entry.va, expected_batch.entry.va);
                assert_eq!(batch.entry.dwords, expected_batch.entry.dwords);
                assert_eq!(batch.entry.flags, expected_batch.entry.flags);
                assert_eq!(batch.slot_bytes, expected_batch.slot_bytes);

                assert_eq!(
                    nv_gsp_fifo_ring_commit_host(ring, plan.bytes, async_ as i32),
                    NV_OK
                );
                reference.finish_host_plan(&expected);
                reference
                    .commit_host_submit(expected.bytes, async_)
                    .unwrap();
                assert_eq!(
                    ring_state(ring),
                    (reference.pb_off, reference.outstanding, reference.seq)
                );
            }
            Err(_) => {
                assert_eq!(status, NV_ERR_NO_SPACE);
                assert_eq!(
                    ring_state(ring),
                    (reference.pb_off, reference.outstanding, reference.seq)
                );
            }
        }
    }
    assert_eq!(nv_gsp_fifo_ring_destroy(ring), NV_OK);
}

#[test]
fn segment_submission_matches_the_crate() {
    let _guard = lock();
    let pb_bytes = 0x1000;
    let ring = create_ring(0, pb_bytes, 0x1069_0000, 0x1069_f000);
    let mut reference = Ring::new(RingRole::SharedGr, pb_bytes, 0x1069_0000, 0x1069_f000).unwrap();

    let segments = [
        NvGspFifoSegment {
            va: 0x1041_0000,
            dwords: 16,
            flags: 0,
        },
        NvGspFifoSegment {
            va: 0x1041_1000,
            dwords: 4,
            flags: 1,
        },
    ];
    let reference_segments = [
        Segment::new(0x1041_0000, 16, 0),
        Segment::new(0x1041_1000, 4, 1),
    ];

    for (count, coherent, no_wfi, has_stamp) in [
        (2u32, 0i32, 0i32, 0i32),
        (1, 1, 0, 1),
        (2, 1, 1, 0),
        (2, 0, 1, 1),
    ] {
        let mut plan = NvGspFifoSegmentPlan {
            hdr: hdr(24),
            drain: 99,
            wrap: 99,
        };
        assert_eq!(
            nv_gsp_fifo_ring_plan_segments(ring, count, &mut plan),
            NV_OK
        );
        let expected_plan = reference.plan_segments(count).unwrap();
        assert_eq!(plan.drain, expected_plan.drain as u32);
        assert_eq!(plan.wrap, expected_plan.wrap as u32);

        let mut seq = 0u32;
        assert_eq!(nv_gsp_fifo_ring_begin_host(ring, &mut seq), NV_OK);
        assert_eq!(seq, reference.begin_segment_submit());

        let mut batch = NvGspFifoSegmentBatch {
            hdr: hdr(1160),
            tail_words: [0; MAX_SEGMENT_TAIL_WORDS],
            tail_count: 0,
            prologue_present: 99,
            prologue_va: 99,
            entries: [NvGspFifoSegment::default(); EXEC_MAX_SEGMENTS as usize + 2],
            entry_count: 0,
            reserved: 99,
        };
        let status = nv_gsp_fifo_ring_build_segments(
            ring,
            segments.as_ptr(),
            count,
            seq,
            coherent,
            no_wfi,
            has_stamp,
            0x1069_f040,
            7,
            &mut batch,
        );
        let stamp = (has_stamp != 0).then(|| nvgsp_fifo::GpuStamp::new(0x1069_f040, 7));
        let expected = reference
            .build_segment_batch(
                &reference_segments[..count as usize],
                coherent != 0,
                stamp,
                seq,
                no_wfi != 0,
            )
            .unwrap();
        assert_eq!(status, NV_OK);
        assert_eq!(batch.tail_count as usize, expected.tail_words.len());
        assert_eq!(
            &batch.tail_words[..batch.tail_count as usize],
            expected.tail_words.as_slice()
        );
        assert_eq!(batch.prologue_present, coherent as u32);
        assert_eq!(batch.prologue_va, expected.prologue_va.unwrap_or(0));
        assert_eq!(batch.entry_count as usize, expected.entries.len());
        for (i, entry) in expected.entries.iter().enumerate() {
            assert_eq!(batch.entries[i].va, entry.va);
            assert_eq!(batch.entries[i].dwords, entry.dwords);
            assert_eq!(batch.entries[i].flags, entry.flags);
        }

        reference.finish_segment_plan(&reference.plan_segments(count).unwrap());
        reference.commit_segments(count, coherent != 0).unwrap();
        assert_eq!(
            nv_gsp_fifo_ring_commit_segments(ring, count, coherent),
            NV_OK
        );
        assert_eq!(
            ring_state(ring),
            (reference.pb_off, reference.outstanding, reference.seq)
        );
    }

    // Invalid segment / count are rejected without touching the ring.
    let mut batch = NvGspFifoSegmentBatch {
        hdr: hdr(1160),
        tail_words: [0; MAX_SEGMENT_TAIL_WORDS],
        tail_count: 0,
        prologue_present: 0,
        prologue_va: 0,
        entries: [NvGspFifoSegment::default(); EXEC_MAX_SEGMENTS as usize + 2],
        entry_count: 0,
        reserved: 0,
    };
    assert_eq!(
        nv_gsp_fifo_ring_build_segments(ring, core::ptr::null(), 0, 0, 0, 0, 0, 0, 0, &mut batch),
        NV_ERR_BAD_ARGUMENT
    );
    let bad = [NvGspFifoSegment {
        va: 1,
        dwords: 1,
        flags: 0,
    }];
    assert_eq!(
        nv_gsp_fifo_ring_build_segments(ring, bad.as_ptr(), 1, 0, 0, 0, 0, 0, 0, &mut batch),
        NV_ERR_BAD_ARGUMENT
    );
    assert_eq!(nv_gsp_fifo_ring_destroy(ring), NV_OK);
}

// ---------------------------------------------------------------------------
// Stamp queue
// ---------------------------------------------------------------------------

fn stamp(value: u32, seq: u32, offset: u32, slot: u16, serial: u32) -> NvGspFifoStamp {
    NvGspFifoStamp {
        value,
        seq,
        offset,
        serial,
        slot,
        reserved0: 0,
        reserved1: 0,
    }
}

struct CStampIo {
    /// value -> (code, semaphore value)
    states: HashMap<u32, (i32, u32)>,
    writes: Vec<(u32, u32)>,
    fail_write: bool,
}

extern "C" fn stamp_state(
    ctx: *mut core::ffi::c_void,
    stamp: *const NvGspFifoStamp,
    out_value: *mut u32,
) -> i32 {
    // SAFETY: the test passes a live `CStampIo` as `ctx`.
    let io = unsafe { &mut *(ctx as *mut CStampIo) };
    // SAFETY: `stamp` points to the caller's value.
    let key = unsafe { (*stamp).value };
    match io.states.get(&key).copied() {
        Some((code, value)) => {
            if code == 0 {
                // SAFETY: `out_value` points to the caller's u32.
                unsafe { *out_value = value };
            }
            code
        }
        None => 1,
    }
}

extern "C" fn stamp_write(ctx: *mut core::ffi::c_void, offset: u32, value: u32) -> i32 {
    // SAFETY: the test passes a live `CStampIo` as `ctx`.
    let io = unsafe { &mut *(ctx as *mut CStampIo) };
    if io.fail_write {
        return 0;
    }
    io.writes.push((offset, value));
    1
}

struct RefFence(HashMap<u32, StampFenceState>);

impl StampFence for RefFence {
    fn state_for(&mut self, stamp: &PendingStamp) -> StampFenceState {
        self.0
            .get(&stamp.value)
            .copied()
            .unwrap_or(StampFenceState::Complete)
    }
}

struct RefSink {
    writes: Vec<(u32, u32)>,
    fail: bool,
}

impl StampSink for RefSink {
    fn write_stamp(&mut self, offset: u32, value: u32) -> bool {
        if self.fail {
            return false;
        }
        self.writes.push((offset, value));
        true
    }
}

fn push_stamps(queue: *mut NvGspFifoStampQueue, reference: &mut StampQueue, values: &[u32]) {
    for (i, value) in values.iter().enumerate() {
        let c_stamp = stamp(*value, 1, 0x40 + i as u32 * 4, 0xffff, 0);
        assert_eq!(nv_gsp_fifo_stamp_push(queue, &c_stamp), NV_OK);
        let pending = PendingStamp {
            value: *value,
            seq: 1,
            offset: 0x40 + i as u32 * 4,
            serial: 0,
            slot: 0xffff,
        };
        reference.push(pending).unwrap();
    }
}

#[test]
fn stamp_queue_push_full_and_entry() {
    let _guard = lock();
    let mut queue = core::ptr::null_mut();
    assert_eq!(nv_gsp_fifo_stamp_queue_create(&mut queue), NV_OK);
    let mut reference = StampQueue::new();
    let values: Vec<u32> = (0..STAMP_QUEUE_CAPACITY).collect();
    push_stamps(queue, &mut reference, &values);
    assert_eq!(
        nv_gsp_fifo_stamp_push(queue, &stamp(1, 0, 0, 0, 0)),
        NV_ERR_FULL
    );
    assert!(reference.push(PendingStamp::default()).is_err());

    // The ABI masks the index like the crate.
    let mut entry = NvGspFifoStamp::default();
    assert_eq!(nv_gsp_fifo_stamp_entry(queue, 4096, &mut entry), NV_OK);
    assert_eq!(entry.value, 0);
    assert_eq!(nv_gsp_fifo_stamp_entry(queue, 4095, &mut entry), NV_OK);
    assert_eq!(entry.value, 4095);
    assert_eq!(entry.offset, 0x40 + 4095 * 4);
    assert_eq!(entry.slot, 0xffff);

    assert_eq!(nv_gsp_fifo_stamp_reset(queue), NV_OK);
    assert_eq!(nv_gsp_fifo_stamp_push(queue, &stamp(5, 0, 0, 0, 0)), NV_OK);
    assert_eq!(nv_gsp_fifo_stamp_entry(queue, 0, &mut entry), NV_OK);
    assert_eq!(entry.value, 5);
    assert_eq!(nv_gsp_fifo_stamp_queue_destroy(queue), NV_OK);
    assert_eq!(
        nv_gsp_fifo_stamp_push(queue, &stamp(5, 0, 0, 0, 0)),
        NV_ERR_STATE
    );
}

#[test]
fn stamp_advance_matches_the_crate() {
    let _guard = lock();
    let mut queue = core::ptr::null_mut();
    assert_eq!(nv_gsp_fifo_stamp_queue_create(&mut queue), NV_OK);
    let mut reference = StampQueue::new();
    push_stamps(queue, &mut reference, &[10, 20, 30]);

    let mut io = CStampIo {
        states: HashMap::from([
            (10u32, (0i32, 9u32)), // fence landed (9 >= seq 1)
            (20, (0, 0)),          // not landed (0 < 1)
            (30, (1, 0)),          // Complete
        ]),
        writes: Vec::new(),
        fail_write: false,
    };
    let c_io = NvGspFifoStampIo {
        ctx: (&mut io as *mut CStampIo).cast(),
        state_for: Some(stamp_state),
        write_stamp: Some(stamp_write),
    };
    let mut report = NvGspFifoStampReport {
        hdr: hdr(32),
        moved: 99,
        advanced: 99,
        written: 99,
        pending: 99,
    };
    assert_eq!(
        nv_gsp_fifo_stamp_advance(queue, 1, &c_io, &mut report),
        NV_OK
    );

    let mut fence = RefFence(HashMap::from([
        (10u32, StampFenceState::Sem(9)),
        (20, StampFenceState::Sem(0)),
        (30, StampFenceState::Complete),
    ]));
    let mut sink = RefSink {
        writes: Vec::new(),
        fail: false,
    };
    let expected = reference.advance(true, &mut sink, &mut fence);

    assert_eq!(report.moved, expected.moved as u32);
    assert_eq!(report.advanced, expected.advanced);
    assert_eq!(report.written, expected.written);
    assert_eq!(report.pending, 2); // 20 and 30 are still queued
    assert_eq!(io.writes, sink.writes);
    assert_eq!(io.writes, vec![(0x40, 10)]);
    assert_eq!(reference.head(), 1);

    // The stranded entry keeps the queue from advancing until its fence lands.
    let mut entry = NvGspFifoStamp::default();
    assert_eq!(nv_gsp_fifo_stamp_entry(queue, 1, &mut entry), NV_OK);
    assert_eq!(entry.value, 20);
    assert_eq!(nv_gsp_fifo_stamp_queue_destroy(queue), NV_OK);
}

#[test]
fn stamp_advance_stops_on_unreadable_and_failed_write() {
    let _guard = lock();
    let mut queue = core::ptr::null_mut();
    assert_eq!(nv_gsp_fifo_stamp_queue_create(&mut queue), NV_OK);
    let mut reference = StampQueue::new();
    push_stamps(queue, &mut reference, &[1, 2]);

    let mut io = CStampIo {
        states: HashMap::from([(1u32, (2i32, 0u32)), (2, (1, 0))]),
        writes: Vec::new(),
        fail_write: false,
    };
    let c_io = NvGspFifoStampIo {
        ctx: (&mut io as *mut CStampIo).cast(),
        state_for: Some(stamp_state),
        write_stamp: Some(stamp_write),
    };
    let mut report = NvGspFifoStampReport {
        hdr: hdr(32),
        moved: 99,
        advanced: 99,
        written: 99,
        pending: 99,
    };
    assert_eq!(
        nv_gsp_fifo_stamp_advance(queue, 1, &c_io, &mut report),
        NV_OK
    );
    assert_eq!(report.moved, 0);
    assert_eq!(report.advanced, 0);
    assert_eq!(report.pending, 2);

    // A failed sink write also stops the pass without consuming the entry.
    let mut io = CStampIo {
        states: HashMap::new(), // all Complete
        writes: Vec::new(),
        fail_write: true,
    };
    let c_io = NvGspFifoStampIo {
        ctx: (&mut io as *mut CStampIo).cast(),
        state_for: Some(stamp_state),
        write_stamp: Some(stamp_write),
    };
    assert_eq!(
        nv_gsp_fifo_stamp_advance(queue, 1, &c_io, &mut report),
        NV_OK
    );
    assert_eq!(report.moved, 0);
    assert_eq!(report.pending, 2);

    // Disabled: no writes even when every fence landed.
    let mut io = CStampIo {
        states: HashMap::new(),
        writes: Vec::new(),
        fail_write: false,
    };
    let c_io = NvGspFifoStampIo {
        ctx: (&mut io as *mut CStampIo).cast(),
        state_for: Some(stamp_state),
        write_stamp: Some(stamp_write),
    };
    assert_eq!(
        nv_gsp_fifo_stamp_advance(queue, 0, &c_io, &mut report),
        NV_OK
    );
    assert_eq!(report.advanced, 0);
    assert_eq!(nv_gsp_fifo_stamp_queue_destroy(queue), NV_OK);
}

#[test]
fn stamp_advance_is_monotonic_across_passes() {
    let _guard = lock();
    let mut queue = core::ptr::null_mut();
    assert_eq!(nv_gsp_fifo_stamp_queue_create(&mut queue), NV_OK);
    let mut reference = StampQueue::new();
    push_stamps(queue, &mut reference, &[5, 3, 9]);

    let mut io = CStampIo {
        states: HashMap::new(), // Complete
        writes: Vec::new(),
        fail_write: false,
    };
    let c_io = NvGspFifoStampIo {
        ctx: (&mut io as *mut CStampIo).cast(),
        state_for: Some(stamp_state),
        write_stamp: Some(stamp_write),
    };
    let mut report = NvGspFifoStampReport {
        hdr: hdr(32),
        moved: 0,
        advanced: 0,
        written: 0,
        pending: 0,
    };
    assert_eq!(
        nv_gsp_fifo_stamp_advance(queue, 1, &c_io, &mut report),
        NV_OK
    );
    let mut fence = RefFence(HashMap::new());
    let mut sink = RefSink {
        writes: Vec::new(),
        fail: false,
    };
    let expected = reference.advance(true, &mut sink, &mut fence);
    assert_eq!(report.advanced, expected.advanced);
    assert_eq!(report.written, expected.written);
    assert_eq!(report.pending, 0);
    // Writes stay monotonic; the counter never moves backwards.
    assert_eq!(
        io.writes,
        vec![(0x40, 5), (0x44, 5), (0x48, 9)],
        "crate wrote {:?}",
        sink.writes
    );
    assert_eq!(io.writes, sink.writes);
    assert_eq!(nv_gsp_fifo_stamp_queue_destroy(queue), NV_OK);
}
