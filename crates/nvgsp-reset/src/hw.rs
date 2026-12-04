//! The hardware boundary: every action the C++ performs through IOKit, BAR0,
//! the GSP RPC channel, the copy engine or the booter is a method here.
//!
//! Nothing in this crate performs I/O. A caller (the kernel side, a shim, or the
//! recording mocks in [`crate::mocks`]) implements these traits; the ported
//! state machines only decide *what* to call and *in which order*.

use crate::error::IoReturn;
use crate::sr::SrStagePlan;

/// Register/BAR0 window (`Bar0Io` in `NVGspControl.cpp`).
pub trait Mmio {
    /// Map BAR0 and require `getLength() >= kPromBase + kPromBytes`
    /// (`:16723-16727`, `:16830-16832`).
    fn map_bar0(&mut self) -> bool;
    /// `map->release()`.
    fn release_bar0(&mut self);
    /// `io.read(offset, &word)`; `None` is the C++ `false` return.
    fn read32(&mut self, offset: u32) -> Option<u32>;
    /// `io.write(offset, word)`.
    fn write32(&mut self, offset: u32, value: u32) -> bool;
    /// `resetPulse(io, ctrl, reset, holdUs)` — the GSP/SEC2 falcon reset.
    fn reset_pulse(&mut self, ctrl: u32, reset: u32, hold_us: u32) -> bool;
    /// `nvgsp::falconPoll(io, reg, mask, value, timeoutUs, delayUs)`.
    fn falcon_poll(
        &mut self,
        reg: u32,
        mask: u32,
        value: u32,
        timeout_us: u32,
        delay_us: u32,
    ) -> bool;
    /// `nvgsp::sec2Poll(io, reg, mask, value, timeoutUs, delayUs)`.
    fn sec2_poll(
        &mut self,
        reg: u32,
        mask: u32,
        value: u32,
        timeout_us: u32,
        delay_us: u32,
    ) -> bool;
}

/// Reply of one `userRpc`/`userRpcLarge` call.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct RpcReply {
    /// `IOReturn` of the round trip.
    pub status: IoReturn,
    /// The 32-bit `result` word the caller reads (`*rpcResult`).
    pub result: u32,
}

impl RpcReply {
    pub const OK: RpcReply = RpcReply {
        status: IoReturn::Success,
        result: 0,
    };

    pub const fn ok() -> Self {
        Self::OK
    }

    pub const fn failed(status: IoReturn) -> Self {
        RpcReply {
            status,
            result: u32::MAX,
        }
    }
}

/// GSP RPC channel (`userRpc`, `userRpcLarge`, `srCtrl`).
pub trait Rpc {
    /// `userRpc(function, payload, bytes, reply, &replyBytes, &result)`.
    fn user_rpc(&mut self, function: u32, payload: &[u8]) -> RpcReply;
    /// `userRpcLarge(function, payload, bytes, &result)` (`:16532-16583`); the
    /// continuation-record split is inside the driver and not modelled.
    fn user_rpc_large(&mut self, function: u32, payload: &[u8]) -> RpcReply;
    /// `srCtrl(self, client, object, cmd, params, bytes)`: the status word at
    /// `reply + 92`, or `u32::MAX` when the reply was short or failed
    /// (`:16585-16598`).
    fn sr_ctrl(&mut self, client: u32, object: u32, cmd: u32, params: &[u8]) -> u32;
}

/// Result of [`VramStore::restore`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct RestoreOutcome {
    /// `restoreVramLocked()`'s return value.
    pub restored: bool,
    /// Objects without a saved copy (`skipped` out-parameter).
    pub skipped: u32,
}

/// `saveVramLocked` / `restoreVramLocked` / the display RAMIN block.
pub trait VramStore {
    /// `saveVramLocked(needGr, clientOnly)` (`:3947-4007`).
    fn save(&mut self, need_gr: bool, client_only: bool) -> bool;
    /// `restoreVramLocked(skipped)` (`:4009`); `allow_skipped == false` is the
    /// S3 all-or-nothing call, `true` is the post-reset call.
    fn restore(&mut self, allow_skipped: bool) -> RestoreOutcome;
    /// `freeSavedVramLocked()` (`:3942`).
    fn free_saved(&mut self);
    /// `vramSavedBytes_` after a save.
    fn saved_bytes(&self) -> u64;
    /// `vramAccess(dispInstOffset_ + off, words, count, write)`.
    fn access(&mut self, offset: u64, words: u32, write: bool) -> bool;
    /// `fbsrBuf_.busPage(i, &address)` for the memory list (`:16646-16651`).
    fn fbsr_pages(&mut self, pages: u32) -> Option<Vec<u64>>;
    /// `kce_.ready && !kce_.dead` after `kceEnsure()` (`:6287-6289`).
    fn kce_ready(&mut self) -> bool;
    /// `drainEnginesLocked()` (`:3963`).
    fn drain_engines(&mut self) -> bool;
    /// `thawLocked()` (`:3792`): `vramFrozen_ = false` plus the
    /// `IOLockWakeup(lock_, &vramFrozen_, false)`.
    fn thaw(&mut self);
}

/// `enableRomShadow` + PROM read + `parseVbiosFwsec` + boot0/fuse reads
/// (`:16730-16745`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct VbiosPrep {
    /// `romShadow` (property value is `romShadow | 1`).
    pub rom_shadow: u32,
    /// `enableRomShadow` returned true.
    pub rom_shadow_ok: bool,
    /// `romRead && parseVbiosFwsec && read(kBoot0) && read(kGspUcode9Fuse)`.
    pub ok: bool,
    /// `vbios.dmaImageSize`.
    pub dma_image_size: u32,
    /// `kBoot0` (GSP falcon boot vector).
    pub boot0: u32,
    /// `kGspUcode9Fuse` (low byte is the fuse index).
    pub gsp_fuse: u32,
}

/// Result of the FWSEC-SB stage/execute (`:16755-16764`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FwsecOutcome {
    /// `FwsecStaging::stage` returned true.
    pub staged: bool,
    /// `res.frtsScratch`.
    pub scratch: u32,
}

/// The four-step SEC2 enable chain (`:16789-16796`, `:16837-16842`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Sec2Outcome {
    /// `resetPulse(io, 0x008403c0, 0x008400f4, ...)`.
    pub pulse: bool,
    /// `io.write(0x00841668, 0)`.
    pub idle_write: bool,
    /// `sec2Poll(io, 0x00841668, 1, 1, ...)`.
    pub poll: bool,
    /// `io.read(0x00841668, &bcr)`.
    pub bcr: u32,
    /// `io.read` succeeded.
    pub read: bool,
    /// `io.write(0x00840084, boot0)`.
    pub boot: bool,
}

/// Result of the booter execution (`executeBooterLoad`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct BooterOutcome {
    pub ok: bool,
    pub mailbox0: u32,
    /// `booterStage` out-parameter; 0 when the stub was not reached.
    pub stage: u32,
}

/// `pciFlr()` / `pciBusReset()`.
///
/// `applied` is false when the C++ returned before touching config space (no
/// `pci_`, `!flrCapable_`, `!pcieCapOffset_` for the FLR; no upstream bridge for
/// the bus reset). The remaining fields are that function's own success
/// predicates.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct HardwareReset {
    /// The reset sequence ran.
    pub applied: bool,
    /// The FLR trigger bit cleared within 2000 ms (FLR) / the sequence ran
    /// (bus reset).
    pub done: bool,
    /// `vendor == 0x10de && nvGPUProfileSupported(device)`.
    pub vendor_ok: bool,
    /// `bar0Before != 0 && bar0After == bar0Before`.
    pub bar_ok: bool,
}

impl HardwareReset {
    /// `pciFlr()`'s return: `done && vendor == 0x10de &&
    /// nvGPUProfileSupported(device) && barOk` (`:17038`).
    pub const fn succeeded(&self) -> bool {
        self.applied && self.done && self.vendor_ok && self.bar_ok
    }
}

/// The booter/init side of the firmware: staging objects, unload/load execution
/// and the chain driver's `executeBoot`.
pub trait Booter {
    /// `booterUnload_.ready()` — the parsed 570.144 AD10x unload blob.
    fn unload_ready(&mut self) -> bool;
    /// Allocate `srData_`, `srRadix_`, `srMeta_`, `fbsrBuf_` and `dispSave_`
    /// (`:16492-16519`). `Some(busAddress)` is the `srMeta_` DMA address the
    /// later `FBSR_INIT`/booter-unload calls take; `None` is the C++ `ok == false`
    /// path that releases them again.
    fn stage_sr_buffers(&mut self, plan: &SrStagePlan) -> Option<u64>;
    /// `kBoot0` read at the head of `srResume`'s SEC2 chain (`:16837`).
    fn read_boot0(&mut self) -> Option<u32>;
    /// `enableRomShadow`, PROM read, `parseVbiosFwsec`, `kBoot0`/fuse reads.
    fn prepare_vbios(&mut self) -> VbiosPrep;
    /// GSP falcon reset chain (`:16748-16752`).
    fn gsp_falcon_reset(&mut self, boot0: u32) -> bool;
    /// `FwsecStaging::stage(vbios.fwsec, gspFuse & 0xff, meta->frtsOffset,
    /// nullptr, vbios.dmaImageSize, 0x19)` + `executeFwsecFrts`.
    fn fwsec_sb(&mut self, dma_image_size: u32) -> FwsecOutcome;
    /// SEC2 reset/enable; `enabled == false` reproduces the C++ short-circuit
    /// (`gspResetAttempt && ...`) without touching MMIO.
    fn sec2_sequence(&mut self, boot0: u32, enabled: bool) -> Sec2Outcome;
    /// `executeBooterLoad(io, unloadView, booterUnload_.busAddress(),
    /// booterUnload_.imageSize(), srMeta_.busAddress(), &res, &booterStage)`.
    fn execute_booter_unload(&mut self, sr_meta_bus: u64) -> BooterOutcome;
    /// `executeBooterLoad(io, booterView, booter_.busAddress(), ...,
    /// srMeta_.busAddress(), &res)`.
    fn execute_booter_load(&mut self, sr_meta_bus: u64) -> BooterOutcome;
    /// `gsp_.appVersion()` written to `falcon::kBase + 0x80` (`:16856`).
    fn app_version(&mut self) -> u32;
    /// `0x00111388` bit 7 poll after FALCON_OS (`:16857-16862`).
    fn riscv_active(&mut self) -> bool;
    /// `executeBoot()`.
    fn execute_boot(&mut self) -> bool;
    /// `init_.restage(systemInfo_)` (`:6218`).
    fn restage(&mut self) -> bool;
    /// `init_.restoreQueues(queueSnap_)` (`:6223`).
    fn restore_queues(&mut self) -> bool;
    /// `init_.setSrArgs(on)` (`:16829`, `:16902`).
    fn set_sr_args(&mut self, on: bool);
}

/// PCIe function-level and parent-bus resets plus the MSI re-arm.
pub trait Pcie {
    /// `flrCapable_ && pcieCapOffset_` — `pciFlr()`'s precondition (`:16920`).
    fn flr_capable(&mut self) -> bool;
    /// `pciFlr()` (`:16919-17039`).
    fn flr(&mut self) -> HardwareReset;
    /// `pciBusReset()` (`:17045-17152`).
    fn bus_reset(&mut self) -> HardwareReset;
    /// `armInterrupts(vec_)`.
    fn arm_interrupts(&mut self) -> bool;
    /// `wl_->removeEventSource(irq_)`, `OSSafeReleaseNULL`, `intrArmed_ = false`.
    fn drop_interrupts(&mut self);
    /// The command-register check plus `setBusMasterEnable(true)`
    /// (`:16834`, `:5992-5993`). One call: the config-space read below it is
    /// not observable to the state machine.
    fn ensure_bus_master(&mut self);
}

/// Driver-side actions with side effects this crate does not own.
pub trait Gpu {
    /// `clientChannelsTeardown()`; returns `NVGspControl-cchan-reset-freed`.
    fn client_channels_teardown(&mut self) -> u32;
    /// `clientChannelsDropLocked()`.
    fn client_channels_drop(&mut self);
    /// `videoDropLocked()`.
    fn video_drop(&mut self);
    /// `arenaDropAllLocked(keepContexts)`.
    fn arena_drop_all(&mut self, keep_contexts: bool);
    /// `noteGpuEventLocked(what)`.
    fn note_gpu_event(&mut self, what: &str);
    /// `grStall_ = RingStall{}; ceStall_ = RingStall{}` (`:17457`).
    fn stall_reset(&mut self);
    /// `dpSetPower(false)`.
    fn dp_set_power(&mut self, on: bool);
    /// `thread_call_enter(resumeCall_)`; `false` when the call is pending.
    fn enter_resume_call(&mut self) -> bool;
    /// `pollStatus()`; returns `postInitPhase_` and `initDone_` after the drain.
    fn poll_status(&mut self) -> PollReport;
    /// `modesetHead0(&code)`; returns `code` (`0` is success).
    fn modeset_head0(&mut self) -> u32;
    /// `resetDoneFn_[slot](resetDoneRef_[slot])`, if registered.
    fn reset_done(&mut self, slot: usize, id: u64);
}

/// `postInitPhase_` + `initDone_` after one `pollStatus()`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PollReport {
    pub phase: u32,
    pub init_done: bool,
}

/// Time and deferred-call scheduling.
pub trait Clock {
    /// `clock_get_uptime` converted to nanoseconds.
    fn uptime_ns(&mut self) -> u64;
    /// `IOSleep(ms)`.
    fn sleep_ms(&mut self, ms: u32);
    /// `IODelay(us)`.
    fn sleep_us(&mut self, us: u32);
    /// `thread_call_enter_delayed(call, deadline)`; `false` when the call is
    /// already pending.
    fn enter_delayed(&mut self, call: crate::event::CallId, delay_ns: u64) -> bool;
}

/// `IOService::setProperty`.
pub trait Properties {
    fn set(&mut self, key: &'static str, value: crate::event::PropValue);

    fn set_bool(&mut self, key: &'static str, value: bool) {
        self.set(key, crate::event::PropValue::Bool(value));
    }

    fn set_u32(&mut self, key: &'static str, value: u32) {
        self.set(key, crate::event::PropValue::U32(value));
    }

    fn set_u64(&mut self, key: &'static str, value: u64) {
        self.set(key, crate::event::PropValue::U64(value));
    }
}
