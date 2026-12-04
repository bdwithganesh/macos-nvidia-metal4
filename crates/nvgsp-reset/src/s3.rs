//! S3 sleep/wake and the chain-state reset shared with `gpuReset()`.
//!
//! Sources, all in `NVGspControl/NVGspControl.cpp`:
//!
//! | Source | Rust |
//! |---|---|
//! | `:5982-6010` `sleepWakeHandler` | caller-side (not modelled: the ack ordering is IOKit) |
//! | `:6059-6089` `quiesceForSleep` | [`quiesce_for_sleep`] |
//! | `:6096-6198` `resumeFromSleep` | [`resume_from_sleep`] |
//! | `:6336-6439` `resetForResume` | [`reset_for_resume`] |
//! | `:6041-6057` `srEnabledByNvram` | [`crate::state::Nvram::sr_from_byte`] |
//!
//! `quiesceForSleep`'s order is load-bearing: invalidate the native runtime,
//! freeze VRAM, copy the kext-heap VRAM **while the CE channel still runs**,
//! turn the sink off, put GSP-RM into FBSR, and only then raise the `sleeping_`
//! fence. `resumeFromSleep` is a decision tree: SR resume, then the VRAM copy,
//! then a modeset; if SR did not run, an alive probe makes it a fast wake;
//! otherwise the generation moves and the deferred re-boot is queued.

use crate::machine::Machine;
use crate::sr::{sr_resume, sr_suspend};

/// `userRpc(76, ... PERF_GET_CURRENT_PSTATE)` — the self-driving probe that
/// tells a live GSP from a dead one (`:6155-6167`).
pub const ALIVE_PROBE_FUNCTION: u32 = 76;
/// `0x20802068` — `PERF_GET_CURRENT_PSTATE`.
pub const ALIVE_PROBE_COMMAND: u32 = 0x2080_2068;
/// `sizeof(control)` for the probe (`:6158`).
pub const ALIVE_PROBE_BYTES: usize = 28;
/// `constexpr UInt32 kClientHandle` (`:6155`).
pub const ALIVE_PROBE_CLIENT: u32 = 0xc0d0_0001;
/// `constexpr UInt32 kSubdevice` (`:6156`).
pub const ALIVE_PROBE_SUBDEVICE: u32 = 0xc0d0_2080;
/// `kBytes = 4` (`:6157`).
pub const ALIVE_PROBE_REPLY_BYTES: u32 = 4;

/// The four resume outcomes of `resumeFromSleep`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WakePath {
    /// `lock_` or `pci_` is gone: the entry returns without touching anything.
    NotAttached,
    /// `srResume()` succeeded and the VRAM copy went back (`:6113-6148`).
    SrResume,
    /// `srResume()` succeeded but `restoreVramLocked()` failed, so the
    /// generation moved (`:6128-6142`).
    SrResumeVramLost,
    /// No SR state: the GSP answered the probe, display back in seconds
    /// (`:6168-6179`).
    GspAlive,
    /// No SR state and no answer: generation bump plus the deferred re-boot
    /// (`:6180-6197`).
    Dead,
}

/// `quiesceForSleep()` (`:6059-6089`).
pub fn quiesce_for_sleep(m: &mut Machine<'_>) {
    if !m.state.have_lock || !m.state.have_pci {
        return;
    }
    if m.state.native615_attempted {
        // Invalidate the native runtime: no new native615 operation may run
        // once the GPU is asleep.
        m.state.native615_ready = false;
        m.state.native615_stopping = true;
        m.props.set_bool("NVGspControl-native615-ready", false);
        m.props
            .set_bool("NVGspControl-native615-sleep-invalidated", true);
    }
    let sr = m.nvram.sr;
    // Clients wait from here until wake; with SR, save the kext-heap VRAM
    // (FBSR does not cover it) while the CE channel still runs.
    m.state.vram_frozen = true;
    let saved = if sr {
        let ok = m.vram.save(true, false);
        m.state.vram_saved = ok;
        m.state.vram_saved_bytes = m.vram.saved_bytes();
        ok
    } else {
        false
    };
    m.props
        .set_u64("NVGspControl-sleep-vram-bytes", m.state.vram_saved_bytes);
    m.props.set_bool("NVGspControl-sleep-vram-saved", saved);
    m.gpu.dp_set_power(false);
    if sr {
        let r = sr_suspend(m, false);
        m.props.set_u32("NVGspControl-sr-suspend-kr", r.raw());
    }
    // The sleeping fence goes up last: every RPC/fence path fails fast from
    // here until resume completes.
    m.state.sleeping = true;
    m.props.set_bool("NVGspControl-sleeping", true);
}

/// `resumeFromSleep()` (`:6096-6198`).
pub fn resume_from_sleep(m: &mut Machine<'_>) -> WakePath {
    if !m.state.have_lock || !m.state.have_pci {
        return WakePath::NotAttached;
    }
    m.state.reset_private_diagnostic = false; // never for S3
    m.props
        .set_bool("NVGspControl-ownchannel-reset-diagnostic", false);
    if m.state.gpu_resets != 0 {
        m.props
            .set_bool("NVGspControl-ownchannel-reset-fallback", true);
        m.props.set_bool("NVGspControl-ownchannel-auto", false);
    }
    m.pcie.drop_interrupts();
    m.state.intr_armed = false;
    let rearmed = m.pcie.arm_interrupts();
    m.props.set_bool("NVGspControl-resume-rearmed", rearmed);

    if m.state.sr_suspended {
        let r = sr_resume(m);
        m.props.set_u32("NVGspControl-sr-resume-kr", r.raw());
        if r.is_success() {
            // GSP-RM restored its own VRAM (FBSR), not the user heap objects:
            // the copy taken at sleep goes back first, then the clients just
            // continue.
            let outcome = m.vram.restore(false);
            let restored = outcome.restored;
            if restored {
                // arenaActive_ = nullptr; arenaInstalled_ = false;
            } else {
                m.state.reset_private_diagnostic = false;
                m.state.gpu_resets = m.state.gpu_resets.wrapping_add(1);
                m.gpu.arena_drop_all(true);
            }
            m.vram.free_saved();
            m.state.vram_saved = false;
            m.vram.thaw();
            m.state.vram_frozen = false;
            m.props
                .set_bool("NVGspControl-resume-vram-restored", restored);
            m.props
                .set_u32("NVGspControl-gpu-reset-count", m.state.gpu_resets);
            if !restored {
                m.props
                    .set_bool("NVGspControl-ownchannel-reset-diagnostic", false);
                m.props
                    .set_bool("NVGspControl-ownchannel-reset-fallback", true);
                m.props.set_bool("NVGspControl-ownchannel-auto", false);
            }
            let code = m.gpu.modeset_head0();
            m.props.set_bool("NVGspControl-resume-fast", code == 0);
            m.props.set_u32("NVGspControl-resume-code", code);
            return if restored {
                WakePath::SrResume
            } else {
                WakePath::SrResumeVramLost
            };
        }
        // SR resume failed: fall through to the alive probe / re-boot.
        m.state.sr_suspended = false;
    }

    m.state.sleeping = false;
    m.props.set_bool("NVGspControl-sleeping", false);
    let probe = alive_probe_payload();
    let reply = m.rpc.user_rpc(ALIVE_PROBE_FUNCTION, &probe);
    let alive = reply.status.is_success();
    m.props.set_bool("NVGspControl-resume-gsp-alive", alive);
    if alive {
        // GSP stayed up: VRAM was never powered down, nothing to copy back.
        m.vram.free_saved();
        m.state.vram_saved = false;
        m.vram.thaw();
        m.state.vram_frozen = false;
        let code = m.gpu.modeset_head0();
        m.props.set_bool("NVGspControl-resume-fast", code == 0);
        m.props.set_u32("NVGspControl-resume-code", code);
        return WakePath::GspAlive;
    }
    m.props.set_bool("NVGspControl-resume-fast", false);

    // 0.124.0: cold re-boot after sleep = everything on the GPU is new, like
    // gpuReset(): bump the reset generation for pre-sleep clients.
    m.state.reset_private_diagnostic = false;
    m.state.gpu_resets = m.state.gpu_resets.wrapping_add(1);
    m.props
        .set_u32("NVGspControl-gpu-reset-count", m.state.gpu_resets);
    m.props
        .set_bool("NVGspControl-ownchannel-reset-diagnostic", false);
    m.props
        .set_bool("NVGspControl-ownchannel-reset-fallback", true);
    m.props.set_bool("NVGspControl-ownchannel-auto", false);
    // 0.127.0: waiters see the new generation.
    m.vram.free_saved();
    m.state.vram_saved = false;
    m.vram.thaw();
    m.state.vram_frozen = false;
    reset_for_resume(m);
    // 0.99.0: self-drive the re-boot (async: the PM thread must return).
    if m.state.resume_call_allocated {
        m.gpu.enter_resume_call();
    }
    WakePath::Dead
}

/// The 28-byte `PERF_GET_CURRENT_PSTATE` control the alive probe sends
/// (`:6158-6163`).
pub fn alive_probe_payload() -> [u8; ALIVE_PROBE_BYTES] {
    let mut control = [0u8; ALIVE_PROBE_BYTES];
    control[0..4].copy_from_slice(&ALIVE_PROBE_CLIENT.to_le_bytes());
    control[4..8].copy_from_slice(&ALIVE_PROBE_SUBDEVICE.to_le_bytes());
    control[8..12].copy_from_slice(&ALIVE_PROBE_COMMAND.to_le_bytes());
    control[16..20].copy_from_slice(&ALIVE_PROBE_REPLY_BYTES.to_le_bytes());
    control
}

/// `resetForResume()` (`:6336-6439`).
///
/// Mirrors `stop()`'s member list but leaves `pci_`/`lock_`/service attached and
/// keeps the NVDisplay hotplug callback for the next phase 33. The staging
/// objects survive on purpose (S3 preserves DRAM), which is what lets the
/// self-drive re-boot run without reading a file.
pub fn reset_for_resume(m: &mut Machine<'_>) {
    if !m.state.have_lock {
        return;
    }
    m.pcie.drop_interrupts();
    m.state.intr_armed = false;
    m.state.hotplug_armed = false;
    m.state.hotplug_deliver = false;
    m.state.hotplug_plug = 0;
    m.state.hotplug_unplug = 0;
    m.state.vblanks = 0;

    m.state.executed = false;
    m.state.status_sequence = 0;
    m.state.init_done = false;
    m.state.gmc_init_ready = false;
    m.state.gmc_hs_resume_deadline = 0;
    m.state.gmc_config_custom = false;
    m.state.init_result = u32::MAX;
    m.state.init_private_result = u32::MAX;
    m.state.post_init_phase = 0;
    m.state.internal_client = 0;
    m.state.internal_device = 0;
    m.state.internal_subdevice = 0;
    m.state.channel_cid = 0;
    m.state.channel_tsg_handle = 0;
    m.state.tsg_hw_id = 0;
    m.state.gr3d_ok = false;
    m.state.gr_self_test_ok = false;
    m.state.last_gr_owner = false;
    m.state.rc_events = 0;
    m.state.mmu_fault_events = 0;
    m.state.other_events = 0;
    m.state.bar1_finished = false;
    m.state.bar1_live = false;
    m.state.gr_persistent = false;
    m.state.pdb_address = 0;
    m.state.vram_va_tables = 0;
    m.state.scratch_offset = 0;
    m.state.wnd_owns_screen = false;
    m.state.wnd_put = 0;
    m.state.flips = 0;
    m.state.fb_huge_installed = 0;
    m.state.gr_rung = false;
    m.state.gr_polls = 0;
    m.state.channel_backing_complete = false;
    m.state.channel_alloc_ok = false;
    m.state.gpfifo_pte_installed = false;
    m.state.gpfifo_pte_restored = false;
    m.state.host_pte_mapped = false;
    m.state.host_pte_validated = false;
    m.state.host_pte_restored = false;
    m.state.pte_map_invalidate_ok = false;
    m.state.pte_restore_invalidate_ok = false;
    m.state.cursor_ready = false;
    m.state.cursor_buf = 0;
    m.state.cursor_base = 0;
    m.state.disp_inst_offset = 0;
    // NOTE: init_/booter_/gsp_ are intentionally NOT reset, and neither are
    // fbFreeBase_/fbFreeLimit_ (0.178.35: clearing the window made the reset
    // chain skip the ctx carve).

    m.gpu.arena_drop_all(true);
    m.gpu.video_drop();
    m.gpu.client_channels_drop();
    if !m.state.reset_vram_saved {
        m.vram.free_saved();
        m.state.vram_saved = false;
    }
    m.vram.thaw();
    m.state.vram_frozen = false;
    m.props.set_bool("NVGspControl-resumed", true);
}

/// Every member `resetForResume` clears, in source order (`:6338-6434`).
///
/// The list is data, not behaviour: [`reset_for_resume`] mutates the subset
/// [`crate::state::State`] models, and this array is the complete audit list so
/// a reviewer can diff it against the C++ block.
pub const RESET_FOR_RESUME_DROPS: &[&str] = &[
    "irq_/wl_ (released)",
    "intrArmed_",
    "hotplugArmed_",
    "hotplugDeliver_",
    "hotplugPlug_",
    "hotplugUnplug_",
    "vblanks_",
    "executed_",
    "statusSequence_",
    "initDone_",
    "gmcInitReady_",
    "gmcHsResumeDeadline_",
    "gmcConfig_",
    "initResult_",
    "initPrivateResult_",
    "postInitPhase_",
    "internalClient_",
    "internalDevice_",
    "internalSubdevice_",
    "virtualOffset_",
    "localMemoryOffset_",
    "pte4KAddress_",
    "originalPte_",
    "gpfifoBackingOffset_",
    "userdBackingOffset_",
    "instanceBackingOffset_",
    "methodBackingOffset_",
    "gpfifoBackingSize_",
    "userdBackingSize_",
    "instanceBackingSize_",
    "methodBackingSize_",
    "methodBufferBytes_",
    "errBackingOffset_",
    "errBackingSize_",
    "channelGpFifoVa_",
    "channelCid_",
    "channelTsgHandle_",
    "tsgHwId_",
    "ceSizeStallPolls_",
    "stallStartAbs_",
    "kickToken_",
    "kickPolls_",
    "kickTimeOk_",
    "kickRung_",
    "pbRung_",
    "pbPolls_",
    "ctxBackingOffset_",
    "ctxPtesInstalled_",
    "pd0Address_",
    "ctxHugeInstalled_",
    "gr3dOk_",
    "lastGrOwner_",
    "rcEvents_",
    "mmuFaultEvents_",
    "otherEvents_",
    "bar1Finished_",
    "bar1Live_",
    "grPersistent_",
    "grSelfTestOk_",
    "subPbOff_",
    "subSeq_",
    "scratchOffset_",
    "scratchHuge_",
    "pdbAddress_",
    "vramVaTables_",
    "arenaCtx_ (via arenaDropAllLocked(true))",
    "scratchTry_",
    "scratchRetry_",
    "ceChunk_",
    "ceMapped_",
    "ceStarted_",
    "cePersistent_",
    "ceToken_",
    "cePbOff_",
    "ceSeq_",
    "ceOutstanding_",
    "ceUserdOffset_",
    "ceInstOffset_",
    "ceMthdOffset_",
    "video_ (via videoDropLocked)",
    "cchan_ (via clientChannelsDropLocked)",
    "vramSaved_ (unless resetVramSaved_)",
    "wndOwnsScreen_",
    "wndPut_",
    "flips_",
    "fbHugeInstalled_",
    "grRung_",
    "grPolls_",
    "channelBackingComplete_",
    "channelAllocOk_",
    "gpfifoPteInstalled_",
    "gpfifoPteRestored_",
    "dmaMapCompleted_",
    "bar2MapUnsupported_",
    "praminPteReadOk_",
    "hostPteMapped_",
    "hostPteValidated_",
    "hostPteRestored_",
    "pteMapInvalidateOk_",
    "pteRestoreInvalidateOk_",
    "gopSurfaceHashPre_",
    "gopSurfaceHashPreOk_",
    "gopSurfaceBytesPre_",
    "gopSurfaceHashMid_",
    "gopSurfaceHashMidOk_",
    "bisectPoll_",
    "auxStep_",
    "auxRetry_",
    "auxLastStatus_",
    "auxLastReply_",
    "auxOk_",
    "dpmsCalls_",
    "corePut_",
    "coreInitWords_",
    "cursorReady_",
    "cursorBuf_",
    "cursorControl_",
    "cursorBase_",
    "dispInstOffset_",
];

/// Every member `resetForResume` deliberately leaves alone.
pub const RESET_FOR_RESUME_KEEPS: &[&str] =
    &["init_", "booter_", "gsp_", "fbFreeBase_", "fbFreeLimit_"];
