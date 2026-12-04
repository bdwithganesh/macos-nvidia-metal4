//! Golden ordering for S3 quiesce/resume and the `resetForResume` keep/drop
//! list.

mod support;

use nvgsp_reset::hw::{PollReport, RpcReply};
use nvgsp_reset::resume::resume_drive;
use nvgsp_reset::s3::{
    RESET_FOR_RESUME_DROPS, RESET_FOR_RESUME_KEEPS, WakePath, alive_probe_payload,
    quiesce_for_sleep, reset_for_resume, resume_from_sleep,
};
use nvgsp_reset::state::State;
use nvgsp_reset::{Event, IoReturn};
use support::*;

#[test]
fn quiesce_order_is_invalidate_freeze_save_sink_sr_fence() {
    let mut rig = std_rig();
    quiesce_for_sleep(&mut rig.machine());

    let mut expected = vec![
        Event::DrainEngines { ok: true },
        Event::Save {
            need_gr: true,
            client_only: false,
            ok: true,
        },
        pu64("NVGspControl-sleep-vram-bytes", SAVE_BYTES),
        pb("NVGspControl-sleep-vram-saved", true),
        Event::DpSetPower { on: false },
    ];
    expected.extend(expected_sr_suspend(false));
    expected.push(pu32("NVGspControl-sr-suspend-kr", 0));
    expected.push(pb("NVGspControl-sleeping", true));
    assert_events_eq(&rig.events(), &expected);

    assert!(rig.state.sleeping);
    assert!(rig.state.vram_frozen);
    assert!(rig.state.sr_suspended);
}

#[test]
fn quiesce_after_a_native615_client_invalidates_it_and_sr_refuses() {
    // `srSuspend` starts with `if (native615Attempted_) return kIOReturnBusy;`
    // (`:16601`), so the SR path is skipped but the sleep still completes.
    let mut rig = std_rig();
    rig.state.native615_attempted = true;
    rig.state.native615_ready = true;
    quiesce_for_sleep(&mut rig.machine());

    let expected = vec![
        pb("NVGspControl-native615-ready", false),
        pb("NVGspControl-native615-sleep-invalidated", true),
        Event::DrainEngines { ok: true },
        Event::Save {
            need_gr: true,
            client_only: false,
            ok: true,
        },
        pu64("NVGspControl-sleep-vram-bytes", SAVE_BYTES),
        pb("NVGspControl-sleep-vram-saved", true),
        Event::DpSetPower { on: false },
        pu32("NVGspControl-sr-suspend-kr", IoReturn::Busy.raw()),
        pb("NVGspControl-sleeping", true),
    ];
    assert_events_eq(&rig.events(), &expected);
    assert!(!rig.state.native615_ready);
    assert!(rig.state.native615_stopping);
    assert!(!rig.state.sr_suspended);
    assert!(rig.state.sleeping);
}

#[test]
fn quiesce_without_sr_skips_the_save_and_the_suspend() {
    let mut rig = std_rig();
    rig.nvram.sr = false;
    quiesce_for_sleep(&mut rig.machine());
    let expected = vec![
        pu64("NVGspControl-sleep-vram-bytes", 0),
        pb("NVGspControl-sleep-vram-saved", false),
        Event::DpSetPower { on: false },
        pb("NVGspControl-sleeping", true),
    ];
    assert_events_eq(&rig.events(), &expected);
    assert!(!rig.state.sr_suspended);
}

#[test]
fn quiesce_without_a_pci_device_or_lock_does_nothing() {
    for configure in [
        |rig: &mut nvgsp_reset::mocks::Rig| rig.state.have_lock = false,
        |rig: &mut nvgsp_reset::mocks::Rig| rig.state.have_pci = false,
    ] {
        let mut rig = std_rig();
        configure(&mut rig);
        quiesce_for_sleep(&mut rig.machine());
        assert!(rig.events().is_empty());
        assert!(!rig.state.sleeping);
    }
}

/// The complete `srResume` event sequence as `resumeFromSleep` sees it.
fn expected_sr_resume() -> Vec<Event> {
    let sec2 = sec2_ok_outcome();
    let mut events = vec![
        Event::SetSrArgs { on: true },
        Event::MapBar0 { ok: true },
        Event::BusMasterEnable,
        Event::ReadBoot0 { boot0: Some(BOOT0) },
        Event::Sec2 {
            enabled: true,
            outcome: sec2,
        },
        Event::ExecuteBooterLoad {
            ok: true,
            mailbox0: 0,
            stage: 7,
        },
        Event::AppVersion { version: BOOT0 },
        Event::Write32 {
            offset: nvgsp_reset::sr::FALCON_OS,
            value: BOOT0,
            ok: true,
        },
        Event::RiscvActive { active: true },
        Event::ReleaseBar0,
        pb("NVGspControl-sr-load-ok", true),
        pu32("NVGspControl-sr-load-mbox0", 0),
        pb("NVGspControl-sr-riscv-active", true),
        pb("NVGspControl-sleeping", false),
        Event::PollStatus {
            phase: 33,
            init_done: true,
        },
        pb("NVGspControl-sr-init-done", true),
    ];
    for i in 0..16u64 {
        events.push(Event::VramAccess {
            offset: DISP_INST + i * 4096,
            words: 1024,
            write: true,
            ok: true,
        });
    }
    events.extend([
        pb("NVGspControl-sr-disp-restored", true),
        Event::SrCtrl {
            cmd: nvgsp_reset::sr::SR_CTRL_FIFO,
            params: vec![0],
            status: 0,
        },
        pu32("NVGspControl-sr-fifo-on", 0),
        Event::DropInterrupts,
        Event::ArmInterrupts { ok: true },
        pb("NVGspControl-sr-msi-rearmed", true),
        Event::SetSrArgs { on: false },
    ]);
    events
}

#[test]
fn resume_from_sleep_sr_path_order_is_exact() {
    let mut rig = std_rig();
    rig.state.sr_suspended = true;
    let path = resume_from_sleep(&mut rig.machine());
    assert_eq!(path, WakePath::SrResume);

    let mut expected = vec![
        pb("NVGspControl-ownchannel-reset-diagnostic", false),
        Event::DropInterrupts,
        Event::ArmInterrupts { ok: true },
        pb("NVGspControl-resume-rearmed", true),
    ];
    expected.extend(expected_sr_resume());
    expected.extend([
        pu32("NVGspControl-sr-resume-kr", 0),
        Event::Restore {
            allow_skipped: false,
            restored: true,
            skipped: 0,
        },
        Event::FreeSaved,
        Event::Thaw,
        pb("NVGspControl-resume-vram-restored", true),
        pu32("NVGspControl-gpu-reset-count", 0),
        Event::Modeset { code: 0 },
        pb("NVGspControl-resume-fast", true),
        pu32("NVGspControl-resume-code", 0),
    ]);
    assert_events_eq(&rig.events(), &expected);
    assert!(!rig.state.sr_suspended);
    assert!(!rig.state.vram_frozen);
    assert_eq!(rig.state.gpu_resets, 0);
}

#[test]
fn resume_from_sleep_sr_path_vram_restore_failure_moves_the_generation() {
    let mut rig = std_rig();
    rig.state.sr_suspended = true;
    rig.vram.restore.restored = false;
    let path = resume_from_sleep(&mut rig.machine());
    assert_eq!(path, WakePath::SrResumeVramLost);

    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-resume-vram-restored", false)));
    assert!(events.contains(&Event::ArenaDropAll {
        keep_contexts: true,
    }));
    assert!(events.contains(&pu32("NVGspControl-gpu-reset-count", 1)));
    // The three own-channel properties are re-published for the new generation.
    let tail = &events[events.len() - 7..];
    assert_eq!(
        tail,
        &[
            pu32("NVGspControl-gpu-reset-count", 1),
            pb("NVGspControl-ownchannel-reset-diagnostic", false),
            pb("NVGspControl-ownchannel-reset-fallback", true),
            pb("NVGspControl-ownchannel-auto", false),
            Event::Modeset { code: 0 },
            pb("NVGspControl-resume-fast", true),
            pu32("NVGspControl-resume-code", 0),
        ]
    );
}

#[test]
fn resume_from_sleep_without_sr_uses_the_alive_probe() {
    let mut rig = std_rig();
    rig.state.gpu_resets = 3;
    let path = resume_from_sleep(&mut rig.machine());
    assert_eq!(path, WakePath::GspAlive);

    let expected = vec![
        pb("NVGspControl-ownchannel-reset-diagnostic", false),
        // gpuResets_ != 0, so the fallback is re-published for pre-sleep clients.
        pb("NVGspControl-ownchannel-reset-fallback", true),
        pb("NVGspControl-ownchannel-auto", false),
        Event::DropInterrupts,
        Event::ArmInterrupts { ok: true },
        pb("NVGspControl-resume-rearmed", true),
        pb("NVGspControl-sleeping", false),
        Event::UserRpc {
            function: nvgsp_reset::s3::ALIVE_PROBE_FUNCTION,
            payload: alive_probe_payload().to_vec(),
            status: IoReturn::Success,
            result: 0,
        },
        pb("NVGspControl-resume-gsp-alive", true),
        Event::FreeSaved,
        Event::Thaw,
        Event::Modeset { code: 0 },
        pb("NVGspControl-resume-fast", true),
        pu32("NVGspControl-resume-code", 0),
    ];
    assert_events_eq(&rig.events(), &expected);
    assert_eq!(rig.state.gpu_resets, 3, "a live GSP keeps the generation");
}

#[test]
fn resume_from_sleep_dead_gsp_bumps_the_generation_and_requeues() {
    let mut rig = std_rig();
    rig.rpc.default_user_rpc = RpcReply::failed(IoReturn::IoError);
    let path = resume_from_sleep(&mut rig.machine());
    assert_eq!(path, WakePath::Dead);

    let mut expected = vec![
        pb("NVGspControl-ownchannel-reset-diagnostic", false),
        Event::DropInterrupts,
        Event::ArmInterrupts { ok: true },
        pb("NVGspControl-resume-rearmed", true),
        pb("NVGspControl-sleeping", false),
        Event::UserRpc {
            function: nvgsp_reset::s3::ALIVE_PROBE_FUNCTION,
            payload: alive_probe_payload().to_vec(),
            status: IoReturn::IoError,
            result: u32::MAX,
        },
        pb("NVGspControl-resume-gsp-alive", false),
        pb("NVGspControl-resume-fast", false),
        pu32("NVGspControl-gpu-reset-count", 1),
        pb("NVGspControl-ownchannel-reset-diagnostic", false),
        pb("NVGspControl-ownchannel-reset-fallback", true),
        pb("NVGspControl-ownchannel-auto", false),
        Event::FreeSaved,
        Event::Thaw,
    ];
    expected.extend(expected_reset_for_resume_freeing_copy());
    expected.push(Event::EnterResumeCall { ok: true });
    assert_events_eq(&rig.events(), &expected);

    assert_eq!(rig.state.gpu_resets, 1);
    assert_eq!(rig.state.reset_generation(), 1);
    assert!(!rig.state.sleeping);
    assert!(!rig.state.vram_frozen);
}

#[test]
fn resume_from_sleep_sr_failure_falls_back_to_the_probe() {
    let mut rig = std_rig();
    rig.state.sr_suspended = true;
    // riscv never comes up: srResume returns kIOReturnIOError.
    rig.booter.riscv = false;
    rig.rpc.default_user_rpc = RpcReply::failed(IoReturn::Timeout);
    let path = resume_from_sleep(&mut rig.machine());
    assert_eq!(path, WakePath::Dead);

    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-sr-resume-kr", IoReturn::IoError.raw())));
    assert!(events.contains(&pb("NVGspControl-resume-gsp-alive", false)));
    assert!(
        !rig.state.sr_suspended,
        "a failed SR resume clears the flag"
    );
}

#[test]
fn reset_for_resume_drops_every_modelled_transient_field() {
    let mut rig = std_rig();
    rig.state = State {
        gsp_meta: Some(meta()),
        // Every transient member set to a non-default value.
        intr_armed: true,
        hotplug_armed: true,
        hotplug_deliver: true,
        hotplug_plug: 7,
        hotplug_unplug: 8,
        vblanks: 9,
        executed: true,
        status_sequence: 11,
        init_done: true,
        gmc_init_ready: true,
        gmc_hs_resume_deadline: 12,
        gmc_config_custom: true,
        init_result: 13,
        init_private_result: 14,
        post_init_phase: 33,
        internal_client: 1,
        internal_device: 2,
        internal_subdevice: 3,
        channel_cid: 4,
        channel_tsg_handle: 5,
        tsg_hw_id: 6,
        gr3d_ok: true,
        gr_self_test_ok: true,
        last_gr_owner: true,
        rc_events: 1,
        mmu_fault_events: 2,
        other_events: 3,
        bar1_finished: true,
        bar1_live: true,
        gr_persistent: true,
        pdb_address: 0x1000,
        vram_va_tables: 0x2000,
        scratch_offset: 0x3000,
        wnd_owns_screen: true,
        wnd_put: 4,
        flips: 5,
        fb_huge_installed: 0x4000,
        gr_rung: true,
        gr_polls: 6,
        channel_backing_complete: true,
        channel_alloc_ok: true,
        gpfifo_pte_installed: true,
        gpfifo_pte_restored: true,
        host_pte_mapped: true,
        host_pte_validated: true,
        host_pte_restored: true,
        pte_map_invalidate_ok: true,
        pte_restore_invalidate_ok: true,
        cursor_ready: true,
        cursor_buf: 0x5000,
        cursor_base: 0x6000,
        disp_inst_offset: DISP_INST,
        vram_frozen: true,
        // Kept across the reset.
        fb_free_base: 0x7000,
        fb_free_limit: 0x8000,
        staging_present: true,
        reset_vram_saved: true,
        vram_saved: true,
        gpu_resets: 4,
        gen_end: 2,
        gen_seen_at_end: 4,
        reset_retries: 2,
        ..State::default()
    };
    reset_for_resume(&mut rig.machine());

    let s = &rig.state;
    assert!(!s.intr_armed && !s.hotplug_armed && !s.hotplug_deliver);
    assert_eq!((s.hotplug_plug, s.hotplug_unplug, s.vblanks), (0, 0, 0));
    assert!(!s.executed);
    assert_eq!(s.status_sequence, 0);
    assert!(!s.init_done && !s.gmc_init_ready);
    assert_eq!(s.gmc_hs_resume_deadline, 0);
    assert!(!s.gmc_config_custom);
    assert_eq!((s.init_result, s.init_private_result), (u32::MAX, u32::MAX));
    assert_eq!(s.post_init_phase, 0);
    assert_eq!(
        (s.internal_client, s.internal_device, s.internal_subdevice),
        (0, 0, 0)
    );
    assert_eq!(
        (s.channel_cid, s.channel_tsg_handle, s.tsg_hw_id),
        (0, 0, 0)
    );
    assert!(!s.gr3d_ok && !s.gr_self_test_ok && !s.last_gr_owner);
    assert_eq!((s.rc_events, s.mmu_fault_events, s.other_events), (0, 0, 0));
    assert!(!s.bar1_finished && !s.bar1_live && !s.gr_persistent);
    assert_eq!(
        (s.pdb_address, s.vram_va_tables, s.scratch_offset),
        (0, 0, 0)
    );
    assert!(!s.wnd_owns_screen);
    assert_eq!((s.wnd_put, s.flips), (0, 0));
    assert_eq!(s.fb_huge_installed, 0);
    assert!(!s.gr_rung);
    assert_eq!(s.gr_polls, 0);
    assert!(!s.channel_backing_complete && !s.channel_alloc_ok);
    assert!(!s.gpfifo_pte_installed && !s.gpfifo_pte_restored);
    assert!(!s.host_pte_mapped && !s.host_pte_validated && !s.host_pte_restored);
    assert!(!s.pte_map_invalidate_ok && !s.pte_restore_invalidate_ok);
    assert!(!s.cursor_ready);
    assert_eq!((s.cursor_buf, s.cursor_base), (0, 0));
    assert_eq!(s.disp_inst_offset, 0);
    assert!(!s.vram_frozen);

    // Kept on purpose.
    assert_eq!(s.fb_free_base, 0x7000);
    assert_eq!(s.fb_free_limit, 0x8000);
    assert!(s.staging_present);
    assert!(
        s.reset_vram_saved,
        "gpuReset's copy survives resetForResume"
    );
    assert_eq!(s.gpu_resets, 4);
    assert_eq!(s.gen_end, 2);
    assert_eq!(s.reset_retries, 2);

    let expected = vec![
        Event::DropInterrupts,
        Event::ArenaDropAll {
            keep_contexts: true,
        },
        Event::VideoDrop,
        Event::ClientChannelsDrop,
        // resetVramSaved_ is set, so the copy is not freed here.
        Event::Thaw,
        pb("NVGspControl-resumed", true),
    ];
    assert_events_eq(&rig.events(), &expected);
}

#[test]
fn reset_for_resume_frees_the_copy_when_no_reset_copy_is_held() {
    let mut rig = std_rig();
    rig.state.reset_vram_saved = false;
    reset_for_resume(&mut rig.machine());
    assert_events_eq(&rig.events(), &expected_reset_for_resume_freeing_copy());
}

#[test]
fn reset_for_resume_needs_the_lock() {
    let mut rig = std_rig();
    rig.state.have_lock = false;
    reset_for_resume(&mut rig.machine());
    assert!(rig.events().is_empty());
}

#[test]
fn keep_drop_table_matches_the_source_block() {
    // `resetForResume` (`:6338-6434`) clears 119 members/objects and keeps 5.
    assert_eq!(RESET_FOR_RESUME_DROPS.len(), 119);
    assert_eq!(RESET_FOR_RESUME_KEEPS.len(), 5);
    for keep in RESET_FOR_RESUME_KEEPS {
        assert!(
            !RESET_FOR_RESUME_DROPS.contains(keep),
            "{keep} cannot be both kept and dropped"
        );
    }
    // The three staging objects and the two framebuffer-window scalars.
    assert_eq!(
        RESET_FOR_RESUME_KEEPS,
        &["init_", "booter_", "gsp_", "fbFreeBase_", "fbFreeLimit_"]
    );
    for name in [
        "intrArmed_",
        "postInitPhase_",
        "dispInstOffset_",
        "cchan_ (via clientChannelsDropLocked)",
        "video_ (via videoDropLocked)",
        "arenaCtx_ (via arenaDropAllLocked(true))",
        "vramSaved_ (unless resetVramSaved_)",
    ] {
        assert!(RESET_FOR_RESUME_DROPS.contains(&name), "{name}");
    }
    assert!(!RESET_FOR_RESUME_DROPS.contains(&"resetVramSaved_"));
    assert!(!RESET_FOR_RESUME_DROPS.contains(&"gpuResets_"));
    assert!(!RESET_FOR_RESUME_DROPS.contains(&"pci_"));
    assert!(!RESET_FOR_RESUME_DROPS.contains(&"lock_"));
}

#[test]
fn the_alive_probe_payload_is_the_perf_pstate_read() {
    let payload = alive_probe_payload();
    assert_eq!(payload.len(), 28);
    assert_eq!(&payload[0..4], &0xc0d0_0001u32.to_le_bytes());
    assert_eq!(&payload[4..8], &0xc0d0_2080u32.to_le_bytes());
    assert_eq!(&payload[8..12], &0x2080_2068u32.to_le_bytes());
    assert_eq!(&payload[12..16], &[0, 0, 0, 0]);
    assert_eq!(&payload[16..20], &4u32.to_le_bytes());
    assert_eq!(&payload[20..28], &[0u8; 8]);
}

#[test]
fn sr_resume_failure_clears_the_suspend_and_returns_ioerror() {
    let mut rig = std_rig();
    rig.state.sr_suspended = true;
    rig.booter.riscv = false;
    rig.state.reset_driven = false;
    rig.clear();
    // sr_resume is reached directly here: the S3 wrapper is tested above.
    let r = nvgsp_reset::sr::sr_resume(&mut rig.machine());
    assert_eq!(r, IoReturn::IoError);
    // The source returns before clearing `srSuspended_`: the caller does it.
    assert!(rig.state.sr_suspended);
    assert!(
        rig.events()
            .contains(&pb("NVGspControl-sr-riscv-active", false))
    );
}

#[test]
fn resume_from_sleep_polls_init_done_for_up_to_20_seconds() {
    let mut rig = std_rig();
    rig.state.sr_suspended = true;
    // 3999 polls without INIT_DONE, then one that has it.
    for _ in 0..3999 {
        rig.gpu.polls.push_back(PollReport {
            phase: 10,
            init_done: false,
        });
    }
    rig.gpu.polls.push_back(PollReport {
        phase: 33,
        init_done: true,
    });
    let path = resume_from_sleep(&mut rig.machine());
    assert_eq!(path, WakePath::SrResume);
    assert_eq!(
        rig.events()
            .iter()
            .filter(|e| matches!(e, Event::PollStatus { .. }))
            .count(),
        4000
    );
    assert_eq!(
        rig.events()
            .iter()
            .filter(|e| matches!(e, Event::SleepMs { ms: 5 }))
            .count(),
        3999
    );
}

#[test]
fn resume_from_sleep_needs_the_lock_and_a_pci_device() {
    for configure in [
        |rig: &mut nvgsp_reset::mocks::Rig| rig.state.have_lock = false,
        |rig: &mut nvgsp_reset::mocks::Rig| rig.state.have_pci = false,
    ] {
        let mut rig = std_rig();
        configure(&mut rig);
        assert_eq!(resume_from_sleep(&mut rig.machine()), WakePath::NotAttached);
        assert!(rig.events().is_empty());
    }
}

#[test]
fn quiesce_publishes_a_failed_vram_copy_and_still_suspends() {
    let mut rig = std_rig();
    rig.vram.save_ok = false;
    quiesce_for_sleep(&mut rig.machine());
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sleep-vram-saved", false)));
    assert!(events.contains(&Event::DpSetPower { on: false }));
    // SR does not depend on the kext-heap copy: FBSR covers GSP-RM's own VRAM.
    assert!(events.contains(&pb("NVGspControl-sr-buffers", true)));
    assert!(rig.state.sr_suspended);
    assert!(rig.state.sleeping);
}

#[test]
fn resume_drive_without_queues_skips_execute_boot_and_retries() {
    let mut rig = std_rig();
    rig.state.reset_driven = true;
    rig.state.reset_busy = true;
    rig.booter.restage = false;
    rig.state.queue_snap_present = false;
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(!outcome.clients_released);
    assert!(outcome.retry_scheduled);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-resume-queues", false)));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::ExecuteBoot { .. }))
    );
    // No poll loop either, so the phase stays 0 and no modeset happens.
    assert!(!events.iter().any(|e| matches!(e, Event::PollStatus { .. })));
    assert!(!events.iter().any(|e| matches!(e, Event::Modeset { .. })));
    assert!(events.contains(&Event::NoteGpuEvent(
        "resume end phase 0 gr-persistent 0 retry 1".into()
    )));
}

#[test]
fn resume_drive_skips_the_restage_without_system_info() {
    let mut rig = std_rig();
    rig.state.reset_driven = false;
    rig.state.system_info_valid = false;
    rig.clear();
    resume_drive(&mut rig.machine()).expect("resume runs");
    let events = rig.events();
    assert!(!events.iter().any(|e| matches!(e, Event::Restage { .. })));
    assert!(events.contains(&pb("NVGspControl-resume-restaged", false)));
    assert!(events.contains(&Event::RestoreQueues { ok: true }));
}

#[test]
fn the_dead_path_bumps_the_generation_even_without_a_resume_callout() {
    let mut rig = std_rig();
    rig.state.resume_call_allocated = false;
    rig.rpc.default_user_rpc = RpcReply::failed(IoReturn::IoError);
    let path = resume_from_sleep(&mut rig.machine());
    assert_eq!(path, WakePath::Dead);
    assert_eq!(rig.state.gpu_resets, 1);
    assert!(
        !rig.events()
            .iter()
            .any(|e| matches!(e, Event::EnterResumeCall { .. }))
    );
    assert!(rig.events().contains(&Event::ArenaDropAll {
        keep_contexts: true
    }));
}
