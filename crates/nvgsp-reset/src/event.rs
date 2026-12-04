//! Ordered trace of every action the ported state machines take.
//!
//! The recording mocks in [`crate::mocks`] push one [`Event`] per trait call and
//! per `setProperty`, so a test can compare the complete log against a golden
//! array transcribed from the C++ statement order. Reads that only feed a
//! decision (for example `postInitPhase_`) are part of the value they return and
//! do not produce a second event, except where the C++ itself writes a property
//! or calls a helper.

use crate::error::IoReturn;
use crate::fault::{Fault, Method};
use crate::hw::{HardwareReset, Sec2Outcome, VbiosPrep};
use crate::sr::SrStagePlan;

/// Value stored by an `IOService::setProperty` call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PropValue {
    Bool(bool),
    U32(u32),
    U64(u64),
}

/// A deferred thread call (`resumeCall_` / `autoResetCall_`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallId {
    /// `resumeCall_` — `NVGspControl::resumeDriveCallout`.
    Resume,
    /// `autoResetCall_` — `NVGspControl::autoResetCallout`.
    AutoReset,
}

/// One observable step.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Event {
    /// `setProperty(key, value)`.
    Property { key: &'static str, value: PropValue },
    /// `noteGpuEventLocked(...)` (`:3310-3324`).
    NoteGpuEvent(String),
    /// `clientChannelsTeardown()` (`:18144`).
    ClientChannelsTeardown { freed: u32 },
    /// `clientChannelsDropLocked()` (`:17719`).
    ClientChannelsDrop,
    /// `videoDropLocked()` (`:7902`).
    VideoDrop,
    /// `arenaDropAllLocked(keepContexts)` (`:3414`).
    ArenaDropAll { keep_contexts: bool },
    /// `grStall_ = ceStall_ = RingStall{}` (`:17457`).
    StallReset,
    /// `saveVramLocked(needGr, clientOnly)` (`:3947`).
    Save {
        need_gr: bool,
        client_only: bool,
        ok: bool,
    },
    /// `restoreVramLocked(skipped)` (`:4009`).
    Restore {
        allow_skipped: bool,
        restored: bool,
        skipped: u32,
    },
    /// `freeSavedVramLocked()` (`:3942`).
    FreeSaved,
    /// `vramAccess(offset, words, write)` (`:16624`, `:16886`).
    VramAccess {
        offset: u64,
        words: u32,
        write: bool,
        ok: bool,
    },
    /// `fbsrBuf_.busPage(i, &a)` for the FBSR memory list (`:16646-16651`).
    FbsrPages { pages: u32, ok: bool },
    /// `kceEnsure()` plus the `kce_.ready && !kce_.dead` read (`:6287-6289`).
    KceReady { ready: bool },
    /// `drainEnginesLocked()` inside `saveVramLocked` (`:3963`).
    DrainEngines { ok: bool },
    /// `getDeviceMemoryWithRegister(BAR0)->map()` (`:16723`, `:16830`).
    MapBar0 { ok: bool },
    /// `map->release()` (`:16816`, `:16863`).
    ReleaseBar0,
    /// `io.read(offset, &value)`.
    Read32 { offset: u32, value: u32 },
    /// `io.write(offset, value)`.
    Write32 { offset: u32, value: u32, ok: bool },
    /// `resetPulse(io, ctrl, reset, holdUs)`.
    ResetPulse {
        ctrl: u32,
        reset: u32,
        hold_us: u32,
        ok: bool,
    },
    /// `nvgsp::falconPoll(io, reg, mask, value, timeoutUs, delayUs)`.
    FalconPoll {
        reg: u32,
        mask: u32,
        value: u32,
        timeout_us: u32,
        delay_us: u32,
        ok: bool,
    },
    /// `nvgsp::sec2Poll(io, reg, mask, value, timeoutUs, delayUs)`.
    Sec2Poll {
        reg: u32,
        mask: u32,
        value: u32,
        timeout_us: u32,
        delay_us: u32,
        ok: bool,
    },
    /// `userRpc(function, payload, bytes, ...)`.
    UserRpc {
        function: u32,
        payload: Vec<u8>,
        status: IoReturn,
        result: u32,
    },
    /// `userRpcLarge(function, payload, bytes, &result)` (`:16532`).
    UserRpcLarge {
        function: u32,
        payload: Vec<u8>,
        status: IoReturn,
        result: u32,
    },
    /// `srCtrl(client, object, cmd, params, bytes)` (`:16585`).
    SrCtrl {
        cmd: u32,
        params: Vec<u8>,
        status: u32,
    },
    /// `booterUnload_.ready()`.
    UnloadReady { ready: bool },
    /// `srStageBuffers()` allocation of the data/radix/meta/FBSR buffers.
    StageSrBuffers {
        plan: SrStagePlan,
        meta_bus: Option<u64>,
    },
    /// `srMeta_.busAddress()`.
    SrMetaBus { bus: u64 },
    /// `enableRomShadow` + PROM read + `parseVbiosFwsec` + boot0/fuse reads.
    PrepareVbios(VbiosPrep),
    /// `resetPulse(GSP) && write && falconPoll && write(boot0)` (`:16748-16752`).
    GspFalconReset { boot0: u32, ok: bool },
    /// `FwsecStaging::stage(..., 0x19)` + `executeFwsecFrts` (`:16755-16764`).
    FwsecSb {
        dma_image_size: u32,
        staged: bool,
        scratch: u32,
    },
    /// The SEC2 reset block (`:16789-16796`, `:16837-16842`).
    Sec2 { enabled: bool, outcome: Sec2Outcome },
    /// `executeBooterLoad(booterUnload_ ...)` (`:16807`).
    ExecuteBooterUnload { ok: bool, mailbox0: u32, stage: u32 },
    /// `executeBooterLoad(booter_ ...)` (`:16854`).
    ExecuteBooterLoad { ok: bool, mailbox0: u32, stage: u32 },
    /// `gsp_.appVersion()`.
    AppVersion { version: u32 },
    /// `0x00111388` bit 7 poll (`:16859-16862`).
    RiscvActive { active: bool },
    /// `io.read(kBoot0, &boot0)` at the head of `srResume`'s SEC2 chain.
    ReadBoot0 { boot0: Option<u32> },
    /// `executeBoot()`.
    ExecuteBoot { ok: bool },
    /// `init_.restage(systemInfo_)`.
    Restage { ok: bool },
    /// `init_.restoreQueues(queueSnap_)`.
    RestoreQueues { ok: bool },
    /// `init_.setSrArgs(on)`.
    SetSrArgs { on: bool },
    /// `pciFlr()`.
    Flr(HardwareReset),
    /// `pciBusReset()`.
    BusReset(HardwareReset),
    /// `armInterrupts(vec_)`.
    ArmInterrupts { ok: bool },
    /// `wl_->removeEventSource(irq_)` + release + `intrArmed_ = false`.
    DropInterrupts,
    /// `pci_->setBusMasterEnable(true)`.
    BusMasterEnable,
    /// `dpSetPower(on)`.
    DpSetPower { on: bool },
    /// `pollStatus()`; the report carries `postInitPhase_`/`initDone_`.
    PollStatus { phase: u32, init_done: bool },
    /// `modesetHead0(&code)`.
    Modeset { code: u32 },
    /// A registered `resetDoneFn_[slot](resetDoneRef_[slot])` (`:6319-6321`).
    ResetDone { slot: usize, id: u64 },
    /// `thread_call_enter(resumeCall_)`.
    EnterResumeCall { ok: bool },
    /// `thread_call_enter_delayed(call, deadline)`.
    EnterDelayed { call: CallId, delay_ns: u64 },
    /// `IOSleep(ms)`.
    SleepMs { ms: u32 },
    /// `IODelay(us)`.
    SleepUs { us: u32 },
    /// `clock_get_uptime` + `absolutetime_to_nanoseconds`.
    UptimeNs { ns: u64 },
    /// `thawLocked()` (`:3792`).
    Thaw,
    /// A call that the [`crate::fault`] injector replaced. Pushed immediately
    /// before the method's own event (or instead of it, when the fault leaves
    /// the method without a value, as a failed `read32` does).
    Fault { method: Method, fault: Fault },
}

impl Event {
    /// Convenience for the golden arrays.
    pub fn prop(key: &'static str, value: PropValue) -> Self {
        Event::Property { key, value }
    }

    /// `true` for `setProperty` events, so a test can inspect only actions.
    pub fn is_property(&self) -> bool {
        matches!(self, Event::Property { .. })
    }

    /// The property key, when this is a `setProperty` event.
    pub fn key(&self) -> Option<&'static str> {
        match self {
            Event::Property { key, .. } => Some(key),
            _ => None,
        }
    }
}
