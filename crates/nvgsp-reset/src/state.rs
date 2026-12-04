//! The driver state the ported sequences read and write.
//!
//! Only members that the reset/S3/FBSR paths actually consult are modelled.
//! `resetForResume`'s complete keep/drop list lives in [`crate::s3`] as data
//! (`RESET_FOR_RESUME_DROPS` / `RESET_FOR_RESUME_KEEPS`); the transient members
//! here are the ones a later sequence reads back.

use nvgsp_fw::WprMeta;

/// NVRAM (`/options` DT properties) switches, read at the same points the C++
/// reads them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Nvram {
    /// `nvgsp-autoreset` — only the exact value `1` enables it
    /// (`:17478-17490`). Default off.
    pub autoreset: bool,
    /// `nvgsp-sr` — default on; `0`, `off`, an empty value or a leading NUL
    /// disables it (`:6041-6057`).
    pub sr: bool,
    /// `nvgsp-flr` first byte: `b'1'` = FLR only, `b'2'` = parent-bus reset only
    /// (`:723-739`).
    pub flr_mode_byte: u8,
    /// `nvgsp-postreset-private` — only `1`; read only for the first global
    /// reset (`:3098-3110`, `:17407`).
    pub postreset_private: bool,
    /// `nvgsp-ownchannel` — only `1` (`:3117-3138`).
    pub ownchannel: bool,
}

impl Default for Nvram {
    fn default() -> Self {
        // Every switch at its C++ default: SR on, everything else off.
        Nvram {
            autoreset: false,
            sr: true,
            flr_mode_byte: 0,
            postreset_private: false,
            ownchannel: false,
        }
    }
}

impl Nvram {
    /// `srEnabledByNvram` (`:6041-6057`) applied to a raw first byte, so the
    /// parsing rule itself is testable.
    pub fn sr_from_byte(byte: Option<u8>) -> bool {
        match byte {
            None => true,
            Some(c) => !(c == b'0' || c == b'o' || c == 0),
        }
    }

    /// `autoResetEnabledByNvram` (`:17478-17490`): data length >= 1 and first
    /// byte `'1'`, or the string `"1"`.
    pub fn autoreset_from_byte(byte: Option<u8>) -> bool {
        matches!(byte, Some(b'1'))
    }
}

/// The reset/S3 state that survives across calls.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct State {
    // --- object presence. The C++ returns early when these are null.
    /// `lock_ != nullptr`.
    pub have_lock: bool,
    /// `pci_ != nullptr`.
    pub have_pci: bool,
    /// `resumeCall_ != nullptr` (`thread_call_allocate` succeeded).
    pub resume_call_allocated: bool,
    /// `autoResetCall_ != nullptr`.
    pub auto_reset_call_allocated: bool,
    /// `systemInfoValid_` (needed for `init_.restage`).
    pub system_info_valid: bool,
    /// `queueSnap_ != nullptr` (the 516 KiB post-stage snapshot).
    pub queue_snap_present: bool,
    /// `staged_` — the parsed firmware/package is present.
    pub staging_present: bool,

    // --- the reset gate. `resetGeneration()` is `gpuResets_ + genEnd_`.
    /// `gpuResets_`.
    pub gpu_resets: u32,
    /// `genEnd_` — the second generation step at the end of a reset
    /// (`:6301-6306`).
    pub gen_end: u32,
    /// `genSeenAtEnd_`.
    pub gen_seen_at_end: u32,
    /// `resetBusy_` — a reset is running until its resume (retries included).
    pub reset_busy: bool,
    /// `resumeActive_`.
    pub resume_active: bool,
    /// `resumeAbort_`.
    pub resume_abort: bool,
    /// `native615Attempted_` — a Metal client has used the GPU this epoch.
    pub native615_attempted: bool,
    /// `diagnosticVramSlots_`.
    pub diagnostic_vram_slots: u32,
    /// `resetPrivateDiagnostic_`.
    pub reset_private_diagnostic: bool,
    /// `native615Ready_`.
    pub native615_ready: bool,
    /// `native615Stopping_`.
    pub native615_stopping: bool,
    /// `ownChannelAuto()`'s cached `static int on` (`:3117-3132`): `None`
    /// before the first call.
    pub ownchannel_auto: Option<bool>,

    // --- VRAM copies
    /// `resetVramSaved_` — `gpuReset` took the client-object copy.
    pub reset_vram_saved: bool,
    /// `vramSaved_` — a copy exists (S3 or reset).
    pub vram_saved: bool,
    /// `vramSavedBytes_`.
    pub vram_saved_bytes: u64,
    /// `unloadFailures_`.
    pub unload_failures: u32,

    // --- SR / S3
    /// `srSuspended_` — GSP-RM is down and its VRAM is in `fbsrBuf_`.
    pub sr_suspended: bool,
    /// `srBuffersReady_`.
    pub sr_buffers_ready: bool,
    /// `srStep_` (1..6, high bit set on an executeUnload failure).
    pub sr_step: u32,
    /// `fbsrBuf_.size()` — the FBSR copy size the memory list is built from.
    pub sr_fbsr_bytes: u64,
    /// `srMeta_.busAddress()` — 0 when the metadata buffer is absent.
    pub sr_meta_bus: u64,
    /// `sleeping_` — every RPC/fence path fails fast.
    pub sleeping: bool,
    /// `vramFrozen_` — memory/submit callers wait.
    pub vram_frozen: bool,
    /// `internalClient_`.
    pub internal_client: u32,
    /// `internalDevice_`.
    pub internal_device: u32,
    /// `internalSubdevice_`.
    pub internal_subdevice: u32,
    /// `dispInstOffset_` — where `srStageBuffers` refuses to run without.
    pub disp_inst_offset: u64,
    /// `gsp_.metadata()`.
    pub gsp_meta: Option<WprMeta>,

    // --- reset drive / retry policy
    /// `resetDriven_` — the resume in flight came from `gpuReset`.
    pub reset_driven: bool,
    /// `resetRetries_` — resets that came back without a GR channel.
    pub reset_retries: u32,
    /// `grPersistent_`.
    pub gr_persistent: bool,
    /// `gr-hung` property state.
    pub gr_hung: bool,
    /// `ce-hung` property state.
    pub ce_hung: bool,
    /// `resetDoneFn_[4]` / `resetDoneRef_[4]`: the registered id per slot.
    pub reset_done: [Option<u64>; 4],

    // --- auto reset
    /// `lastAutoResetNs_`.
    pub last_auto_reset_ns: u64,
    /// `autoResetStreak_`.
    pub auto_reset_streak: u32,
    /// `autoResets_`.
    pub auto_resets: u32,
    /// `autoResetsSkipped_`.
    pub auto_resets_skipped: u32,

    // --- resetForResume's transient block (modelled subset, see crate::s3)
    /// `intrArmed_`.
    pub intr_armed: bool,
    /// `hotplugArmed_`.
    pub hotplug_armed: bool,
    /// `hotplugDeliver_`.
    pub hotplug_deliver: bool,
    /// `hotplugPlug_`.
    pub hotplug_plug: u32,
    /// `hotplugUnplug_`.
    pub hotplug_unplug: u32,
    /// `vblanks_`.
    pub vblanks: u32,
    /// `executed_`.
    pub executed: bool,
    /// `statusSequence_`.
    pub status_sequence: u32,
    /// `initDone_`.
    pub init_done: bool,
    /// `gmcInitReady_`.
    pub gmc_init_ready: bool,
    /// `gmcHsResumeDeadline_`.
    pub gmc_hs_resume_deadline: u64,
    /// `gmcConfig_` differs from `GmcStaticConfig{}`.
    pub gmc_config_custom: bool,
    /// `initResult_`.
    pub init_result: u32,
    /// `initPrivateResult_`.
    pub init_private_result: u32,
    /// `postInitPhase_`.
    pub post_init_phase: u32,
    /// `channelCid_`.
    pub channel_cid: u32,
    /// `channelTsgHandle_`.
    pub channel_tsg_handle: u32,
    /// `tsgHwId_`.
    pub tsg_hw_id: u32,
    /// `gr3dOk_`.
    pub gr3d_ok: bool,
    /// `grSelfTestOk_`.
    pub gr_self_test_ok: bool,
    /// `lastGrOwner_ != nullptr`.
    pub last_gr_owner: bool,
    /// `rcEvents_`.
    pub rc_events: u32,
    /// `mmuFaultEvents_`.
    pub mmu_fault_events: u32,
    /// `otherEvents_`.
    pub other_events: u32,
    /// `bar1Finished_`.
    pub bar1_finished: bool,
    /// `bar1Live_`.
    pub bar1_live: bool,
    /// `pdbAddress_`.
    pub pdb_address: u64,
    /// `vramVaTables_`.
    pub vram_va_tables: u64,
    /// `scratchOffset_`.
    pub scratch_offset: u64,
    /// `wndOwnsScreen_`.
    pub wnd_owns_screen: bool,
    /// `wndPut_`.
    pub wnd_put: u32,
    /// `flips_`.
    pub flips: u32,
    /// `fbHugeInstalled_`.
    pub fb_huge_installed: u64,
    /// `grRung_`.
    pub gr_rung: bool,
    /// `grPolls_`.
    pub gr_polls: u32,
    /// `channelBackingComplete_`.
    pub channel_backing_complete: bool,
    /// `channelAllocOk_`.
    pub channel_alloc_ok: bool,
    /// `gpfifoPteInstalled_`.
    pub gpfifo_pte_installed: bool,
    /// `gpfifoPteRestored_`.
    pub gpfifo_pte_restored: bool,
    /// `hostPteMapped_`.
    pub host_pte_mapped: bool,
    /// `hostPteValidated_`.
    pub host_pte_validated: bool,
    /// `hostPteRestored_`.
    pub host_pte_restored: bool,
    /// `pteMapInvalidateOk_`.
    pub pte_map_invalidate_ok: bool,
    /// `pteRestoreInvalidateOk_`.
    pub pte_restore_invalidate_ok: bool,
    /// `wndPut_` / `flips_` reset group plus `cursorReady_`.
    pub cursor_ready: bool,
    /// `cursorBuf_`.
    pub cursor_buf: u64,
    /// `cursorBase_`.
    pub cursor_base: u64,

    // --- kept across `resetForResume` (0.178.35 comment at :6394-6397)
    /// `fbFreeBase_` — explicitly NOT reset.
    pub fb_free_base: u64,
    /// `fbFreeLimit_` — explicitly NOT reset; also an input to
    /// `srStageBuffers`' FBSR size.
    pub fb_free_limit: u64,
}

impl Default for State {
    fn default() -> Self {
        State {
            have_lock: true,
            have_pci: true,
            resume_call_allocated: true,
            auto_reset_call_allocated: true,
            system_info_valid: true,
            queue_snap_present: true,
            staging_present: true,
            gpu_resets: 0,
            gen_end: 0,
            gen_seen_at_end: 0,
            reset_busy: false,
            resume_active: false,
            resume_abort: false,
            native615_attempted: false,
            diagnostic_vram_slots: 0,
            reset_private_diagnostic: false,
            native615_ready: false,
            native615_stopping: false,
            ownchannel_auto: None,
            reset_vram_saved: false,
            vram_saved: false,
            vram_saved_bytes: 0,
            unload_failures: 0,
            sr_suspended: false,
            sr_buffers_ready: false,
            sr_step: 0,
            sr_fbsr_bytes: 0,
            sr_meta_bus: 0,
            sleeping: false,
            vram_frozen: false,
            internal_client: 0xc0d0_0001,
            internal_device: 0xc0d0_0080,
            internal_subdevice: 0xc0d0_2080,
            disp_inst_offset: 0,
            gsp_meta: None,
            reset_driven: false,
            reset_retries: 0,
            gr_persistent: false,
            gr_hung: false,
            ce_hung: false,
            reset_done: [None; 4],
            last_auto_reset_ns: 0,
            auto_reset_streak: 0,
            auto_resets: 0,
            auto_resets_skipped: 0,
            intr_armed: false,
            hotplug_armed: false,
            hotplug_deliver: false,
            hotplug_plug: 0,
            hotplug_unplug: 0,
            vblanks: 0,
            executed: false,
            status_sequence: 0,
            init_done: false,
            gmc_init_ready: false,
            gmc_hs_resume_deadline: 0,
            gmc_config_custom: false,
            init_result: u32::MAX,
            init_private_result: u32::MAX,
            post_init_phase: 0,
            channel_cid: 0,
            channel_tsg_handle: 0,
            tsg_hw_id: 0,
            gr3d_ok: false,
            gr_self_test_ok: false,
            last_gr_owner: false,
            rc_events: 0,
            mmu_fault_events: 0,
            other_events: 0,
            bar1_finished: false,
            bar1_live: false,
            pdb_address: 0,
            vram_va_tables: 0,
            scratch_offset: 0,
            wnd_owns_screen: false,
            wnd_put: 0,
            flips: 0,
            fb_huge_installed: 0,
            gr_rung: false,
            gr_polls: 0,
            channel_backing_complete: false,
            channel_alloc_ok: false,
            gpfifo_pte_installed: false,
            gpfifo_pte_restored: false,
            host_pte_mapped: false,
            host_pte_validated: false,
            host_pte_restored: false,
            pte_map_invalidate_ok: false,
            pte_restore_invalidate_ok: false,
            cursor_ready: false,
            cursor_buf: 0,
            cursor_base: 0,
            fb_free_base: 0,
            fb_free_limit: 0,
        }
    }
}

impl State {
    /// `resetGeneration()` (`NVGspControl.hpp:223`): `gpuResets_ + genEnd_`.
    pub const fn reset_generation(&self) -> u32 {
        self.gpu_resets.wrapping_add(self.gen_end)
    }

    /// `privateChannelGenerationAllowed()` (`:3112-3114`): the first boot, or
    /// the first reset when the bounded diagnostic is armed.
    pub const fn private_channel_generation_allowed(&self) -> bool {
        self.gpu_resets == 0 || (self.reset_private_diagnostic && self.gpu_resets == 1)
    }

    /// `resetBusy()` (`NVGspControl.hpp:226`).
    pub const fn reset_busy(&self) -> bool {
        self.reset_busy
    }
}
