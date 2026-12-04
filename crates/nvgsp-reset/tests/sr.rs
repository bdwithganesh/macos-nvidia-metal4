//! SR (FBSR) step machine, buffer planner, memory list and Booter Unload.

mod support;

use nvgsp_fw::wpr::RadixError;
use nvgsp_reset::hw::{BooterOutcome, FwsecOutcome, RpcReply, Sec2Outcome};
use nvgsp_reset::sr::{
    DISP_SAVE_BYTES, FBSR_MEMLIST, GSP_MBOX0, SrStageError, SrStep, build_fbsr_memlist, sr_cycle,
    sr_resume, sr_stage_plan, sr_suspend, unload_view,
};
use nvgsp_reset::{Event, IoReturn};
use support::*;

fn failed_sec2() -> Sec2Outcome {
    Sec2Outcome::default()
}

#[test]
fn standard_plan_sizes_come_from_the_metadata() {
    let plan = plan();
    assert_eq!(plan.sr_bytes, 0x18_0000);
    // radixLayout(0x180000): 384 data pages, three table pages.
    assert_eq!(plan.radix_data_bytes, 0x18_0000);
    assert_eq!(plan.radix_table_bytes, 3 * 4096);
    assert_eq!(plan.rsvd_bytes, 0);
    assert_eq!(plan.fbsr_bytes, 0x09_0000);
    assert_eq!(plan.meta_bytes, 4096);
    assert_eq!(plan.disp_save_bytes, DISP_SAVE_BYTES);
}

#[test]
fn the_reserved_gap_below_the_non_wpr_heap_is_counted() {
    let mut meta = meta();
    meta.non_wpr_heap_offset = 0x40_0000;
    meta.frts_offset = 0x60_0000;
    meta.frts_size = 0x10_0000;
    // fbFreeLimit_ is the last usable FB offset; the gap is
    // nonWprHeapOffset - (fbFreeLimit_ + 1).
    let plan = sr_stage_plan(Some(&meta), true, 0x1000, 0x20_0000).unwrap();
    assert_eq!(plan.rsvd_bytes, 0x40_0000 - (0x20_0000 + 1));
    assert_eq!(
        plan.fbsr_bytes,
        (0x8_0000 + 0x1f_ffff + 0x1_0000 + 4095) & !4095
    );

    // A zero limit means "no window configured" and contributes nothing.
    let plan = sr_stage_plan(Some(&meta), true, 0x1000, 0).unwrap();
    assert_eq!(plan.rsvd_bytes, 0);
}

#[test]
fn plan_rejections_are_the_source_short_circuits() {
    let meta_value = meta();
    assert_eq!(
        sr_stage_plan(None, true, 0x1000, 0),
        Err(SrStageError::NoMeta)
    );
    assert_eq!(
        sr_stage_plan(Some(&meta_value), false, 0x1000, 0),
        Err(SrStageError::BooterNotReady)
    );
    assert_eq!(
        sr_stage_plan(Some(&meta_value), true, 0, 0),
        Err(SrStageError::NoDisplayInstance)
    );

    let mut inverted = meta();
    inverted.non_wpr_heap_offset = 0x40_0000;
    inverted.non_wpr_heap_size = 0;
    inverted.frts_offset = 0x10_0000;
    inverted.frts_size = 0x10_0000;
    assert_eq!(
        sr_stage_plan(Some(&inverted), true, 0x1000, 0),
        Err(SrStageError::SrBytesUnderflow)
    );

    let mut zero_fbsr = meta();
    zero_fbsr.non_wpr_heap_size = 0;
    zero_fbsr.vga_workspace_size = 0;
    zero_fbsr.frts_offset = 0x20_0000;
    assert_eq!(
        sr_stage_plan(Some(&zero_fbsr), true, 0x1000, 0),
        Err(SrStageError::FbsrZero)
    );

    let mut overflowing = meta();
    overflowing.non_wpr_heap_size = u64::MAX;
    assert_eq!(
        sr_stage_plan(Some(&overflowing), true, 0x1000, 0),
        Err(SrStageError::Overflow)
    );

    // radixLayout rejects a zero image before the metadata subtraction can.
    let mut tiny = meta();
    tiny.frts_offset = 0x18_0000;
    tiny.frts_size = 0;
    assert!(matches!(
        sr_stage_plan(Some(&tiny), true, 0x1000, 0),
        Err(SrStageError::Radix(RadixError::ZeroSize))
    ));
}

#[test]
fn the_bundled_unload_blob_parses() {
    // The 570.144 AD10x blob is user-supplied at build time (no NVIDIA
    // firmware in the repository). Without it, the view must fail closed.
    if !nvgsp_fw::unload_blob_available() {
        assert!(unload_view().is_err(), "an empty blob must not parse");
        return;
    }
    assert_eq!(nvgsp_fw::UNLOAD_AD10X.len(), 41592);
    let view = unload_view().expect("bundled unload blob must parse");
    assert_eq!(view.image_size, 40704);
    assert_eq!(view.image_size as usize, view.image.len());
    assert_eq!(view.signature_size, 384);
    assert_eq!(view.signature_count, 2);
    assert_eq!(view.patch_location, 20496);
    assert_eq!(view.fuse_version, 1);
    assert_eq!(view.engine_id, 1);
    assert_eq!(view.ucode_id, 3);
    assert_eq!(view.layout.app_count, 1);
    assert_eq!(view.layout.os_code_size, 256);
}

#[test]
fn fbsr_memlist_bytes() {
    let pages = 144u32;
    let pfns: Vec<u64> = (0..pages).map(|i| 0x1000 + u64::from(i)).collect();
    let bytes = build_fbsr_memlist(0xc0d0_0001, 0xc0d0_0080, 0x09_0000, &pfns).unwrap();
    assert_eq!(bytes.len(), 56 + 144 * 8);
    assert_eq!(&bytes[0..4], &0xc0d0_0001u32.to_le_bytes());
    assert_eq!(&bytes[4..8], &0xc0d0_0080u32.to_le_bytes());
    assert_eq!(&bytes[8..12], &FBSR_MEMLIST.to_le_bytes());
    assert_eq!(&bytes[12..16], &0x81u32.to_le_bytes());
    assert_eq!(&bytes[16..20], &0x4000_0010u32.to_le_bytes());
    assert_eq!(&bytes[20..32], &[0u8; 12]);
    assert_eq!(&bytes[32..40], &0x09_0000u64.to_le_bytes());
    assert_eq!(&bytes[40..44], &144u32.to_le_bytes());
    assert_eq!(&bytes[44..48], &[0u8; 4]);
    assert_eq!(&bytes[48..52], &(144u32 << 16).to_le_bytes());
    assert_eq!(&bytes[52..56], &[0u8; 4]);
    assert_eq!(&bytes[56..64], &0x1000u64.to_le_bytes());
    assert_eq!(
        &bytes[56 + 143 * 8..56 + 144 * 8],
        &(0x1000 + 143u64).to_le_bytes()
    );

    // No pages, or the wrong number of PFNs, is refused rather than truncated.
    assert!(build_fbsr_memlist(1, 2, 0, &[]).is_none());
    assert!(build_fbsr_memlist(1, 2, 4096, &[]).is_none());
    assert!(build_fbsr_memlist(1, 2, 4096, &[1, 2]).is_none());
}

#[test]
fn sr_suspend_full_order_without_force() {
    let mut rig = std_rig();
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::Success);
    assert_events_eq(&rig.events(), &expected_sr_suspend(false));
    assert!(rig.state.sr_suspended);
    assert!(rig.state.sleeping);
    assert_eq!(rig.state.sr_step, 6);
    assert_eq!(rig.state.sr_meta_bus, META_BUS);
}

#[test]
fn sr_suspend_without_metadata_returns_nomemory_and_touches_nothing() {
    let mut rig = std_rig();
    rig.state.gsp_meta = None;
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::NoMemory);
    assert_events_eq(
        &rig.events(),
        &[
            pb("NVGspControl-sr-force-unload", false),
            pu32("NVGspControl-sr-step", 1),
            pb("NVGspControl-sr-stage-failed", true),
        ],
    );
    assert!(!rig.state.sr_suspended);
}

#[test]
fn a_forced_suspend_still_needs_sr_meta_to_tear_the_wpr2_down() {
    let mut rig = std_rig();
    rig.state.gsp_meta = None;
    assert_eq!(sr_suspend(&mut rig.machine(), true), IoReturn::NoMemory);
    assert!(!rig.state.sr_suspended);

    // With a metadata address from an earlier attempt the forced path runs,
    // even though the buffers could not be staged this time. Without the WPR
    // metadata the GSP falcon is not reset, so the booter unload cannot finish.
    let mut rig = std_rig();
    rig.state.gsp_meta = None;
    rig.state.sr_meta_bus = META_BUS;
    rig.clear();
    let r = sr_suspend(&mut rig.machine(), true);
    assert_eq!(r, IoReturn::IoError);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sr-stage-failed", true)));
    assert!(events.contains(&Event::MapBar0 { ok: true }));
    assert!(events.contains(&pb("NVGspControl-sr-unload-gsp-reset", false)));
    assert!(events.contains(&pu32("NVGspControl-sr-step", 0x85)));
}

#[test]
fn stage_failure_with_a_live_meta_continues_with_the_old_buffers() {
    let mut rig = std_rig();
    // `booterUnload_.ready()` is part of the C++ early return, which leaves a
    // previous attempt's `srMeta_` address in place.
    rig.booter.unload_ready = false;
    rig.state.sr_meta_bus = META_BUS;
    let r = sr_suspend(&mut rig.machine(), true);
    // The old metadata still lets the GSP falcon reset and the booter unload
    // run, so the forced path succeeds without staging anything new.
    assert_eq!(r, IoReturn::Success);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sr-stage-failed", true)));
    // The staging properties are only written after the allocation attempt.
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::StageSrBuffers { .. }))
    );
    assert!(events.contains(&Event::MapBar0 { ok: true }));
}

#[test]
fn memlist_failure_is_fatal_without_force() {
    let mut rig = std_rig();
    rig.vram.fbsr_pages_ok = false;
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    let events = rig.events();
    assert!(events.contains(&pu32(
        "NVGspControl-sr-memlist-kr",
        IoReturn::BadArgument.raw()
    )));
    assert!(events.contains(&pb("NVGspControl-sr-memlist-forced", false)));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::UserRpc { function: 47, .. }))
    );
}

#[test]
fn fbsr_init_failure_is_fatal_without_force() {
    let mut rig = std_rig();
    rig.rpc.sr_ctrl = [0u32, 5].into_iter().collect();
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    assert!(
        rig.events()
            .contains(&pb("NVGspControl-sr-fbsr-forced", false))
    );
}

#[test]
fn unload_mailbox_timeout_is_fatal_without_force() {
    let mut rig = std_rig();
    rig.set_reg(GSP_MBOX0, 0);
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::Timeout);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sr-unload-forced", false)));
    assert!(!events.contains(&pb("NVGspControl-sleeping", false)));
    // 2000 reads and 2000 one-millisecond sleeps, then the bail-out.
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Read32 { offset, .. } if *offset == GSP_MBOX0))
            .count(),
        2000
    );
    assert!(!rig.state.sr_suspended);
    assert!(!rig.state.sleeping);
}

#[test]
fn forced_unload_continues_after_a_mailbox_timeout() {
    let mut rig = std_rig();
    rig.set_reg(GSP_MBOX0, 0);
    assert_eq!(sr_suspend(&mut rig.machine(), true), IoReturn::Success);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sr-unload-forced", true)));
    assert!(rig.state.sleeping);
    assert!(rig.state.sr_suspended);
}

#[test]
fn bar0_map_failure_is_noresources_after_the_unload_rpc() {
    let mut rig = std_rig();
    rig.mmio.bar0_present = false;
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::NoResources);
    let events = rig.events();
    assert!(events.contains(&Event::MapBar0 { ok: false }));
    assert_eq!(rig.state.sr_step, 0x85);
    assert!(!rig.state.sr_suspended);
    assert!(!rig.state.sleeping);
}

#[test]
fn second_unload_attempt_repeats_the_gsp_reset_but_not_fwsec_sb() {
    let mut rig = std_rig();
    rig.booter.sec2 = [failed_sec2(), sec2_ok_outcome()].into_iter().collect();
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::Success);

    let events = rig.events();
    let unload = events
        .iter()
        .position(|e| matches!(e, Event::MapBar0 { .. }))
        .unwrap();
    let tail = &events[unload..];
    // Prelude: one GSP reset and one FWSEC-SB.
    assert_eq!(
        tail.iter()
            .filter(|e| matches!(e, Event::GspFalconReset { .. }))
            .count(),
        2
    );
    assert_eq!(
        tail.iter()
            .filter(|e| matches!(e, Event::FwsecSb { .. }))
            .count(),
        1
    );
    assert!(tail.contains(&Event::SleepUs { us: 1000 }));
    assert!(tail.contains(&pb("NVGspControl-sr-unload-gsp-reset-retry", true)));
    assert!(tail.contains(&Event::ExecuteBooterUnload {
        ok: true,
        mailbox0: 0,
        stage: 7,
    }));
    assert!(tail.contains(&pu32("NVGspControl-sr-unload-attempts", 2)));
    assert_eq!(
        tail.iter()
            .filter(|e| matches!(e, Event::Sec2 { .. }))
            .count(),
        2
    );
    assert_eq!(rig.state.sr_step, 6);
}

#[test]
fn both_unload_attempts_failing_marks_the_step_and_refences() {
    let mut rig = std_rig();
    rig.booter.sec2 = [failed_sec2(), failed_sec2()].into_iter().collect();
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    assert_eq!(rig.state.sr_step, 0x85);
    assert!(!rig.state.sr_suspended);
    assert!(
        !rig.state.sleeping,
        "0.180.12 must not leave the RPC fence up"
    );
    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-sr-step", 0x85)));
    assert!(events.contains(&pu32("NVGspControl-sr-unload-attempts", 2)));
    assert!(events.contains(&pb("NVGspControl-sr-booter-unload-ok", false)));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::ExecuteBooterUnload { .. }))
    );
}

#[test]
fn a_nonzero_wpr2_high_word_fails_the_unload() {
    let mut rig = std_rig();
    rig.set_reg(nvgsp_reset::sr::WPR2_HI, 0x8000_0000);
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-sr-wpr2-hi-after", 0x8000_0000)));
    assert!(events.contains(&pb("NVGspControl-sr-booter-unload-ok", true)));
    assert_eq!(rig.state.sr_step, 0x85);
}

#[test]
fn nvgsp_sr_off_still_returns_success_from_the_state_machine() {
    // `srEnabledByNvram` is read by the caller (quiesce), not by srSuspend.
    let mut rig = std_rig();
    rig.nvram.sr = false;
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::Success);
    assert!(rig.state.sr_suspended);
}

#[test]
fn sr_resume_preconditions() {
    let mut rig = std_rig();
    assert_eq!(sr_resume(&mut rig.machine()), IoReturn::NotReady);
    assert!(rig.events().is_empty());

    rig.state.sr_suspended = true;
    rig.state.have_pci = false;
    assert_eq!(sr_resume(&mut rig.machine()), IoReturn::NotReady);

    rig.state.have_pci = true;
    rig.mmio.bar0_present = false;
    assert_eq!(sr_resume(&mut rig.machine()), IoReturn::NoResources);
    assert_events_eq(
        &rig.events(),
        &[Event::SetSrArgs { on: true }, Event::MapBar0 { ok: false }],
    );
}

#[test]
fn sr_resume_without_a_boot_vector_does_not_touch_the_booter() {
    let mut rig = std_rig();
    rig.state.sr_suspended = true;
    rig.booter.boot0 = None;
    let r = sr_resume(&mut rig.machine());
    assert_eq!(r, IoReturn::IoError);
    let events = rig.events();
    assert!(events.contains(&Event::ReadBoot0 { boot0: None }));
    assert!(events.contains(&Event::Sec2 {
        enabled: false,
        outcome: Sec2Outcome::default()
    }));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::ExecuteBooterLoad { .. }))
    );
    assert!(!events.iter().any(|e| matches!(e, Event::AppVersion { .. })));
    assert!(events.contains(&pb("NVGspControl-sr-load-ok", false)));
}

#[test]
fn sr_resume_falcon_os_write_failure_skips_the_riscv_poll() {
    let mut rig = std_rig();
    rig.state.sr_suspended = true;
    rig.mmio.write_ok = false;
    let r = sr_resume(&mut rig.machine());
    assert_eq!(r, IoReturn::IoError);
    let events = rig.events();
    assert!(events.contains(&Event::AppVersion { version: BOOT0 }));
    assert!(events.contains(&Event::Write32 {
        offset: nvgsp_reset::sr::FALCON_OS,
        value: BOOT0,
        ok: false,
    }));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::RiscvActive { .. }))
    );
    assert!(events.contains(&pb("NVGspControl-sr-riscv-active", false)));
}

#[test]
fn sr_resume_timeout_keeps_the_buffers_and_the_suspend() {
    let mut rig = std_rig();
    rig.state.sr_suspended = true;
    rig.gpu.default_poll = nvgsp_reset::hw::PollReport {
        phase: 10,
        init_done: false,
    };
    let r = sr_resume(&mut rig.machine());
    assert_eq!(r, IoReturn::Timeout);
    assert!(rig.state.sr_suspended);
    assert!(!rig.state.sr_buffers_ready);
    assert!(
        rig.events()
            .contains(&pb("NVGspControl-sr-init-done", false))
    );
    assert!(
        !rig.events()
            .iter()
            .any(|e| matches!(e, Event::VramAccess { write: true, .. }))
    );
}

#[test]
fn sr_cycle_runs_suspend_sleep_resume_modeset() {
    let mut rig = std_rig();
    assert_eq!(sr_cycle(&mut rig.machine()), IoReturn::Success);
    let events = rig.events();
    let first_sleep_200 = events
        .iter()
        .position(|e| *e == Event::SleepMs { ms: 200 })
        .unwrap();
    let cycle_sleep = events
        .iter()
        .position(|e| *e == Event::SleepMs { ms: 500 })
        .unwrap();
    let resume_arg = events
        .iter()
        .position(|e| *e == Event::SetSrArgs { on: true })
        .unwrap();
    let modeset = events
        .iter()
        .position(|e| matches!(e, Event::Modeset { .. }))
        .unwrap();
    assert!(first_sleep_200 < cycle_sleep);
    assert!(cycle_sleep < resume_arg);
    assert!(resume_arg < modeset);
    assert!(events.contains(&pu32("NVGspControl-sr-cycle-suspend", 0)));
    assert!(events.contains(&pu32("NVGspControl-sr-cycle-resume", 0)));
    assert!(events.contains(&pu32("NVGspControl-sr-cycle-modeset", 0)));
}

#[test]
fn sr_cycle_stops_when_the_suspend_fails() {
    let mut rig = std_rig();
    rig.state.gsp_meta = None;
    assert_eq!(sr_cycle(&mut rig.machine()), IoReturn::NoMemory);
    let events = rig.events();
    assert!(events.contains(&pu32(
        "NVGspControl-sr-cycle-suspend",
        IoReturn::NoMemory.raw()
    )));
    assert!(!events.contains(&pu32("NVGspControl-sr-cycle-resume", 0)));
}

#[test]
fn sr_step_encoding() {
    assert_eq!(SrStep::decode(1), Ok(SrStep::Staged));
    assert_eq!(SrStep::decode(6), Ok(SrStep::Complete));
    assert_eq!(SrStep::decode(0x85), Err((5, 0x85)));
    assert_eq!(SrStep::decode(0x81), Err((1, 0x81)));
    assert_eq!(SrStep::decode(0), Err((0, 0)));
    assert_eq!(SrStep::decode(0xff), Err((0x7f, 0xff)));
}

#[test]
fn the_unload_result_is_never_taken_from_a_stale_mailbox() {
    // Attempt 1 boots the booter but fails; attempt 2 never gets that far, so
    // the published mailbox must stay the one attempt 1 reported.
    let mut rig = std_rig();
    rig.booter.sec2 = [sec2_ok_outcome(), failed_sec2()].into_iter().collect();
    rig.booter.unload = [BooterOutcome {
        ok: false,
        mailbox0: 0x1234,
        stage: 5,
    }]
    .into_iter()
    .collect();
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-sr-booter-unload-mbox0", 0x1234)));
}

#[test]
fn fwsec_scratch_low_bits_decide_sb_ok() {
    // `sbOk = (res.frtsScratch & 0xffff) == 0;` (`:16763`).
    for (scratch, expected) in [
        (0u32, true),
        (0xffff, false),
        (0x1_0000, true),
        (0x8000, false),
    ] {
        let mut rig = std_rig();
        rig.booter.fwsec = FwsecOutcome {
            staged: true,
            scratch,
        };
        let _ = sr_suspend(&mut rig.machine(), false);
        assert!(
            rig.events()
                .contains(&pb("NVGspControl-sr-sb-ok", expected)),
            "scratch {scratch:#x}"
        );
    }
}

#[test]
fn fwsec_stage_failure_leaves_the_gsp_reset_but_skips_sb() {
    let mut rig = std_rig();
    rig.booter.fwsec = FwsecOutcome {
        staged: false,
        scratch: 0,
    };
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::Success);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sr-sb-ok", false)));
    assert!(events.contains(&pu32("NVGspControl-sr-sb-scratch", u32::MAX)));
}

#[test]
fn no_gsp_falcon_reset_means_no_fwsec_and_no_sec2() {
    let mut rig = std_rig();
    rig.booter.gsp_reset_ok = false;
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    let events = rig.events();
    assert!(!events.iter().any(|e| matches!(e, Event::FwsecSb { .. })));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Sec2 { enabled: false, .. }))
    );
    assert!(events.contains(&pb("NVGspControl-sr-unload-gsp-reset", false)));
    // Two attempts, both with SEC2 disabled.
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Sec2 { enabled: false, .. }))
            .count(),
        2
    );
}

#[test]
fn a_vbios_read_failure_blocks_the_gsp_reset() {
    let mut rig = std_rig();
    rig.booter.vbios.ok = false;
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    let events = rig.events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::GspFalconReset { .. }))
    );
    assert!(events.contains(&pb("NVGspControl-sr-unload-gsp-reset", false)));
}

#[test]
fn memlist_reply_result_must_be_zero_even_on_rpc_success() {
    let mut rig = std_rig();
    rig.rpc.default_user_rpc_large = RpcReply {
        status: IoReturn::Success,
        result: 1,
    };
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    assert!(
        rig.events()
            .contains(&pu32("NVGspControl-sr-memlist-result", 1))
    );
}

#[test]
fn sr_suspend_reuses_staged_buffers_without_touching_the_booter() {
    let mut rig = std_rig();
    rig.state.sr_buffers_ready = true;
    rig.state.sr_meta_bus = META_BUS;
    rig.state.sr_fbsr_bytes = 0x09_0000;
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::Success);
    let events = rig.events();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::UnloadReady { .. }))
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::StageSrBuffers { .. }))
    );
    assert!(events.contains(&pb("NVGspControl-sr-stage-failed", false)));
    assert!(events.contains(&Event::FbsrPages {
        pages: 144,
        ok: true
    }));
}

#[test]
fn sr_suspend_refuses_after_a_native615_client() {
    let mut rig = std_rig();
    rig.state.native615_attempted = true;
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::Busy);
    assert!(rig.events().is_empty(), "no srStep_ is set either");
    assert_eq!(rig.state.sr_step, 0);
}

#[test]
fn sr_resume_display_restore_failure_is_published_but_not_fatal() {
    let mut rig = std_rig();
    rig.state.sr_suspended = true;
    rig.vram.access_ok = false;
    assert_eq!(sr_resume(&mut rig.machine()), IoReturn::Success);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sr-disp-restored", false)));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::VramAccess { write: true, .. }))
            .count(),
        1,
        "the loop stops at the first failed block"
    );
    assert!(!rig.state.sr_suspended);
}

#[test]
fn sr_cycle_stops_when_the_resume_fails() {
    let mut rig = std_rig();
    rig.booter.riscv = false;
    assert_eq!(sr_cycle(&mut rig.machine()), IoReturn::IoError);
    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-sr-cycle-suspend", 0)));
    assert!(events.contains(&pu32(
        "NVGspControl-sr-cycle-resume",
        IoReturn::IoError.raw()
    )));
    assert!(!events.iter().any(|e| matches!(e, Event::Modeset { .. })));
}

#[test]
fn a_forced_fbsr_init_failure_continues_to_the_unload_rpc() {
    let mut rig = std_rig();
    rig.rpc.sr_ctrl = [0u32, 5].into_iter().collect();
    assert_eq!(sr_suspend(&mut rig.machine(), true), IoReturn::Success);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sr-fbsr-forced", true)));
    assert!(events.contains(&Event::UserRpc {
        function: 47,
        payload: vec![1, 0, 0, 0, 3, 0, 0, 0],
        status: IoReturn::Success,
        result: 0,
    }));
}
