//! Fault record codec, shadow/replayable plans, RC-vs-notice pairing and the
//! cancel/ack rules.

use nvgsp_native615::fault::{
    FAULT_RECORD_BYTES, FaultError, fault_type, owned_cross_vas_denial, owned_read_only_denial,
    probe_record_matches,
};
use nvgsp_native615::{
    CancelPlan, CancelRegs, FaultQueueHeader, FaultRecord, FaultTracker, GmmuStaticInfo,
    NoticeOutcome, RcEvent, RcOutcome, ShadowFaultPlan, Stage, VideoChannelView,
    advance_cancel_get, decode_record, non_replayable_plan, plan_external_cancel,
    plan_owned_cancel, replayable_plan,
};

const INST: u64 = 0x1_2345_6000;
const PAGE: u64 = 0x2_3456_7000;

fn raw_record(
    instance: u64,
    page: u64,
    replayable: bool,
    access: u32,
    kind: u32,
    engine: u32,
    valid: bool,
) -> [u8; FAULT_RECORD_BYTES] {
    let mut raw = [0u8; FAULT_RECORD_BYTES];
    let put = |raw: &mut [u8; 32], at: usize, value: u32| {
        raw[at..at + 4].copy_from_slice(&value.to_le_bytes());
    };
    put(&mut raw, 0, instance as u32);
    put(&mut raw, 4, (instance >> 32) as u32);
    put(&mut raw, 8, page as u32);
    put(&mut raw, 12, (page >> 32) as u32);
    put(&mut raw, 16, 0x89ab_cdef);
    put(&mut raw, 20, 0x0000_0001);
    put(&mut raw, 24, engine);
    let mut flags = kind & 31;
    flags |= access << 16;
    flags |= 3 << 24; // gpcId
    flags |= 5 << 8; // clientId
    flags |= 1 << 20; // mmuClientType
    if replayable {
        flags |= 1 << 7;
    }
    if valid {
        flags |= 1 << 31;
    }
    flags |= 1 << 30; // replayableEnabled, as a real GSP record reports it
    put(&mut raw, 28, flags);
    raw
}

fn ours() -> [u8; FAULT_RECORD_BYTES] {
    raw_record(INST, PAGE, false, 1, 6, 0x13, true)
}

fn view(slot: usize, token: u32) -> [VideoChannelView; 2] {
    let mut slots = [VideoChannelView::default(); 2];
    slots[slot] = VideoChannelView {
        live: true,
        video_scheduled: true,
        video_engine: 0x13,
        video_token: token,
        faulted: false,
    };
    slots
}

fn rc(chid: u32, except_type: u32) -> RcEvent {
    RcEvent {
        engine: 1,
        chid,
        except_type,
        fault_va: PAGE,
    }
}

fn rc_video(chid: u32, except_type: u32) -> RcEvent {
    RcEvent {
        engine: 0x13,
        chid,
        except_type,
        fault_va: PAGE,
    }
}

#[test]
fn record_decode_is_exact() {
    let raw = raw_record(INST, PAGE, false, 1, 6, 0x13, true);
    let record = decode_record(&raw).unwrap();
    assert_eq!(record.instance_page_address, INST);
    assert_eq!(record.fault_page_address, PAGE);
    assert_eq!(record.timestamp, 0x0000_0001_89ab_cdef);
    assert_eq!(record.engine_id, 0x13);
    assert_eq!(record.fault_type, 6);
    assert_eq!(record.client_id, 5);
    assert_eq!(record.access_type, 1);
    assert_eq!(record.gpc_id, 3);
    assert_eq!(record.mmu_client_type, 1);
    assert!(!record.replayable);
    assert!(!record.protected_mode);
    assert!(record.replayable_enabled);

    let replay = decode_record(&raw_record(INST, PAGE, true, 1, 1, 5, true)).unwrap();
    assert!(replay.replayable);
}

#[test]
fn malformed_records_are_refused() {
    let good = ours();
    assert_eq!(decode_record(&good[..31]), None);
    let mut long = [0u8; 64];
    long[..32].copy_from_slice(&good);
    assert_eq!(decode_record(&long), None);
    let mut invalid = good;
    invalid[31] &= 0x7f;
    assert_eq!(decode_record(&invalid), None);
    assert_eq!(decode_record(&[]), None);
}

#[test]
fn queue_header_validation() {
    let info = GmmuStaticInfo {
        non_replayable_bytes: 64 * 4096,
        ..GmmuStaticInfo::default()
    };
    let plan = non_replayable_plan(&info).unwrap();
    assert_eq!(
        plan,
        ShadowFaultPlan {
            pages: 64,
            usable_entries: 8191
        }
    );
    let mut header = FaultQueueHeader::new(plan.usable_entries);
    header.put = 5;
    assert_eq!(header.pending(&info), Ok(5));
    assert!(header.validate(&info).is_ok());

    let mut wrong = header;
    wrong.capacity += 1;
    assert_eq!(wrong.validate(&info), Err(FaultError::WrongCapacity));
    let mut wrong = header;
    wrong.msg_size = 64;
    assert_eq!(wrong.validate(&info), Err(FaultError::WrongMessageSize));
    let mut wrong = header;
    wrong.allocator = 0x1000;
    assert_eq!(wrong.validate(&info), Err(FaultError::ManagedQueue));
    let mut wrong = header;
    wrong.data = 0x1000;
    assert_eq!(wrong.validate(&info), Err(FaultError::ManagedQueue));
    let mut wrong = header;
    wrong.get = wrong.capacity;
    assert_eq!(wrong.validate(&info), Err(FaultError::BadIndex));
    let mut wrong = header;
    wrong.put = u64::MAX;
    assert_eq!(wrong.validate(&info), Err(FaultError::BadIndex));
    assert_eq!(
        FaultQueueHeader {
            capacity: 1,
            allocator: 0,
            data: 0,
            msg_size: 32,
            get: 0,
            put: 0,
        }
        .validate(&GmmuStaticInfo {
            non_replayable_bytes: 32,
            ..GmmuStaticInfo::default()
        }),
        Err(FaultError::BadBufferSize)
    );
}

#[test]
fn buffer_plans_reject_metadata_and_bad_sizes() {
    let base = GmmuStaticInfo {
        replayable_bytes: 4096,
        non_replayable_bytes: 8192,
        ..GmmuStaticInfo::default()
    };
    assert_eq!(replayable_plan(&base), Ok(1));
    assert_eq!(non_replayable_plan(&base).unwrap().pages, 2);
    assert_eq!(
        replayable_plan(&GmmuStaticInfo {
            replayable_metadata_bytes: 32,
            ..base
        }),
        Err(FaultError::MetadataPresent)
    );
    assert_eq!(
        non_replayable_plan(&GmmuStaticInfo {
            non_replayable_metadata_bytes: 32,
            ..base
        }),
        Err(FaultError::MetadataPresent)
    );
    assert_eq!(
        non_replayable_plan(&GmmuStaticInfo {
            non_replayable_bytes: 63,
            ..base
        }),
        Err(FaultError::BadBufferSize)
    );
    assert_eq!(
        non_replayable_plan(&GmmuStaticInfo {
            non_replayable_bytes: 100,
            ..base
        }),
        Err(FaultError::BadBufferSize)
    );
    assert_eq!(
        non_replayable_plan(&GmmuStaticInfo {
            non_replayable_bytes: 3001 * 4096,
            ..base
        }),
        Err(FaultError::BufferTooLarge)
    );
    assert_eq!(
        replayable_plan(&GmmuStaticInfo {
            replayable_bytes: 257 * 4096,
            ..base
        }),
        Err(FaultError::BufferTooLarge)
    );
}

#[test]
fn notice_then_rc_pairs_and_clears_pending() {
    let mut tracker = FaultTracker::new();
    let mut slots = view(0, 0x1234_0005);
    assert_eq!(tracker.on_notice(0), NoticeOutcome::Queued);
    assert!(tracker.pending);
    assert_eq!(tracker.notices_unpaired, 1);
    assert_eq!(tracker.mmu_fault_events, 1);
    assert_eq!(
        tracker.on_rc(rc_video(5, 31), &mut slots, 10),
        RcOutcome::Attributed { slot: 0 }
    );
    assert!(slots[0].faulted);
    assert!(!tracker.pending);
    assert_eq!(tracker.notices_unpaired, 0);
    assert_eq!(tracker.mmu_fault_events, 1);
}

#[test]
fn rc_credit_absorbs_the_following_notice() {
    let mut tracker = FaultTracker::new();
    let mut slots = view(0, 5);
    assert_eq!(
        tracker.on_rc(rc_video(5, 31), &mut slots, 1_000),
        RcOutcome::Attributed { slot: 0 }
    );
    assert_eq!(tracker.nvdec_rc_unpaired, 1);
    assert_eq!(
        tracker.on_notice(1_000 + 1_999_999_999),
        NoticeOutcome::AbsorbedNvdec
    );
    assert!(!tracker.pending);
    assert_eq!(tracker.nvdec_rc_unpaired, 0);
    assert_eq!(tracker.mmu_fault_events, 1);
    assert_eq!(tracker.on_notice(1_000), NoticeOutcome::Queued);
    assert!(tracker.pending);
}

#[test]
fn stale_credit_never_absorbs_a_later_notice() {
    let mut tracker = FaultTracker::new();
    let mut slots = view(0, 5);
    tracker.on_rc(rc_video(5, 31), &mut slots, 0);
    assert_eq!(tracker.on_notice(2_000_000_001), NoticeOutcome::Queued);
    assert_eq!(tracker.nvdec_rc_unpaired, 0);
    assert_eq!(tracker.notices_unpaired, 1);
}

#[test]
fn unattributed_rc_poisons_the_epoch() {
    let mut tracker = FaultTracker::new();
    let mut slots = view(0, 5);
    tracker.on_notice(0);
    assert_eq!(
        tracker.on_rc(rc_video(9, 31), &mut slots, 1),
        RcOutcome::Unattributed
    );
    assert!(tracker.other_mmu_fault);
    assert!(tracker.pending);
    assert_eq!(tracker.notices_unpaired, 0);
    assert_eq!(tracker.nvdec_rc_unpaired, 0);
    // A later owned RC consumes its notice but cannot clear the pending flag.
    assert_eq!(
        tracker.on_rc(rc_video(5, 31), &mut slots, 2),
        RcOutcome::Attributed { slot: 0 }
    );
    assert_eq!(tracker.notices_unpaired, 0);
    assert!(tracker.pending);
    assert!(tracker.other_mmu_fault);
    assert!(slots[0].faulted);
}

#[test]
fn two_notices_need_two_attributed_rcs() {
    let mut tracker = FaultTracker::new();
    let mut slots = view(0, 5);
    tracker.on_notice(0);
    tracker.on_notice(1);
    assert_eq!(tracker.notices_unpaired, 2);
    tracker.on_rc(rc_video(5, 31), &mut slots, 2);
    assert_eq!(tracker.notices_unpaired, 1);
    assert!(tracker.pending);
    tracker.on_rc(rc_video(5, 31), &mut slots, 3);
    assert_eq!(tracker.notices_unpaired, 0);
    assert!(!tracker.pending);
}

#[test]
fn non_mmu_exception_is_only_counted() {
    let mut tracker = FaultTracker::new();
    let mut slots = view(0, 5);
    assert_eq!(
        tracker.on_rc(rc_video(5, 109), &mut slots, 0),
        RcOutcome::OtherException
    );
    assert_eq!(tracker.rc_events, 1);
    assert!(!tracker.pending);
    assert!(!slots[0].faulted);
    assert_eq!(tracker.rc_chid_log[0], 5);
}

#[test]
fn burst_attribution_accepts_one_bad_type_then_the_fault() {
    let mut tracker = FaultTracker::new();
    let mut slots = view(0, 5);
    tracker.on_rc(rc(5, 109), &mut slots, 0);
    tracker.pending = true;
    tracker.on_rc(rc(5, 31), &mut slots, 1);
    assert!(tracker.attributed_burst(0, 5, 1));
    assert!(!tracker.attributed_burst(2, 5, 1));
    assert!(!tracker.attributed_burst(0, 5, 0x1b));
    assert!(!tracker.attributed_burst(0, 6, 1));
    assert!(!tracker.attributed_burst(2, 5, 1));
    let mut foreign = FaultTracker::new();
    let mut slots = view(0, 5);
    foreign.on_rc(rc(6, 109), &mut slots, 0);
    foreign.pending = true;
    foreign.on_rc(rc(5, 31), &mut slots, 1);
    assert!(!foreign.attributed_burst(0, 5, 1));
}

#[test]
fn burst_longer_than_eight_is_never_attributed() {
    let mut tracker = FaultTracker::new();
    let mut slots = view(0, 5);
    for i in 0..8 {
        tracker.on_rc(rc(5, 109), &mut slots, i);
    }
    tracker.pending = true;
    tracker.on_rc(rc(5, 31), &mut slots, 8);
    assert_eq!(tracker.rc_events, 9);
    assert!(!tracker.attributed_burst(0, 5, 1));
    assert!(tracker.attributed_burst(1, 5, 1));
}

#[test]
fn strict_cancel_attribution_requires_exactly_one_rc() {
    let mut tracker = FaultTracker::new();
    let mut slots = view(0, 5);
    tracker.on_rc(rc(5, 31), &mut slots, 0);
    assert!(tracker.attributed_cancel(5, PAGE, true, true));
    assert!(!tracker.attributed_cancel(5, PAGE + 0x1000, true, true));
    assert!(!tracker.attributed_cancel(5, PAGE, false, true));
    assert!(!tracker.attributed_cancel(5, PAGE, true, false));
    assert!(!tracker.attributed_cancel(6, PAGE, true, true));
    tracker.on_rc(rc(5, 31), &mut slots, 1);
    assert!(!tracker.attributed_cancel(5, PAGE, true, true));
    let empty = FaultTracker::new();
    assert!(!empty.attributed_cancel(5, PAGE, true, true));
}

fn replay_ring(entries: u32) -> Vec<[u8; 32]> {
    (0..entries).map(|_| ours()).collect()
}

fn regs(size: u32, get: u32, put: u32) -> CancelRegs {
    CancelRegs { size, get, put }
}

#[test]
fn external_cancel_validates_and_consumes() {
    let entries = 16;
    let ring = replay_ring(entries);
    let plan = plan_external_cancel(
        regs(0x8000_0000 | entries, 3, 6),
        entries as usize * 32,
        INST,
        &ring,
    )
    .unwrap();
    assert_eq!(
        plan,
        CancelPlan {
            entries,
            get: 3,
            put: 6,
            pending: 3
        }
    );
    assert_eq!(
        advance_cancel_get(plan, 8, INST, &ring),
        Ok(nvgsp_native615::CancelAdvance {
            final_put: 8,
            late: 2,
            total: 5
        })
    );
}

#[test]
fn cancel_registers_mask_their_index_bits() {
    let regs = CancelRegs {
        size: 0x8000_0000 | 16,
        get: 0xabc0_0003,
        put: 0x1230_0006,
    };
    assert_eq!(regs.entries(), 16);
    assert_eq!(regs.pending(), 3);
    let ring = replay_ring(16);
    let plan = plan_external_cancel(regs, 16 * 32, INST, &ring).unwrap();
    assert_eq!(plan.get, 3);
    assert_eq!(plan.put, 6);
    assert_eq!(plan.pending, 3);
}

#[test]
fn external_cancel_refuses_bad_rings() {
    let entries = 16;
    let ring = replay_ring(entries);
    let bytes = entries as usize * 32;
    assert_eq!(
        plan_external_cancel(regs(0x8000_0000 | entries, 5, 5), bytes, INST, &ring),
        Err(FaultError::NoPending)
    );
    assert_eq!(
        plan_external_cancel(regs(entries, 0, 1), bytes, INST, &ring),
        Err(FaultError::BadIndex)
    );
    assert_eq!(
        plan_external_cancel(regs(0x8000_0000, 0, 0), bytes, INST, &ring),
        Err(FaultError::BadIndex)
    );
    assert_eq!(
        plan_external_cancel(regs(0x8000_0000 | entries, 0, 1), 31, INST, &ring),
        Err(FaultError::BufferMismatch)
    );
    assert_eq!(
        plan_external_cancel(regs(0x8000_0000 | entries, 15, 15), bytes, INST, &ring),
        Err(FaultError::NoPending)
    );
    let mut foreign = ring.clone();
    foreign[5] = raw_record(INST + 0x1000, PAGE, false, 1, 6, 0x13, true);
    assert_eq!(
        plan_external_cancel(regs(0x8000_0000 | entries, 3, 7), bytes, INST, &foreign),
        Err(FaultError::NotOurs)
    );
    let mut stripped = ring.clone();
    stripped[4][31] &= 0x7f;
    assert_eq!(
        plan_external_cancel(regs(0x8000_0000 | entries, 3, 7), bytes, INST, &stripped),
        Err(FaultError::NotOurs)
    );
}

#[test]
fn external_cancel_caps_pending_at_eight() {
    let entries = 16;
    let ring = replay_ring(entries);
    assert_eq!(
        plan_external_cancel(
            regs(0x8000_0000 | entries, 0, 9),
            entries as usize * 32,
            INST,
            &ring
        ),
        Err(FaultError::TooManyPending)
    );
    assert!(
        plan_owned_cancel(
            regs(0x8000_0000 | entries, 0, 9),
            entries as usize * 32,
            INST,
            &ring
        )
        .is_ok()
    );
}

#[test]
fn owned_cancel_treats_no_pending_as_a_hang() {
    let entries = 8;
    let ring = replay_ring(entries);
    assert_eq!(
        plan_owned_cancel(regs(0x8000_0000 | entries, 4, 4), 8 * 32, INST, &ring),
        Err(FaultError::NoPending)
    );
    assert!(plan_owned_cancel(regs(0x8000_0000 | entries, 4, 5), 8 * 32, INST, &ring).is_ok());
}

#[test]
fn get_advance_rejects_foreign_or_out_of_range() {
    let entries = 16;
    let ring = replay_ring(entries);
    let plan = plan_owned_cancel(
        regs(0x8000_0000 | entries, 0, 2),
        entries as usize * 32,
        INST,
        &ring,
    )
    .unwrap();
    assert_eq!(
        advance_cancel_get(plan, entries, INST, &ring),
        Err(FaultError::BadAdvance)
    );
    assert_eq!(
        advance_cancel_get(plan, 1, INST, &ring),
        Err(FaultError::BadAdvance)
    );
    let mut foreign = ring.clone();
    foreign[3] = raw_record(INST + 0x1000, PAGE, false, 1, 6, 0x13, true);
    assert_eq!(
        advance_cancel_get(plan, 4, INST, &foreign),
        Err(FaultError::NotOurs)
    );
    assert_eq!(advance_cancel_get(plan, 2, INST, &ring).unwrap().late, 0);
}

#[test]
fn owned_write_classification() {
    let record = decode_record(&raw_record(INST, PAGE, false, 1, 6, 0x13, true)).unwrap();
    assert!(owned_read_only_denial(&record, INST, PAGE));
    assert!(!owned_read_only_denial(&record, INST + 0x1000, PAGE));
    assert!(!owned_read_only_denial(&record, INST, PAGE + 0x1000));
    let cross = decode_record(&raw_record(INST, PAGE, false, 1, 0, 0x13, true)).unwrap();
    assert!(owned_cross_vas_denial(&cross, INST, PAGE));
    assert!(!owned_read_only_denial(&cross, INST, PAGE));
    let replay = decode_record(&raw_record(INST, PAGE, true, 1, 6, 0x13, true)).unwrap();
    assert!(!owned_read_only_denial(&replay, INST, PAGE));
    let mut pages = [0u64; 2];
    pages[0] = PAGE;
    let mut instances = [0u64; 2];
    instances[0] = INST;
    assert!(probe_record_matches(&record, 2, instances, pages));
    assert!(!probe_record_matches(&record, 5, instances, pages));
    assert!(!probe_record_matches(&record, 1, instances, pages));
}

#[test]
fn fault_record_type_defaults_and_stage_rule() {
    let record = FaultRecord::default();
    assert_eq!(record.fault_type, 0);
    assert!(!nvgsp_native615::fault::cancelable_stage(
        Stage::SetupComplete
    ));
    assert!(nvgsp_native615::fault::cancelable_stage(
        Stage::SetupHostFence
    ));
    assert_eq!(fault_type::READ_ONLY_VIOLATION, 6);
    let mut tracker = FaultTracker::new();
    tracker.pending = true;
    tracker.clear_epoch();
    assert!(tracker.clean());
    tracker.queued_event();
    assert_eq!(tracker.mmu_fault_events, 1);
    tracker.reset();
    assert_eq!(tracker.rc_events, 0);
}
