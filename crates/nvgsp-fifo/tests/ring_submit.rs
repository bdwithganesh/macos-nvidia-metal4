//! End-to-end ring submission state machines.

use nvgsp_fifo::{
    Engine, GpuStamp, MockFenceRing, MockStampFence, RecordingStampSink, Ring, RingRole,
    RingScheduler, Segment, SegmentSubmit, StampQueue, SubmitError, VirtualClock,
};

const GR_SEM: u64 = 0x1069_ff000;
const GR_PB: u64 = 0x10699_0000;
const STAMP_BASE: u64 = 0x1_0400_0000 + 0x29F_0000;

fn gr_ring() -> Ring {
    Ring::new(RingRole::SharedGr, 0x60000, GR_PB, GR_SEM).unwrap()
}

#[test]
fn host_submit_end_to_end_golden() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 1);
    let mut sched = RingScheduler::new(Some(gr_ring()), None);

    let out = sched
        .submit_host(Engine::Gr, 10, false, &mut clock, &mut probe)
        .unwrap();
    assert_eq!(out.seq, 1);
    assert_eq!(
        out.batch.tail,
        nvgsp_fifo::SemRelease::wfi(GR_SEM, 1).words()
    );
    assert_eq!(out.batch.entry.encode(), [0x0699_0000, 0x0000_4801]);
    assert!(!out.pending);
    assert!(out.poll.unwrap().reached);
    assert_eq!(sched.gr_ring().unwrap().pb_off, 256);
    assert_eq!(sched.gr_ring().unwrap().outstanding, 0);
    assert_eq!(sched.gr_ring().unwrap().gpfifo.put(), 1);
}

#[test]
fn async_host_submit_keeps_an_outstanding_entry() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 0);
    let mut sched = RingScheduler::new(Some(gr_ring()), None);

    let out = sched
        .submit_host(Engine::Gr, 4, true, &mut clock, &mut probe)
        .unwrap();
    assert!(out.pending);
    assert!(out.poll.is_none());
    assert_eq!(sched.gr_ring().unwrap().outstanding, 1);
    assert_eq!(sched.gr_ring().unwrap().pb_off, 256);
    assert_eq!(clock.sleep_calls(), 0);
}

#[test]
fn host_submit_wraps_after_draining_the_ring() {
    let mut ring = Ring::new(RingRole::SharedGr, 512, GR_PB, GR_SEM).unwrap();
    ring.pb_off = 512;
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 1);
    let mut sched = RingScheduler::new(Some(ring), None);

    let out = sched
        .submit_host(Engine::Gr, 1, false, &mut clock, &mut probe)
        .unwrap();
    assert!(out.drained);
    assert!(out.wrapped);
    assert_eq!(out.batch.tail_va, GR_PB);
    assert_eq!(sched.gr_ring().unwrap().pb_off, 256);
}

#[test]
fn host_submit_no_space_does_not_touch_the_ring() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 0);
    let mut sched = RingScheduler::new(Some(gr_ring()), None);

    assert_eq!(
        sched.submit_host(Engine::Gr, 0x60000 / 4, false, &mut clock, &mut probe),
        Err(SubmitError::NoSpace)
    );
    assert_eq!(sched.gr_ring().unwrap().seq, 0);
    assert_eq!(sched.gr_ring().unwrap().pb_off, 0);
}

#[test]
fn segment_submit_with_cpu_stamp_and_no_wfi() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 1);
    let mut sched = RingScheduler::new(Some(gr_ring()), None);
    let mut queue = StampQueue::new();
    let mut fence = MockStampFence::default().with_shared(1);
    let mut sink = RecordingStampSink::default();

    let segs = [Segment::new(0x1041_0000, 16, 0)];
    let out = sched
        .submit_segments(
            SegmentSubmit {
                engine: Engine::Gr,
                segments: &segs,
                coherent: true,
                stamp: Some(GpuStamp::new(STAMP_BASE + 0x40, 7)),
                stamp_slot: None,
                any_client_channel: true,
                trusted: false,
                admin: true,
                requested_no_wfi: true,
            },
            &mut queue,
            &mut clock,
            &mut probe,
            &mut fence,
            &mut sink,
        )
        .unwrap();

    assert_eq!(out.seq, 1);
    assert!(out.no_wfi);
    assert!(out.cpu_stamp);
    assert_eq!(out.batch.tail_words.len(), 9, "coherence head + fence");
    assert_eq!(out.batch.tail_words[0], 0x8000_0014);
    assert_eq!(out.batch.tail_words[6], 0x0000_0001);
    assert_eq!(out.pending_stamp.unwrap().offset, 0x40);
    assert_eq!(out.pending_stamp.unwrap().slot, 0xffff);
    assert_eq!(queue.len(), 1);
    assert_eq!(sched.gr_ring().unwrap().pb_off, 256);
    assert_eq!(sched.gr_ring().unwrap().outstanding, 3);
    assert_eq!(sched.gr_ring().unwrap().gpfifo.put(), 3);
    assert_eq!(sched.gr_ring().unwrap().gpfifo.entries()[0].dwords, 3);

    let report = queue.advance(true, &mut sink, &mut fence);
    assert_eq!(report.advanced, 1);
    assert_eq!(sink.writes, vec![(0x40, 7)]);
}

#[test]
fn segment_submit_full_stamp_queue_rejects_before_touching_the_ring() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 1);
    let mut sched = RingScheduler::new(Some(gr_ring()), None);
    let mut queue = StampQueue::new();
    for i in 0..4096u32 {
        queue
            .push(nvgsp_fifo::PendingStamp::new(i, 1, STAMP_BASE, 0, 1))
            .unwrap();
    }
    let mut fence =
        MockStampFence::default().with_ring(nvgsp_fifo::mock::MockStampRing::live(0, 1, 0));
    let mut sink = RecordingStampSink::default();
    let segs = [Segment::new(0x1041_0000, 4, 0)];

    let err = sched
        .submit_segments(
            SegmentSubmit {
                engine: Engine::Gr,
                segments: &segs,
                coherent: false,
                stamp: Some(GpuStamp::new(STAMP_BASE, 1)),
                stamp_slot: Some((0, 1)),
                any_client_channel: true,
                trusted: false,
                admin: false,
                requested_no_wfi: false,
            },
            &mut queue,
            &mut clock,
            &mut probe,
            &mut fence,
            &mut sink,
        )
        .unwrap_err();
    assert_eq!(err, SubmitError::NoResources);
    assert_eq!(sched.gr_ring().unwrap().pb_off, 0);
    assert_eq!(sched.gr_ring().unwrap().seq, 0);
    assert_eq!(sched.gr_ring().unwrap().gpfifo.put(), 0);
    assert_eq!(queue.len(), 4096);
}

#[test]
fn segment_gpu_stamp_when_no_client_channel_exists() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 1);
    let mut sched = RingScheduler::new(Some(gr_ring()), None);
    let mut queue = StampQueue::new();
    let mut fence = MockStampFence::default();
    let mut sink = RecordingStampSink::default();
    let segs = [Segment::new(0x1041_0000, 4, 0)];

    let out = sched
        .submit_segments(
            SegmentSubmit {
                engine: Engine::Gr,
                segments: &segs,
                coherent: false,
                stamp: Some(GpuStamp::new(STAMP_BASE + 0x40, 9)),
                stamp_slot: None,
                any_client_channel: false,
                trusted: true,
                admin: false,
                requested_no_wfi: false,
            },
            &mut queue,
            &mut clock,
            &mut probe,
            &mut fence,
            &mut sink,
        )
        .unwrap();
    assert!(!out.cpu_stamp);
    assert!(out.pending_stamp.is_none());
    assert_eq!(
        out.batch.tail_words.len(),
        14,
        "stamp + fence, no coherence"
    );
    assert_eq!(out.batch.tail_words[0], 0x2005_0017);
    assert!(queue.is_empty());
}

#[test]
fn segment_cpu_stamp_flag_is_derived_from_the_carried_stamp() {
    // The submit path used to derive a `cpu_stamp` bool from
    // `req.stamp.is_some()` and then `expect` the same field again when it
    // queued the stamp. The pair is one `Option<GpuStamp>` now, so no request
    // can abort; this test pins the mapping over every combination of
    // stamp x client channel x queue state.
    for stamp in [None, Some(GpuStamp::new(STAMP_BASE + 0x40, 7))] {
        for any_client_channel in [false, true] {
            for full_queue in [false, true] {
                let mut clock = VirtualClock::new(0);
                let mut probe = MockFenceRing::new(GR_SEM, 1);
                let mut sched = RingScheduler::new(Some(gr_ring()), None);
                let mut queue = StampQueue::new();
                if full_queue {
                    for i in 0..4096u32 {
                        queue
                            .push(nvgsp_fifo::PendingStamp::new(i, 1, STAMP_BASE, 0, 1))
                            .unwrap();
                    }
                }
                // Slot 0 stays unreached, so `pre_submit` cannot drain a full
                // queue here (that is the gate the next test relies on).
                let mut fence = MockStampFence::default()
                    .with_ring(nvgsp_fifo::mock::MockStampRing::live(0, 1, 0));
                let mut sink = RecordingStampSink::default();
                let segs = [Segment::new(0x1041_0000, 16, 0)];
                let label =
                    format!("stamp={stamp:?} client={any_client_channel} full={full_queue}");

                let result = sched.submit_segments(
                    SegmentSubmit {
                        engine: Engine::Gr,
                        segments: &segs,
                        coherent: true,
                        stamp,
                        stamp_slot: Some((0, 1)),
                        any_client_channel,
                        trusted: false,
                        admin: true,
                        requested_no_wfi: false,
                    },
                    &mut queue,
                    &mut clock,
                    &mut probe,
                    &mut fence,
                    &mut sink,
                );

                // A CPU stamp is queued exactly when the request carried one
                // and the client-channel gate accepted it.
                let want_cpu = stamp.is_some() && any_client_channel && !full_queue;
                let want_queued = if want_cpu {
                    1
                } else if full_queue {
                    4096
                } else {
                    0
                };
                match result {
                    Ok(out) => {
                        assert_eq!(out.cpu_stamp, want_cpu, "{label}");
                        assert_eq!(out.pending_stamp.is_some(), want_cpu, "{label}");
                        assert_eq!(queue.len(), want_queued, "{label}");
                        if let Some(pending) = out.pending_stamp {
                            let stamp = stamp.expect("a queued stamp was requested");
                            assert_eq!(pending.value, stamp.value, "{label}");
                            assert_eq!(pending.slot, 0, "{label}");
                            assert_eq!(pending.serial, 1, "{label}");
                        }
                    }
                    Err(err) => {
                        // Only "stamped client work with a full stamp queue" is
                        // rejected, and it is rejected before the ring moves.
                        assert_eq!(err, SubmitError::NoResources, "{label}");
                        assert!(
                            full_queue && stamp.is_some() && any_client_channel,
                            "{label}"
                        );
                        assert_eq!(sched.gr_ring().unwrap().seq, 0, "{label}");
                        assert_eq!(sched.gr_ring().unwrap().pb_off, 0, "{label}");
                        assert_eq!(queue.len(), 4096, "{label}");
                    }
                }
            }
        }
    }
}

#[test]
fn segment_submit_gate_only_covers_stamped_or_trusted_work() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 1);
    let mut sched = RingScheduler::new(Some(gr_ring()), None);
    sched.gr_stall.hung = true;
    let mut queue = StampQueue::new();
    let mut fence = MockStampFence::default();
    let mut sink = RecordingStampSink::default();
    let segs = [Segment::new(0x1041_0000, 4, 0)];

    let mut req = SegmentSubmit {
        engine: Engine::Gr,
        segments: &segs,
        coherent: false,
        stamp: Some(GpuStamp::new(STAMP_BASE, 1)),
        stamp_slot: None,
        any_client_channel: false,
        trusted: false,
        admin: false,
        requested_no_wfi: false,
    };
    assert_eq!(
        sched
            .submit_segments(
                req, &mut queue, &mut clock, &mut probe, &mut fence, &mut sink
            )
            .unwrap_err(),
        SubmitError::NotReady
    );

    // Unstamped, untrusted work is not gated by the 0.180.12 check.
    req.stamp = None;
    req.trusted = false;
    assert!(
        sched
            .submit_segments(
                req, &mut queue, &mut clock, &mut probe, &mut fence, &mut sink
            )
            .is_ok()
    );
}

#[test]
fn no_wfi_is_only_honoured_for_admin_callers() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 1);
    let mut sched = RingScheduler::new(Some(gr_ring()), None);
    let mut queue = StampQueue::new();
    let mut fence = MockStampFence::default();
    let mut sink = RecordingStampSink::default();
    let segs = [Segment::new(0x1041_0000, 4, 0)];

    let out = sched
        .submit_segments(
            SegmentSubmit {
                engine: Engine::Gr,
                segments: &segs,
                coherent: false,
                stamp: None,
                stamp_slot: None,
                any_client_channel: false,
                trusted: false,
                admin: false,
                requested_no_wfi: true,
            },
            &mut queue,
            &mut clock,
            &mut probe,
            &mut fence,
            &mut sink,
        )
        .unwrap();
    assert!(!out.no_wfi);
    assert_eq!(out.batch.tail_words[5], 0x0010_0001);
}

#[test]
fn segment_drain_and_wrap() {
    let mut ring = Ring::new(RingRole::SharedGr, 1024, GR_PB, GR_SEM).unwrap();
    ring.pb_off = 1024;
    ring.seq = 3;
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 3);
    let mut sched = RingScheduler::new(Some(ring), None);
    let mut queue = StampQueue::new();
    let mut fence = MockStampFence::default();
    let mut sink = RecordingStampSink::default();
    let segs = [Segment::new(0x1041_0000, 4, 0)];

    let out = sched
        .submit_segments(
            SegmentSubmit {
                engine: Engine::Gr,
                segments: &segs,
                coherent: false,
                stamp: None,
                stamp_slot: None,
                any_client_channel: false,
                trusted: false,
                admin: false,
                requested_no_wfi: false,
            },
            &mut queue,
            &mut clock,
            &mut probe,
            &mut fence,
            &mut sink,
        )
        .unwrap();
    assert!(out.drained);
    assert!(out.wrapped);
    assert_eq!(out.seq, 4);
    assert_eq!(out.batch.tail_va, GR_PB);
    assert_eq!(sched.gr_ring().unwrap().pb_off, 256);
    assert_eq!(sched.gr_ring().unwrap().outstanding, 2);
}

#[test]
fn segment_submit_rejects_bad_segments() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 1);
    let mut sched = RingScheduler::new(Some(gr_ring()), None);
    let mut queue = StampQueue::new();
    let mut fence = MockStampFence::default();
    let mut sink = RecordingStampSink::default();
    let bad = [Segment::new(1, 4, 0)];

    let out = sched.submit_segments(
        SegmentSubmit {
            engine: Engine::Gr,
            segments: &bad,
            coherent: false,
            stamp: None,
            stamp_slot: None,
            any_client_channel: false,
            trusted: false,
            admin: false,
            requested_no_wfi: false,
        },
        &mut queue,
        &mut clock,
        &mut probe,
        &mut fence,
        &mut sink,
    );
    assert_eq!(out.unwrap_err(), SubmitError::BadArgument);
}
