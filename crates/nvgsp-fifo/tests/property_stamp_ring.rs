//! Deterministic property test: 5,000 random submit/complete/stamp steps with
//! a fixed-seed PRNG. Every invariant is checked after every step, and the
//! transcript proves the run is reproducible.
//!
//! Invariants held:
//!
//! * the completion semaphore and `stampWritten_` never decrease;
//! * no stamp advances past the last submission completed *in order* (the
//!   queue must stop at the first unfinished submission);
//! * the ring's `outstanding` counter equals the sum of the live submissions'
//!   contributions, never negative/over/under-counted;
//! * `pb_off` stays 256-aligned, never leaves the ring, and starts one slot
//!   inside capacity after a wrap;
//! * every queued stamp is written exactly once, in queue order;
//! * GPFIFO PUT advances by one entry per host submit and by
//!   `segments + 1 + coherence` per segment submit, with the 512-entry mask.

use nvgsp_fifo::{
    Engine, GpuStamp, MAX_OUTSTANDING, MockFenceRing, MockStampFence, PB_SLOT_BYTES,
    RecordingStampSink, Ring, RingRole, RingScheduler, STAMP_SHARED_SLOT, Segment, SegmentSubmit,
    StampQueue, VirtualClock,
};

const PB_VA: u64 = 0x1_0699_0000;
const SEM_VA: u64 = 0x1_069f_f000;
const STAMP_CTX: u64 = 0x1_0400_0000 + 0x29F_0000;
const CAPACITY: u32 = 0x60000;
const STEPS: u32 = 5_000;
const SEED: u64 = 0x5EED_0F17_2026_1128;

/// SplitMix64: tiny, dependency-free and identical on every target.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u32) -> u32 {
        assert!(n > 0);
        (self.next_u64() % u64::from(n)) as u32
    }

    fn chance(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }
}

#[derive(Clone, Copy)]
struct Inflight {
    seq: u32,
    /// This submission's contribution to `outstanding`, or 0 once a drain
    /// cleared the counter.
    accounted: u32,
}

struct Harness {
    sched: RingScheduler,
    clock: VirtualClock,
    probe: MockFenceRing,
    queue: StampQueue,
    fence: MockStampFence,
    sink: RecordingStampSink,
    inflight: Vec<Inflight>,
    done: Vec<bool>,
    watermark: u32,
    last_sem: u32,
    model_outstanding: u32,
    /// Contributions of submissions that already completed but have not been
    /// cleared by a ring drain. The ring counter keeps them until then.
    stale_outstanding: u32,
    entries_total: u32,
    pushes: u32,
    stamp_seqs: Vec<u32>,
    last_written: u32,
    checked_writes: u32,
    transcript: Vec<[u32; 8]>,
    rng: Rng,
}

impl Harness {
    fn new(seed: u64) -> Self {
        let ring = Ring::new(RingRole::SharedGr, CAPACITY, PB_VA, SEM_VA).unwrap();
        Self {
            sched: RingScheduler::new(Some(ring), None),
            clock: VirtualClock::new(0),
            probe: MockFenceRing::new(SEM_VA, 0),
            queue: StampQueue::new(),
            fence: MockStampFence::default().with_shared(0),
            sink: RecordingStampSink::default(),
            inflight: Vec::new(),
            done: vec![false; STEPS as usize + 2],
            watermark: 0,
            last_sem: 0,
            model_outstanding: 0,
            stale_outstanding: 0,
            entries_total: 0,
            pushes: 0,
            stamp_seqs: Vec::new(),
            last_written: 0,
            checked_writes: 0,
            transcript: Vec::with_capacity(STEPS as usize),
            rng: Rng::new(seed),
        }
    }

    fn ring(&self) -> &Ring {
        self.sched.gr.as_ref().unwrap()
    }

    fn set_sem(&mut self, sem: u32) {
        assert!(
            sem >= self.last_sem,
            "completion semaphore went backwards: {} -> {sem}",
            self.last_sem
        );
        self.last_sem = sem;
        self.probe.mmio.set(SEM_VA, sem);
        self.fence.shared = Some(sem);
    }

    fn recompute_watermark(&mut self) {
        while self.done[(self.watermark + 1) as usize] {
            self.watermark += 1;
        }
    }

    /// Retire exactly the stamps whose own submission is complete in order.
    fn advance_stamps(&mut self) {
        let _ = self.queue.advance(true, &mut self.sink, &mut self.fence);

        assert_eq!(
            self.queue.head() + self.queue.len(),
            self.queue.tail(),
            "queue positions must not diverge"
        );
        let expected = self
            .stamp_seqs
            .iter()
            .filter(|&&seq| seq <= self.watermark)
            .count() as u32;
        assert_eq!(
            self.queue.head(),
            expected,
            "advanced {} stamps but only {} are complete in order (watermark {})",
            self.queue.head(),
            expected,
            self.watermark
        );
        if !self.queue.is_empty() {
            let head = self.queue.entry(self.queue.head());
            assert!(
                head.seq > self.watermark,
                "head stamp seq {} is at or behind the in-order watermark {}",
                head.seq,
                self.watermark
            );
        }

        assert_eq!(
            self.sink.writes.len() as u32,
            self.queue.head(),
            "every retired stamp must be written exactly once"
        );
        assert!(
            self.queue.written() >= self.last_written,
            "stampWritten_ went backwards: {} -> {}",
            self.last_written,
            self.queue.written()
        );
        self.last_written = self.queue.written();

        for i in self.checked_writes as usize..self.queue.head() as usize {
            let (offset, value) = self.sink.writes[i];
            let seq = self.stamp_seqs[i];
            assert_eq!(value, seq, "write {i} did not carry its own sequence");
            assert_eq!(
                offset,
                seq * 4,
                "write {i} landed at the wrong stamp offset"
            );
        }
        self.checked_writes = self.queue.head();
    }

    fn complete_all(&mut self) {
        let mut seqs: Vec<u32> = self.inflight.iter().map(|s| s.seq).collect();
        seqs.sort_unstable();
        for seq in seqs {
            self.done[seq as usize] = true;
        }
        for submission in &self.inflight {
            self.stale_outstanding += submission.accounted;
        }
        self.inflight.clear();
        self.recompute_watermark();
        self.set_sem(self.watermark);
        self.advance_stamps();
        assert!(
            self.queue.is_empty(),
            "all submissions are complete in order, so every stamp must retire"
        );
    }

    fn submit(&mut self) {
        let segment = self.rng.chance(40);
        let n = 1 + self.rng.below(8);
        let coherent = self.rng.chance(50);

        // Predict every drain condition so the 2 s drain wait always lands on
        // its first read instead of spinning two million times.
        let (will_wrap, gate) = {
            let ring = self.ring();
            let will_wrap = ring.pb_off + 512 > CAPACITY;
            let gate = if segment {
                ring.outstanding.saturating_add(n) > MAX_OUTSTANDING
            } else {
                ring.outstanding > MAX_OUTSTANDING
            };
            (will_wrap, gate)
        };
        if will_wrap || gate {
            self.complete_all();
        }

        let expected_seq = self.ring().seq.wrapping_add(1);

        if segment {
            let segments: Vec<Segment> = (0..n)
                .map(|i| Segment::new(0x1041_0000 + u64::from(i) * 0x1000, 4 + i, i % 2))
                .collect();
            let stamp_va = STAMP_CTX + u64::from(expected_seq) * 4;
            let out = self
                .sched
                .submit_segments(
                    SegmentSubmit {
                        engine: Engine::Gr,
                        segments: &segments,
                        coherent,
                        stamp: Some(GpuStamp::new(stamp_va, expected_seq)),
                        stamp_slot: None,
                        any_client_channel: true,
                        trusted: false,
                        admin: false,
                        requested_no_wfi: false,
                    },
                    &mut self.queue,
                    &mut self.clock,
                    &mut self.probe,
                    &mut self.fence,
                    &mut self.sink,
                )
                .expect("the in-flight window keeps room in the stamp queue");

            assert_eq!(out.seq, expected_seq);
            assert!(out.cpu_stamp, "the shared GR stamp must use the CPU queue");
            let pending = out.pending_stamp.expect("cpu stamp");
            assert_eq!(pending.slot, STAMP_SHARED_SLOT);
            assert_eq!(pending.offset, expected_seq * 4);
            assert_eq!(pending.seq, expected_seq);
            assert_eq!(out.batch.outstanding_add, n + 1 + u32::from(coherent));
            assert_eq!(out.batch.slot_bytes, PB_SLOT_BYTES);

            if out.drained {
                self.model_outstanding = 0;
                self.stale_outstanding = 0;
                for submission in &mut self.inflight {
                    submission.accounted = 0;
                }
            }
            self.model_outstanding += out.batch.outstanding_add;
            self.inflight.push(Inflight {
                seq: expected_seq,
                accounted: out.batch.outstanding_add,
            });
            self.entries_total += out.batch.outstanding_add;
            self.pushes += 1;
            self.stamp_seqs.push(expected_seq);
            assert_eq!(
                self.ring().gpfifo.put(),
                self.entries_total & 511,
                "segment submit must queue prologue + segments + tail"
            );
            self.finish_step(1, expected_seq, out.drained, out.wrapped);
        } else {
            let out = self
                .sched
                .submit_host(Engine::Gr, n, true, &mut self.clock, &mut self.probe)
                .expect("host submissions always fit");
            assert_eq!(out.seq, expected_seq);
            assert!(out.pending);

            if out.drained {
                self.model_outstanding = 0;
                self.stale_outstanding = 0;
                for submission in &mut self.inflight {
                    submission.accounted = 0;
                }
            }
            self.model_outstanding += 1;
            self.inflight.push(Inflight {
                seq: expected_seq,
                accounted: 1,
            });
            self.entries_total += 1;
            assert_eq!(
                self.ring().gpfifo.put(),
                self.entries_total & 511,
                "host submit queues exactly one entry"
            );
            self.finish_step(2, expected_seq, out.drained, out.wrapped);
        }
    }

    fn complete_one(&mut self) {
        let index = self.rng.below(self.inflight.len() as u32) as usize;
        let submission = self.inflight.swap_remove(index);
        let pb_before = self.ring().pb_off;
        let outstanding_before = self.ring().outstanding;
        self.stale_outstanding += submission.accounted;

        self.done[submission.seq as usize] = true;
        self.recompute_watermark();
        self.set_sem(self.watermark);
        self.advance_stamps();

        let (off, outstanding, put, head, written) = {
            let ring = self.ring();
            (
                ring.pb_off,
                ring.outstanding,
                ring.gpfifo.put(),
                self.queue.head(),
                self.queue.written(),
            )
        };
        assert_eq!(off, pb_before, "a completion never moves the PB offset");
        assert_eq!(
            outstanding, outstanding_before,
            "a lone completion never changes the outstanding counter"
        );
        assert_eq!(outstanding, self.model_outstanding);
        self.transcript
            .push([3, submission.seq, off, outstanding, head, written, put, 0]);
    }

    fn finish_step(&mut self, kind: u32, seq: u32, drained: bool, wrapped: bool) {
        let (seq_actual, off, outstanding, put) = {
            let ring = self.ring();
            (ring.seq, ring.pb_off, ring.outstanding, ring.gpfifo.put())
        };
        assert_eq!(seq_actual, seq);
        assert_eq!(
            outstanding, self.model_outstanding,
            "outstanding accounting diverged"
        );
        let accounted: u32 =
            self.inflight.iter().map(|s| s.accounted).sum::<u32>() + self.stale_outstanding;
        assert_eq!(
            accounted, self.model_outstanding,
            "outstanding over/under-counted"
        );
        assert_eq!(off % PB_SLOT_BYTES, 0, "pb_off must stay 256-aligned");
        assert!(off <= CAPACITY, "pb_off {off} left capacity {CAPACITY}");
        if wrapped {
            assert!(
                off < CAPACITY,
                "after a wrap the ring must be inside capacity"
            );
            assert_eq!(off, PB_SLOT_BYTES, "a wrap restarts at one slot");
        }
        assert!(put < 512);
        self.transcript.push([
            kind,
            seq,
            off,
            outstanding,
            self.queue.head(),
            self.queue.written(),
            put,
            u32::from(drained) | (u32::from(wrapped) << 1),
        ]);
    }
}

fn run(seed: u64) -> Vec<[u32; 8]> {
    let mut harness = Harness::new(seed);
    for _ in 0..STEPS {
        if harness.inflight.is_empty() || harness.rng.chance(55) {
            harness.submit();
        } else {
            harness.complete_one();
        }
    }
    harness.complete_all();

    assert!(harness.queue.is_empty());
    assert_eq!(
        harness.sink.writes.len() as u32,
        harness.pushes,
        "every stamp must be written exactly once"
    );
    assert_eq!(
        harness.queue.written(),
        harness.stamp_seqs.last().copied().unwrap_or(0)
    );
    assert_eq!(
        harness.watermark,
        harness.ring().seq,
        "everything is complete at the end"
    );
    assert_eq!(harness.model_outstanding, harness.ring().outstanding);
    assert_eq!(
        harness.stale_outstanding, harness.model_outstanding,
        "after everything completes, all contributions are pending a drain"
    );
    assert_eq!(
        harness.ring().gpfifo.put(),
        harness.entries_total & 511,
        "PUT must be the masked number of queued entries"
    );
    harness.transcript
}

#[test]
fn random_submit_complete_stamp_traffic_keeps_every_invariant() {
    let transcript = run(SEED);
    assert_eq!(transcript.len(), STEPS as usize);
    let wraps = transcript.iter().filter(|entry| entry[7] & 2 != 0).count();
    let drains = transcript.iter().filter(|entry| entry[7] & 1 != 0).count();
    assert!(wraps > 0, "the seed must exercise at least one PB wrap");
    assert!(drains > 0, "the seed must exercise the drain path");
}

#[test]
fn the_same_seed_replays_an_identical_transcript() {
    assert_eq!(run(SEED), run(SEED));
}
