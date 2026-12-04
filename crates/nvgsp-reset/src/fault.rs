//! Fault injection for the hardware boundary.
//!
//! The recording mocks in [`crate::mocks`] consult one shared [`Faults`] table
//! before they return, so a test can make one specific call of one specific
//! trait method fail without changing the sequence under test. The table is
//! carried by [`crate::mocks::Rig`] and cloned into all eight mocks, which is
//! what makes "the *n*-th call of *any* method" addressable from one place.
//!
//! Two kinds of fault:
//!
//! * [`Fault::Error`] fires on exactly the `nth` call of that method and hands
//!   the method's own failure value back. Where the trait carries an
//!   `IOReturn` (RPC replies, `srCtrl`, `enterDelayed`) the injected code is
//!   preserved; where the C++ collapses the failure to `bool` / `None` /
//!   `HardwareReset` the mock returns that collapsed value, and the code is
//!   only visible through [`Faults::delivered`].
//! * [`Fault::Hang`] is sticky from its `nth` call on: the method keeps
//!   returning the value that leaves the caller's wait condition false. Every
//!   wait in this crate is bounded by a counter (2000 mailbox reads, 900
//!   resume polls, 4000 `INIT_DONE` polls), so a hung device ends in
//!   `kIOReturnTimeout` instead of an infinite loop. The injection never
//!   blocks: it is a value, not a sleep.
//!
//! Methods with no failure channel in the C++ (`releaseBar0`, `freeSavedVram`,
//! `thawLocked`, `setSrArgs`, `dropInterrupts`, `setBusMasterEnable`,
//! `videoDropLocked`, `clientChannelsDropLocked`, `arenaDropAllLocked`,
//! `noteGpuEvent`, the ring-stall reset, `dpSetPower`, `resetDoneFn_`,
//! `setProperty`) are deliberately absent: a fault there could only lie about
//! a signature that cannot report failure. Pure reads that never fail in the
//! driver (`savedBytes`, `appVersion`, `clock_get_uptime`) are absent for the
//! same reason.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::error::IoReturn;

/// One trait method that can be faulted.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Method {
    // `Mmio`
    MapBar0,
    Read32,
    Write32,
    ResetPulse,
    FalconPoll,
    Sec2Poll,
    // `Rpc`
    UserRpc,
    UserRpcLarge,
    SrCtrl,
    // `VramStore`
    Save,
    Restore,
    Access,
    FbsrPages,
    KceReady,
    DrainEngines,
    // `Booter`
    UnloadReady,
    StageSrBuffers,
    ReadBoot0,
    PrepareVbios,
    GspFalconReset,
    FwsecSb,
    Sec2Sequence,
    ExecuteBooterUnload,
    ExecuteBooterLoad,
    RiscvActive,
    ExecuteBoot,
    Restage,
    RestoreQueues,
    // `Pcie`
    FlrCapable,
    Flr,
    BusReset,
    ArmInterrupts,
    // `Gpu`
    ClientChannelsTeardown,
    EnterResumeCall,
    PollStatus,
    ModesetHead0,
    // `Clock`
    EnterDelayed,
}

impl Method {
    /// Every faultable method, grouped by trait. The injector tests walk this
    /// list so a new trait method cannot be added without a decision.
    pub const ALL: &'static [Method] = &[
        Method::MapBar0,
        Method::Read32,
        Method::Write32,
        Method::ResetPulse,
        Method::FalconPoll,
        Method::Sec2Poll,
        Method::UserRpc,
        Method::UserRpcLarge,
        Method::SrCtrl,
        Method::Save,
        Method::Restore,
        Method::Access,
        Method::FbsrPages,
        Method::KceReady,
        Method::DrainEngines,
        Method::UnloadReady,
        Method::StageSrBuffers,
        Method::ReadBoot0,
        Method::PrepareVbios,
        Method::GspFalconReset,
        Method::FwsecSb,
        Method::Sec2Sequence,
        Method::ExecuteBooterUnload,
        Method::ExecuteBooterLoad,
        Method::RiscvActive,
        Method::ExecuteBoot,
        Method::Restage,
        Method::RestoreQueues,
        Method::FlrCapable,
        Method::Flr,
        Method::BusReset,
        Method::ArmInterrupts,
        Method::ClientChannelsTeardown,
        Method::EnterResumeCall,
        Method::PollStatus,
        Method::ModesetHead0,
        Method::EnterDelayed,
    ];

    /// `"Mmio::read32"` — the name a failure report should use.
    pub const fn name(self) -> &'static str {
        match self {
            Method::MapBar0 => "Mmio::map_bar0",
            Method::Read32 => "Mmio::read32",
            Method::Write32 => "Mmio::write32",
            Method::ResetPulse => "Mmio::reset_pulse",
            Method::FalconPoll => "Mmio::falcon_poll",
            Method::Sec2Poll => "Mmio::sec2_poll",
            Method::UserRpc => "Rpc::user_rpc",
            Method::UserRpcLarge => "Rpc::user_rpc_large",
            Method::SrCtrl => "Rpc::sr_ctrl",
            Method::Save => "VramStore::save",
            Method::Restore => "VramStore::restore",
            Method::Access => "VramStore::access",
            Method::FbsrPages => "VramStore::fbsr_pages",
            Method::KceReady => "VramStore::kce_ready",
            Method::DrainEngines => "VramStore::drain_engines",
            Method::UnloadReady => "Booter::unload_ready",
            Method::StageSrBuffers => "Booter::stage_sr_buffers",
            Method::ReadBoot0 => "Booter::read_boot0",
            Method::PrepareVbios => "Booter::prepare_vbios",
            Method::GspFalconReset => "Booter::gsp_falcon_reset",
            Method::FwsecSb => "Booter::fwsec_sb",
            Method::Sec2Sequence => "Booter::sec2_sequence",
            Method::ExecuteBooterUnload => "Booter::execute_booter_unload",
            Method::ExecuteBooterLoad => "Booter::execute_booter_load",
            Method::RiscvActive => "Booter::riscv_active",
            Method::ExecuteBoot => "Booter::execute_boot",
            Method::Restage => "Booter::restage",
            Method::RestoreQueues => "Booter::restore_queues",
            Method::FlrCapable => "Pcie::flr_capable",
            Method::Flr => "Pcie::flr",
            Method::BusReset => "Pcie::bus_reset",
            Method::ArmInterrupts => "Pcie::arm_interrupts",
            Method::ClientChannelsTeardown => "Gpu::client_channels_teardown",
            Method::EnterResumeCall => "Gpu::enter_resume_call",
            Method::PollStatus => "Gpu::poll_status",
            Method::ModesetHead0 => "Gpu::modeset_head0",
            Method::EnterDelayed => "Clock::enter_delayed",
        }
    }
}

/// How one configured call misbehaves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fault {
    /// The action fails with this code on exactly the configured call.
    Error(IoReturn),
    /// The device never completes the action, from the configured call on.
    Hang,
}

/// One injector entry: `method`, 1-based call ordinal, fault.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FaultRule {
    pub method: Method,
    pub nth: u32,
    pub fault: Fault,
}

#[derive(Debug, Default)]
struct FaultState {
    rules: Vec<FaultRule>,
    calls: BTreeMap<Method, u32>,
    hits: BTreeMap<Method, u32>,
    delivered: Vec<FaultRule>,
}

/// A shared, deterministic fault table.
///
/// `Clone` shares the same table: [`crate::mocks::Rig::new`] hands one clone to
/// each mock, so a rule configured through the `Rig` reaches every trait.
#[derive(Clone, Debug, Default)]
pub struct Faults {
    inner: Rc<RefCell<FaultState>>,
}

impl Faults {
    /// Fail the `nth` (1-based) call of `method` with `code`.
    ///
    /// The ordinal counts calls made after the first rule for `method` was
    /// added, so a rule configured halfway through a scenario starts at one
    /// instead of inheriting the calls that already happened.
    ///
    /// The mock maps the code onto that method's signature: `false` for a
    /// `bool`, `None` for an `Option`, [`crate::hw::RpcReply::failed`] for an
    /// RPC, `code.raw()` for `srCtrl`/`modesetHead0`, and so on. The code is
    /// always recorded in [`Faults::delivered`].
    pub fn fail_nth(&self, method: Method, nth: u32, code: IoReturn) -> &Self {
        self.push(FaultRule {
            method,
            nth,
            fault: Fault::Error(code),
        });
        self
    }

    /// Hang `method` from its `nth` call on (every later call hangs too).
    pub fn hang_from(&self, method: Method, nth: u32) -> &Self {
        self.push(FaultRule {
            method,
            nth,
            fault: Fault::Hang,
        });
        self
    }

    fn push(&self, rule: FaultRule) {
        let mut inner = self.inner.borrow_mut();
        // The ordinal counts calls made after the first rule for that method
        // was added, so a test can configure a fault in the middle of a
        // scenario without having to know how many calls came before.
        if !inner.rules.iter().any(|r| r.method == rule.method) {
            inner.calls.insert(rule.method, 0);
        }
        inner.rules.push(rule);
    }

    /// Drop every rule and counter, leaving the mocks untouched.
    pub fn clear(&self) {
        *self.inner.borrow_mut() = FaultState::default();
    }

    /// Calls made to `method` so far (faulted or not).
    pub fn calls(&self, method: Method) -> u32 {
        self.inner.borrow().calls.get(&method).copied().unwrap_or(0)
    }

    /// Calls of `method` that were replaced by a fault.
    pub fn hits(&self, method: Method) -> u32 {
        self.inner.borrow().hits.get(&method).copied().unwrap_or(0)
    }

    /// The configured rules, in insertion order.
    pub fn rules(&self) -> Vec<FaultRule> {
        self.inner.borrow().rules.clone()
    }

    /// Every fault that actually fired, in call order.
    pub fn delivered(&self) -> Vec<FaultRule> {
        self.inner.borrow().delivered.clone()
    }

    /// Nothing configured.
    pub fn is_empty(&self) -> bool {
        self.inner.borrow().rules.is_empty()
    }

    /// Decide one call: `Some(fault)` when this call must fail.
    pub(crate) fn take(&self, method: Method) -> Option<Fault> {
        let mut inner = self.inner.borrow_mut();
        let nth = {
            let calls = inner.calls.entry(method).or_insert(0);
            *calls = calls.wrapping_add(1);
            *calls
        };
        let rule = *inner.rules.iter().find(|rule| {
            rule.method == method
                && match rule.fault {
                    Fault::Error(_) => rule.nth == nth,
                    // Sticky: the device never comes back.
                    Fault::Hang => nth >= rule.nth,
                }
        })?;
        *inner.hits.entry(method).or_insert(0) += 1;
        inner.delivered.push(rule);
        Some(rule.fault)
    }
}
