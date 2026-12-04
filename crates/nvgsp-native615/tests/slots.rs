//! Slot lifecycle: exhaustion, reuse, owner binding, caller-buffer pinning,
//! close-while-open and generation checks.

use nvgsp_native615::{
    CLIENT_SLOTS, ClientKind, ClientMode, ClientSlot, CloseOutcome, ConnId, CreateGrant,
    Reservation, Reservations, Return, SlotTable, Stage, TeardownAttempt, video_engine,
};

fn plain(table: &mut SlotTable, owner: u64) -> CreateGrant {
    table
        .create(ConnId(owner), ClientKind::Plain, None)
        .unwrap()
}

fn gpu_success(table: &mut SlotTable, slot: usize) {
    table.set_mode(slot, ClientMode::for_operation(13)).unwrap();
    table.mark_live(slot, Stage::SetupComplete).unwrap();
}

fn verified_teardown(table: &mut SlotTable, slot: usize) {
    table.begin_teardown(slot).unwrap();
    table.set_stage(slot, Stage::TeardownComplete).unwrap();
    table.finish_teardown(slot, Return::Success);
}

#[test]
fn select_client_keeps_the_active_slot_while_busy() {
    assert_eq!(SlotTable::select_client(3, true, 3), Ok(3));
    assert_eq!(SlotTable::select_client(2, true, 3), Err(Return::Busy));
    assert_eq!(SlotTable::select_client(16, false, 3), Err(Return::Busy));
    assert_eq!(SlotTable::select_client(0, false, 3), Ok(0));
    assert_eq!(SlotTable::select_client(15, true, 3), Err(Return::Busy));
}

#[test]
fn sixteen_slots_then_busy() {
    let mut table = SlotTable::new();
    for index in 0..CLIENT_SLOTS {
        let grant = plain(&mut table, index as u64 + 1);
        assert_eq!(grant.slot, index);
        assert!(!grant.reset);
        assert!(!grant.user_buffer);
    }
    assert!(table.any_owned());
    assert_eq!(
        table.create(ConnId(99), ClientKind::Plain, None),
        Err(Return::Busy)
    );
    for index in 0..CLIENT_SLOTS {
        assert_eq!(table.owned_slot(ConnId(index as u64 + 1)), Some(index));
        assert_eq!(
            table.create(ConnId(index as u64 + 1), ClientKind::Plain, None),
            Err(Return::Busy)
        );
    }
    assert_eq!(table.owned_slot(ConnId(99)), None);
}

#[test]
fn teardown_reuse_and_owner_release() {
    let mut table = SlotTable::new();
    let a = plain(&mut table, 1);
    gpu_success(&mut table, a.slot);
    verified_teardown(&mut table, a.slot);
    assert_eq!(table.slot(a.slot).unwrap().owner, None);
    assert_eq!(table.slot(a.slot).unwrap().status, 0);
    let b = plain(&mut table, 2);
    assert_eq!(b.slot, a.slot);
    assert!(!b.reset, "finish_teardown already cleared the record");
}

#[test]
fn unverified_teardown_blocks_reuse() {
    let mut table = SlotTable::new();
    let a = plain(&mut table, 1);
    gpu_success(&mut table, a.slot);
    table.begin_teardown(a.slot).unwrap();
    table.set_stage(a.slot, Stage::TeardownUnmapped).unwrap();
    table.finish_teardown(a.slot, Return::Success);
    assert_eq!(table.slot(a.slot).unwrap().owner, None);
    assert!(!table.slot(a.slot).unwrap().available_for_new());
    assert_eq!(
        table
            .create(ConnId(2), ClientKind::Plain, None)
            .unwrap()
            .slot,
        1
    );
    table.finish_teardown(a.slot, Return::IoError);
    assert_eq!(table.slot(a.slot).unwrap().status, Return::IoError.raw());
}

#[test]
fn defensive_reset_of_a_verified_record() {
    let mut table = SlotTable::new();
    {
        let slot = table.slot_mut(0).unwrap();
        slot.attempted = true;
        slot.torn_down = true;
        slot.stage = Stage::TeardownComplete;
        slot.status = 0;
        slot.live = false;
    }
    let grant = plain(&mut table, 7);
    assert_eq!(grant.slot, 0);
    assert!(grant.reset);
    assert!(!table.slot(0).unwrap().attempted);
}

#[test]
fn busy_slot_is_not_recycled() {
    let mut table = SlotTable::new();
    {
        let slot = table.slot_mut(0).unwrap();
        slot.attempted = true;
        slot.torn_down = true;
        slot.stage = Stage::TeardownComplete;
        slot.status = 0;
    }
    // The runtime is inside slot 0; create may not clear it.
    let grant = table.create(ConnId(7), ClientKind::Plain, Some(0)).unwrap();
    assert_eq!(grant.slot, 1);
}

#[test]
fn caller_buffer_survives_destroy_until_close() {
    let mut table = SlotTable::new();
    let a = table
        .create(ConnId(1), ClientKind::UserBuffer, None)
        .unwrap();
    assert!(a.user_buffer);
    table
        .set_mode(a.slot, ClientMode::for_operation(13))
        .unwrap();
    table.mark_live(a.slot, Stage::SetupComplete).unwrap();
    table
        .map_user_buffer(a.slot, 0x8000_0000, 0x8000_0000 + 0x1_0000)
        .unwrap();
    verified_teardown(&mut table, a.slot);
    let record = table.slot(a.slot).unwrap();
    assert_eq!(record.owner, None);
    assert_eq!(record.buffer_owner, Some(ConnId(1)));
    assert!(record.buffer_live, "the caller's pages stay mapped");
    let b = table
        .create(ConnId(2), ClientKind::UserBuffer, None)
        .unwrap();
    assert_eq!(b.slot, 1, "slot 0 is still buffer-pinned");
    let outcome = table.close_finish(ConnId(1), None);
    assert_eq!(outcome.released_buffers, 1);
    assert!(!outcome.orphaned);
    assert!(!table.slot(a.slot).unwrap().buffer_live);
    assert!(table.slot(a.slot).unwrap().available_for_new());
    let c = table
        .create(ConnId(3), ClientKind::UserBuffer, None)
        .unwrap();
    assert_eq!(c.slot, 0);
}

#[test]
fn close_while_open_pins_everything() {
    let mut table = SlotTable::new();
    let a = table
        .create(ConnId(1), ClientKind::UserBuffer, None)
        .unwrap();
    table
        .set_mode(a.slot, ClientMode::for_operation(13))
        .unwrap();
    table.mark_live(a.slot, Stage::SetupComplete).unwrap();
    table
        .map_user_buffer(a.slot, 0x8000_0000, 0x8000_0000 + 0x1_0000)
        .unwrap();
    assert_eq!(table.close_begin(ConnId(1)), Some(a.slot));
    table.begin_teardown(a.slot).unwrap();
    table.set_stage(a.slot, Stage::TeardownDetached).unwrap();
    table.finish_teardown(a.slot, Return::Timeout);
    let outcome = table.close_finish(
        ConnId(1),
        Some(TeardownAttempt {
            slot: a.slot,
            ok: false,
        }),
    );
    assert_eq!(
        outcome,
        CloseOutcome {
            teardown: Some(TeardownAttempt {
                slot: a.slot,
                ok: false
            }),
            orphaned: true,
            released_buffers: 0,
        }
    );
    assert_eq!(table.owned_slot(ConnId(1)), Some(a.slot));
    assert_eq!(
        table.create(ConnId(1), ClientKind::Plain, None),
        Err(Return::Busy)
    );
    let b = plain(&mut table, 2);
    assert_eq!(b.slot, 1);
}

#[test]
fn failed_create_rolls_back_owner_and_buffer() {
    let mut table = SlotTable::new();
    let a = table
        .create(ConnId(1), ClientKind::UserBuffer, None)
        .unwrap();
    table.abort_create(a, false);
    assert_eq!(table.owned_slot(ConnId(1)), None);
    let record = table.slot(a.slot).unwrap();
    assert_eq!(record.buffer_owner, None);
    assert!(!record.buffer_live);
    assert!(!record.user_buffer);

    let b = table
        .create(ConnId(2), ClientKind::UserBuffer, None)
        .unwrap();
    table.abort_create(b, true);
    assert_eq!(table.owned_slot(ConnId(2)), None);
    assert_eq!(table.slot(b.slot).unwrap().buffer_owner, Some(ConnId(2)));
}

#[test]
fn release_all_drops_every_owner() {
    let mut table = SlotTable::new();
    for owner in 0..4 {
        table
            .create(ConnId(owner), ClientKind::UserBuffer, None)
            .unwrap();
    }
    assert!(table.any_owned());
    table.release_all();
    assert!(!table.any_owned());
    for slot in table.slots() {
        assert_eq!(slot.buffer_owner, None);
        assert!(!slot.buffer_live);
    }
}

#[test]
fn reservation_generation_and_collision() {
    let root = 0x2000_0000;
    let mut reservations = Reservations::new(7, root);
    assert_eq!(reservations.reuse(0, 0x1000), None);
    assert_eq!(
        reservations.record(0, 0x1_0000_0000, 0x1000, 8, 0x1000),
        Err(Return::Offline)
    );
    assert_eq!(
        reservations.record(0, root, 0x1000, 7, 0x1000),
        Err(Return::Offline)
    );
    assert_eq!(
        reservations.record(0, 0x1_0000_0000, 0x2000, 7, 0x1000),
        Err(Return::Offline)
    );
    let physical = reservations
        .record(0, 0x1_0000_0000, 0x1000, 7, 0x1000)
        .unwrap();
    assert_eq!(physical, 0x1_0000_0000);
    assert_eq!(reservations.reuse(0, 0x1000), None, "not free yet");
    reservations.release(0, physical);
    assert_eq!(reservations.reuse(0, 0x1000), Some(physical));
    assert_eq!(reservations.reuse(0, 0x1000), None, "taken again");
    reservations.release(0, physical);
    reservations.set_generation(8);
    assert_eq!(reservations.reuse(0, 0x1000), None, "old epoch");
    assert_eq!(
        reservations.slot(0),
        Some(&Reservation {
            physical,
            bytes: 0x1000,
            generation: 7,
            free: true,
        })
    );
}

#[test]
fn reserve_bytes_matches_the_header() {
    assert_eq!(Reservations::reserve_bytes(8 << 20), (8 << 20) + (72 << 20));
}

#[test]
fn video_bind_and_submit_rules() {
    let mut table = SlotTable::new();
    let a = table
        .create(ConnId(1), ClientKind::UserBuffer, None)
        .unwrap();
    table
        .set_mode(a.slot, ClientMode::for_operation(13))
        .unwrap();
    table.mark_live(a.slot, Stage::SetupComplete).unwrap();
    table
        .map_user_buffer(a.slot, 0x8000_0000, 0x8000_0000 + 0x1_0000)
        .unwrap();
    assert_eq!(table.open_video_gate(a.slot), Ok(()));
    assert_eq!(
        table.bind_video(a.slot, 0, 0x8000_0000, 16, false),
        Ok(nvgsp_native615::VideoBind { bring_up: false })
    );
    // Before the channel exists the engine may still change (source: the
    // mismatch test is `q.nvdec && q.nvdecVideo != engine`).
    assert_eq!(
        table.bind_video(a.slot, 1, 0x8000_0000, 16, false),
        Ok(nvgsp_native615::VideoBind { bring_up: false })
    );
    assert_eq!(table.slot(a.slot).unwrap().video.engine, 1);
    assert_eq!(
        table.bind_video(a.slot, 0, 0x8000_0000, 16, false),
        Ok(nvgsp_native615::VideoBind { bring_up: false })
    );
    assert_eq!(
        table.bind_video(a.slot, 2, 0x8000_0000, 16, false),
        Err(Return::BadArgument)
    );
    assert_eq!(
        table.bind_video(a.slot, 0, 0x8000_0000, 0x20_0000, true),
        Ok(nvgsp_native615::VideoBind { bring_up: false })
    );
    assert_eq!(table.slot(a.slot).unwrap().video.pb_words, 0);
    assert_eq!(table.opened_video(a.slot, 0, 0), Err(Return::BadArgument));
    table.opened_video(a.slot, 0x1234_0005, 0).unwrap();
    assert_eq!(
        table.bind_video(a.slot, 1, 0x8000_0000, 16, false),
        Err(Return::BadArgument)
    );
    assert!(!table.slot(a.slot).unwrap().video.faulted);
    table.slot_mut(a.slot).unwrap().video.faulted = true;
    assert_eq!(table.submit_video(a.slot), Err(Return::IoError));
    table.slot_mut(a.slot).unwrap().video.faulted = false;
    table.slot_mut(a.slot).unwrap().video.pb_va = 0x8000_1000;
    table.slot_mut(a.slot).unwrap().video.pb_words = 4;
    assert_eq!(table.submit_video(a.slot), Ok(1));
    assert_eq!(table.slot(a.slot).unwrap().video.put, 1);
    table.slot_mut(a.slot).unwrap().video.pb_va = 0x8001_0000;
    assert_eq!(table.submit_video(a.slot), Err(Return::BadArgument));
    table.slot_mut(a.slot).unwrap().video.pb_va = 0x8000_1002;
    assert_eq!(table.submit_video(a.slot), Err(Return::BadArgument));
}

#[test]
fn video_engines_are_the_pinned_three() {
    assert_eq!(video_engine(0).unwrap().name, "nvdec0");
    assert_eq!(video_engine(0).unwrap().obj_class, 0xc9b0);
    assert_eq!(video_engine(1).unwrap().engine_type, 0x1b);
    assert_eq!(video_engine(2).unwrap().engine_type, 0x33);
    assert!(video_engine(3).is_none());
}

#[test]
fn empty_slot_is_never_reusable() {
    let slot = ClientSlot::empty();
    assert!(!slot.reusable(None, 0));
    assert!(slot.available_for_new());
}
