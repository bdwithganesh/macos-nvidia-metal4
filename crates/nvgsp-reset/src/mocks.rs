//! Recording mocks: one shared ordered [`Event`] log plus scriptable replies.
//!
//! A test builds a [`Rig`], optionally scripts replies, then calls a sequence
//! through [`Rig::machine`] and compares [`Rig::events`] against a golden array
//! transcribed from the C++ statement order.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use crate::error::IoReturn;
use crate::event::{CallId, Event, PropValue};
use crate::fault::Faults;
pub use crate::fault::{Fault, Method};
use crate::hw::{
    Booter, BooterOutcome, Clock, FwsecOutcome, Gpu, HardwareReset, Mmio, Pcie, PollReport,
    Properties, RestoreOutcome, Rpc, RpcReply, Sec2Outcome, VbiosPrep, VramStore,
};
use crate::machine::Machine;
use crate::sr::SrStagePlan;
use crate::state::{Nvram, State};

/// The shared event log.
pub type Log = Rc<RefCell<Vec<Event>>>;

/// A handle that pushes into the shared log.
#[derive(Clone, Debug, Default)]
pub struct Recorder {
    log: Log,
}

impl Recorder {
    pub fn new(log: Log) -> Self {
        Recorder { log }
    }

    pub fn push(&self, event: Event) {
        self.log.borrow_mut().push(event);
    }

    pub fn events(&self) -> Vec<Event> {
        self.log.borrow().clone()
    }

    pub fn clear(&self) {
        self.log.borrow_mut().clear();
    }
}

/// Drop every `setProperty` event, leaving the driver-level calls.
pub fn actions(events: &[Event]) -> Vec<Event> {
    events
        .iter()
        .filter(|e| !e.is_property())
        .cloned()
        .collect()
}

/// Property keys in write order.
pub fn property_keys(events: &[Event]) -> Vec<&'static str> {
    events.iter().filter_map(Event::key).collect()
}

/// The `HardwareReset` a faulted `pciFlr`/`pciBusReset` reports: the sequence
/// started, the function never came back.
fn failed_reset() -> HardwareReset {
    HardwareReset {
        applied: true,
        done: false,
        vendor_ok: false,
        bar_ok: false,
    }
}

/// The reply a faulted RPC produces. A hang surfaces as `kIOReturnTimeout`,
/// because that is what the driver's own `waitRpcSlotLocked(6000)` returns when
/// the GSP never answers; the wait itself is outside this lane.
fn failed_rpc(fault: Fault) -> RpcReply {
    RpcReply::failed(match fault {
        Fault::Error(code) => code,
        Fault::Hang => IoReturn::Timeout,
    })
}

/// The outcome a faulted `executeBooterLoad/Unload` reports. `mailbox0` keeps
/// the injected code where one exists, so the failure is readable in
/// `NVGspControl-sr-unload-booter-mbox0`; a hang leaves it at 0.
fn failed_booter(fault: Fault) -> BooterOutcome {
    BooterOutcome {
        ok: false,
        mailbox0: match fault {
            Fault::Error(code) => code.raw(),
            Fault::Hang => 0,
        },
        stage: 4,
    }
}

/// `Bar0Io` mock.
#[derive(Debug)]
pub struct MockMmio {
    pub rec: Recorder,
    /// The shared fault table (empty unless a test configures it).
    pub faults: Faults,
    /// Returned by `map_bar0`.
    pub bar0_present: bool,
    /// Register file; missing offsets read 0.
    pub regs: BTreeMap<u32, u32>,
    pub write_ok: bool,
    pub pulse_ok: bool,
    pub falcon_poll_ok: bool,
    pub sec2_poll_ok: bool,
}

impl Default for MockMmio {
    fn default() -> Self {
        MockMmio {
            rec: Recorder::default(),
            faults: Faults::default(),
            bar0_present: true,
            regs: BTreeMap::new(),
            write_ok: true,
            pulse_ok: true,
            falcon_poll_ok: true,
            sec2_poll_ok: true,
        }
    }
}

impl Mmio for MockMmio {
    fn map_bar0(&mut self) -> bool {
        let mut ok = self.bar0_present;
        if let Some(fault) = self.faults.take(Method::MapBar0) {
            self.rec.push(Event::Fault {
                method: Method::MapBar0,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::MapBar0 { ok });
        ok
    }

    fn release_bar0(&mut self) {
        self.rec.push(Event::ReleaseBar0);
    }

    fn read32(&mut self, offset: u32) -> Option<u32> {
        if let Some(fault) = self.faults.take(Method::Read32) {
            self.rec.push(Event::Fault {
                method: Method::Read32,
                fault,
            });
            return match fault {
                // A hung register still reads; it just never becomes the value
                // the caller is waiting for.
                Fault::Hang => {
                    self.rec.push(Event::Read32 { offset, value: 0 });
                    Some(0)
                }
                // A failed read produces no value at all, like the C++ `false`
                // return, so there is no `Read32` event to report.
                Fault::Error(_) => None,
            };
        }
        let value = self.regs.get(&offset).copied().unwrap_or(0);
        self.rec.push(Event::Read32 { offset, value });
        Some(value)
    }

    fn write32(&mut self, offset: u32, value: u32) -> bool {
        let mut ok = self.write_ok;
        if let Some(fault) = self.faults.take(Method::Write32) {
            self.rec.push(Event::Fault {
                method: Method::Write32,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::Write32 { offset, value, ok });
        ok
    }

    fn reset_pulse(&mut self, ctrl: u32, reset: u32, hold_us: u32) -> bool {
        let mut ok = self.pulse_ok;
        if let Some(fault) = self.faults.take(Method::ResetPulse) {
            self.rec.push(Event::Fault {
                method: Method::ResetPulse,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::ResetPulse {
            ctrl,
            reset,
            hold_us,
            ok,
        });
        ok
    }

    fn falcon_poll(
        &mut self,
        reg: u32,
        mask: u32,
        value: u32,
        timeout_us: u32,
        delay_us: u32,
    ) -> bool {
        let mut ok = self.falcon_poll_ok;
        if let Some(fault) = self.faults.take(Method::FalconPoll) {
            self.rec.push(Event::Fault {
                method: Method::FalconPoll,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::FalconPoll {
            reg,
            mask,
            value,
            timeout_us,
            delay_us,
            ok,
        });
        ok
    }

    fn sec2_poll(
        &mut self,
        reg: u32,
        mask: u32,
        value: u32,
        timeout_us: u32,
        delay_us: u32,
    ) -> bool {
        let mut ok = self.sec2_poll_ok;
        if let Some(fault) = self.faults.take(Method::Sec2Poll) {
            self.rec.push(Event::Fault {
                method: Method::Sec2Poll,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::Sec2Poll {
            reg,
            mask,
            value,
            timeout_us,
            delay_us,
            ok,
        });
        ok
    }
}

/// GSP RPC mock with per-call reply queues.
#[derive(Debug)]
pub struct MockRpc {
    pub rec: Recorder,
    pub faults: Faults,
    pub user_rpc: VecDeque<RpcReply>,
    pub default_user_rpc: RpcReply,
    pub user_rpc_large: VecDeque<RpcReply>,
    pub default_user_rpc_large: RpcReply,
    pub sr_ctrl: VecDeque<u32>,
    pub default_sr_ctrl: u32,
}

impl Default for MockRpc {
    fn default() -> Self {
        MockRpc {
            rec: Recorder::default(),
            faults: Faults::default(),
            user_rpc: VecDeque::new(),
            default_user_rpc: RpcReply::ok(),
            user_rpc_large: VecDeque::new(),
            default_user_rpc_large: RpcReply::ok(),
            sr_ctrl: VecDeque::new(),
            default_sr_ctrl: 0,
        }
    }
}

impl Rpc for MockRpc {
    fn user_rpc(&mut self, function: u32, payload: &[u8]) -> RpcReply {
        let mut reply = self.user_rpc.pop_front().unwrap_or(self.default_user_rpc);
        if let Some(fault) = self.faults.take(Method::UserRpc) {
            self.rec.push(Event::Fault {
                method: Method::UserRpc,
                fault,
            });
            reply = failed_rpc(fault);
        }
        self.rec.push(Event::UserRpc {
            function,
            payload: payload.to_vec(),
            status: reply.status,
            result: reply.result,
        });
        reply
    }

    fn user_rpc_large(&mut self, function: u32, payload: &[u8]) -> RpcReply {
        let mut reply = self
            .user_rpc_large
            .pop_front()
            .unwrap_or(self.default_user_rpc_large);
        if let Some(fault) = self.faults.take(Method::UserRpcLarge) {
            self.rec.push(Event::Fault {
                method: Method::UserRpcLarge,
                fault,
            });
            reply = failed_rpc(fault);
        }
        self.rec.push(Event::UserRpcLarge {
            function,
            payload: payload.to_vec(),
            status: reply.status,
            result: reply.result,
        });
        reply
    }

    fn sr_ctrl(&mut self, client: u32, object: u32, cmd: u32, params: &[u8]) -> u32 {
        let _ = (client, object);
        let mut status = self.sr_ctrl.pop_front().unwrap_or(self.default_sr_ctrl);
        if let Some(fault) = self.faults.take(Method::SrCtrl) {
            self.rec.push(Event::Fault {
                method: Method::SrCtrl,
                fault,
            });
            status = match fault {
                Fault::Error(code) => code.raw(),
                Fault::Hang => u32::MAX,
            };
        }
        self.rec.push(Event::SrCtrl {
            cmd,
            params: params.to_vec(),
            status,
        });
        status
    }
}

/// VRAM copy / RAMIN mock.
#[derive(Debug)]
pub struct MockVram {
    pub rec: Recorder,
    pub faults: Faults,
    pub save_ok: bool,
    /// Size of a *successful* copy; `saved_bytes()` reports this only after
    /// `save()` returned true.
    pub save_bytes: u64,
    last_saved_bytes: u64,
    pub restore: RestoreOutcome,
    pub access_ok: bool,
    pub fbsr_pages_ok: bool,
    pub kce_ready: bool,
    pub drain_ok: bool,
}

impl Default for MockVram {
    fn default() -> Self {
        MockVram {
            rec: Recorder::default(),
            faults: Faults::default(),
            save_ok: true,
            save_bytes: 0,
            last_saved_bytes: 0,
            restore: RestoreOutcome {
                restored: true,
                skipped: 0,
            },
            access_ok: true,
            fbsr_pages_ok: true,
            kce_ready: true,
            drain_ok: true,
        }
    }
}

impl VramStore for MockVram {
    fn save(&mut self, need_gr: bool, client_only: bool) -> bool {
        // `if (!drainEnginesLocked() && needGr) return false;` — the drain is
        // attempted either way, only its failure is fatal when GR is needed.
        let drained = self.drain_engines();
        let mut ok = self.save_ok && (!need_gr || drained);
        if let Some(fault) = self.faults.take(Method::Save) {
            self.rec.push(Event::Fault {
                method: Method::Save,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::Save {
            need_gr,
            client_only,
            ok,
        });
        // `vramSavedBytes_` is the size of the copy that exists, so a failed
        // save leaves zero: a "failed copy with 2 MiB saved" is not a state the
        // driver can be in.
        self.last_saved_bytes = if ok { self.save_bytes } else { 0 };
        ok
    }

    fn restore(&mut self, allow_skipped: bool) -> RestoreOutcome {
        let mut outcome = self.restore;
        if let Some(fault) = self.faults.take(Method::Restore) {
            self.rec.push(Event::Fault {
                method: Method::Restore,
                fault,
            });
            outcome = RestoreOutcome {
                restored: false,
                skipped: 0,
            };
        }
        self.rec.push(Event::Restore {
            allow_skipped,
            restored: outcome.restored,
            skipped: outcome.skipped,
        });
        outcome
    }

    fn free_saved(&mut self) {
        self.rec.push(Event::FreeSaved);
    }

    fn saved_bytes(&self) -> u64 {
        self.last_saved_bytes
    }

    fn access(&mut self, offset: u64, words: u32, write: bool) -> bool {
        let mut ok = self.access_ok;
        if let Some(fault) = self.faults.take(Method::Access) {
            self.rec.push(Event::Fault {
                method: Method::Access,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::VramAccess {
            offset,
            words,
            write,
            ok,
        });
        ok
    }

    fn fbsr_pages(&mut self, pages: u32) -> Option<Vec<u64>> {
        let mut ok = self.fbsr_pages_ok;
        if let Some(fault) = self.faults.take(Method::FbsrPages) {
            self.rec.push(Event::Fault {
                method: Method::FbsrPages,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::FbsrPages { pages, ok });
        ok.then(|| (0..pages).map(|i| 0x1000 + u64::from(i)).collect())
    }

    fn kce_ready(&mut self) -> bool {
        let mut ready = self.kce_ready;
        if let Some(fault) = self.faults.take(Method::KceReady) {
            self.rec.push(Event::Fault {
                method: Method::KceReady,
                fault,
            });
            ready = false;
        }
        self.rec.push(Event::KceReady { ready });
        ready
    }

    fn drain_engines(&mut self) -> bool {
        let mut ok = self.drain_ok;
        if let Some(fault) = self.faults.take(Method::DrainEngines) {
            self.rec.push(Event::Fault {
                method: Method::DrainEngines,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::DrainEngines { ok });
        ok
    }

    fn thaw(&mut self) {
        self.rec.push(Event::Thaw);
    }
}

/// Firmware/booter mock.
#[derive(Debug)]
pub struct MockBooter {
    pub rec: Recorder,
    pub faults: Faults,
    pub unload_ready: bool,
    pub stage_buffers: VecDeque<Option<u64>>,
    pub default_stage_bus: Option<u64>,
    pub boot0: Option<u32>,
    pub vbios: VbiosPrep,
    pub gsp_reset_ok: bool,
    pub fwsec: FwsecOutcome,
    pub sec2: VecDeque<Sec2Outcome>,
    pub default_sec2: Sec2Outcome,
    pub unload: VecDeque<BooterOutcome>,
    pub default_unload: BooterOutcome,
    pub load: VecDeque<BooterOutcome>,
    pub default_load: BooterOutcome,
    pub app_version: u32,
    pub riscv: bool,
    pub boot: VecDeque<bool>,
    pub default_boot: bool,
    pub restage: bool,
    pub restore_queues: bool,
}

/// A SEC2 outcome that reports every step as having worked.
pub fn sec2_ok() -> Sec2Outcome {
    Sec2Outcome {
        pulse: true,
        idle_write: true,
        poll: true,
        bcr: 1,
        read: true,
        boot: true,
    }
}

impl Default for MockBooter {
    fn default() -> Self {
        MockBooter {
            rec: Recorder::default(),
            faults: Faults::default(),
            unload_ready: true,
            stage_buffers: VecDeque::new(),
            default_stage_bus: Some(0xdead_0000),
            boot0: Some(0x0300_0000),
            vbios: VbiosPrep {
                rom_shadow: 0x1234_0000,
                rom_shadow_ok: true,
                ok: true,
                dma_image_size: 0x1000,
                boot0: 0x0300_0000,
                gsp_fuse: 3,
            },
            gsp_reset_ok: true,
            fwsec: FwsecOutcome {
                staged: true,
                scratch: 0,
            },
            sec2: VecDeque::new(),
            default_sec2: sec2_ok(),
            unload: VecDeque::new(),
            default_unload: BooterOutcome {
                ok: true,
                mailbox0: 0,
                stage: 7,
            },
            load: VecDeque::new(),
            default_load: BooterOutcome {
                ok: true,
                mailbox0: 0,
                stage: 7,
            },
            app_version: 0x0300_0000,
            riscv: true,
            boot: VecDeque::new(),
            default_boot: true,
            restage: true,
            restore_queues: true,
        }
    }
}

impl Booter for MockBooter {
    fn unload_ready(&mut self) -> bool {
        let mut ready = self.unload_ready;
        if let Some(fault) = self.faults.take(Method::UnloadReady) {
            self.rec.push(Event::Fault {
                method: Method::UnloadReady,
                fault,
            });
            ready = false;
        }
        self.rec.push(Event::UnloadReady { ready });
        ready
    }

    fn stage_sr_buffers(&mut self, plan: &SrStagePlan) -> Option<u64> {
        let mut meta_bus = self
            .stage_buffers
            .pop_front()
            .unwrap_or(self.default_stage_bus);
        if let Some(fault) = self.faults.take(Method::StageSrBuffers) {
            self.rec.push(Event::Fault {
                method: Method::StageSrBuffers,
                fault,
            });
            meta_bus = None;
        }
        self.rec.push(Event::StageSrBuffers {
            plan: *plan,
            meta_bus,
        });
        meta_bus
    }

    fn read_boot0(&mut self) -> Option<u32> {
        let mut boot0 = self.boot0;
        if let Some(fault) = self.faults.take(Method::ReadBoot0) {
            self.rec.push(Event::Fault {
                method: Method::ReadBoot0,
                fault,
            });
            boot0 = None;
        }
        self.rec.push(Event::ReadBoot0 { boot0 });
        boot0
    }

    fn prepare_vbios(&mut self) -> VbiosPrep {
        let mut prep = self.vbios;
        if let Some(fault) = self.faults.take(Method::PrepareVbios) {
            self.rec.push(Event::Fault {
                method: Method::PrepareVbios,
                fault,
            });
            prep.ok = false;
            prep.rom_shadow_ok = false;
        }
        self.rec.push(Event::PrepareVbios(prep));
        prep
    }

    fn gsp_falcon_reset(&mut self, boot0: u32) -> bool {
        let mut ok = self.gsp_reset_ok;
        if let Some(fault) = self.faults.take(Method::GspFalconReset) {
            self.rec.push(Event::Fault {
                method: Method::GspFalconReset,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::GspFalconReset { boot0, ok });
        ok
    }

    fn fwsec_sb(&mut self, dma_image_size: u32) -> FwsecOutcome {
        let mut outcome = self.fwsec;
        if let Some(fault) = self.faults.take(Method::FwsecSb) {
            self.rec.push(Event::Fault {
                method: Method::FwsecSb,
                fault,
            });
            outcome = FwsecOutcome {
                staged: false,
                scratch: u32::MAX,
            };
        }
        self.rec.push(Event::FwsecSb {
            dma_image_size,
            staged: outcome.staged,
            scratch: outcome.scratch,
        });
        outcome
    }

    fn sec2_sequence(&mut self, boot0: u32, enabled: bool) -> Sec2Outcome {
        let mut outcome = if enabled {
            self.sec2.pop_front().unwrap_or(self.default_sec2)
        } else {
            Sec2Outcome::default()
        };
        if let Some(fault) = self.faults.take(Method::Sec2Sequence) {
            self.rec.push(Event::Fault {
                method: Method::Sec2Sequence,
                fault,
            });
            outcome = Sec2Outcome::default();
        }
        let _ = boot0;
        self.rec.push(Event::Sec2 { enabled, outcome });
        outcome
    }

    fn execute_booter_unload(&mut self, sr_meta_bus: u64) -> BooterOutcome {
        let mut outcome = self.unload.pop_front().unwrap_or(self.default_unload);
        if let Some(fault) = self.faults.take(Method::ExecuteBooterUnload) {
            self.rec.push(Event::Fault {
                method: Method::ExecuteBooterUnload,
                fault,
            });
            outcome = failed_booter(fault);
        }
        let _ = sr_meta_bus;
        self.rec.push(Event::ExecuteBooterUnload {
            ok: outcome.ok,
            mailbox0: outcome.mailbox0,
            stage: outcome.stage,
        });
        outcome
    }

    fn execute_booter_load(&mut self, sr_meta_bus: u64) -> BooterOutcome {
        let mut outcome = self.load.pop_front().unwrap_or(self.default_load);
        if let Some(fault) = self.faults.take(Method::ExecuteBooterLoad) {
            self.rec.push(Event::Fault {
                method: Method::ExecuteBooterLoad,
                fault,
            });
            outcome = failed_booter(fault);
        }
        let _ = sr_meta_bus;
        self.rec.push(Event::ExecuteBooterLoad {
            ok: outcome.ok,
            mailbox0: outcome.mailbox0,
            stage: outcome.stage,
        });
        outcome
    }

    fn app_version(&mut self) -> u32 {
        self.rec.push(Event::AppVersion {
            version: self.app_version,
        });
        self.app_version
    }

    fn riscv_active(&mut self) -> bool {
        let mut active = self.riscv;
        if let Some(fault) = self.faults.take(Method::RiscvActive) {
            self.rec.push(Event::Fault {
                method: Method::RiscvActive,
                fault,
            });
            active = false;
        }
        self.rec.push(Event::RiscvActive { active });
        active
    }

    fn execute_boot(&mut self) -> bool {
        let mut ok = self.boot.pop_front().unwrap_or(self.default_boot);
        if let Some(fault) = self.faults.take(Method::ExecuteBoot) {
            self.rec.push(Event::Fault {
                method: Method::ExecuteBoot,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::ExecuteBoot { ok });
        ok
    }

    fn restage(&mut self) -> bool {
        let mut ok = self.restage;
        if let Some(fault) = self.faults.take(Method::Restage) {
            self.rec.push(Event::Fault {
                method: Method::Restage,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::Restage { ok });
        ok
    }

    fn restore_queues(&mut self) -> bool {
        let mut ok = self.restore_queues;
        if let Some(fault) = self.faults.take(Method::RestoreQueues) {
            self.rec.push(Event::Fault {
                method: Method::RestoreQueues,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::RestoreQueues { ok });
        ok
    }

    fn set_sr_args(&mut self, on: bool) {
        self.rec.push(Event::SetSrArgs { on });
    }
}

/// PCIe mock.
#[derive(Debug)]
pub struct MockPcie {
    pub rec: Recorder,
    pub faults: Faults,
    pub flr_capable: bool,
    pub flr: HardwareReset,
    pub bus: HardwareReset,
    pub arm_ok: bool,
}

impl Default for MockPcie {
    fn default() -> Self {
        MockPcie {
            rec: Recorder::default(),
            faults: Faults::default(),
            flr_capable: true,
            flr: HardwareReset {
                applied: true,
                done: true,
                vendor_ok: true,
                bar_ok: true,
            },
            bus: HardwareReset {
                applied: true,
                done: true,
                vendor_ok: true,
                bar_ok: true,
            },
            arm_ok: true,
        }
    }
}

impl Pcie for MockPcie {
    fn flr_capable(&mut self) -> bool {
        let mut capable = self.flr_capable;
        if let Some(fault) = self.faults.take(Method::FlrCapable) {
            self.rec.push(Event::Fault {
                method: Method::FlrCapable,
                fault,
            });
            capable = false;
        }
        capable
    }

    fn flr(&mut self) -> HardwareReset {
        // `pciFlr()` returns before touching config space when its
        // preconditions fail, which is an all-default result.
        let capable = self.flr_capable();
        let mut reset = if capable {
            self.flr
        } else {
            HardwareReset::default()
        };
        if let Some(fault) = self.faults.take(Method::Flr) {
            self.rec.push(Event::Fault {
                method: Method::Flr,
                fault,
            });
            reset = failed_reset();
        }
        self.rec.push(Event::Flr(reset));
        reset
    }

    fn bus_reset(&mut self) -> HardwareReset {
        let mut reset = self.bus;
        if let Some(fault) = self.faults.take(Method::BusReset) {
            self.rec.push(Event::Fault {
                method: Method::BusReset,
                fault,
            });
            reset = failed_reset();
        }
        self.rec.push(Event::BusReset(reset));
        reset
    }

    fn arm_interrupts(&mut self) -> bool {
        let mut ok = self.arm_ok;
        if let Some(fault) = self.faults.take(Method::ArmInterrupts) {
            self.rec.push(Event::Fault {
                method: Method::ArmInterrupts,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::ArmInterrupts { ok });
        ok
    }

    fn drop_interrupts(&mut self) {
        self.rec.push(Event::DropInterrupts);
    }

    fn ensure_bus_master(&mut self) {
        self.rec.push(Event::BusMasterEnable);
    }
}

/// Driver-side action mock.
#[derive(Debug)]
pub struct MockGpu {
    pub rec: Recorder,
    pub faults: Faults,
    pub channels_freed: u32,
    pub polls: VecDeque<PollReport>,
    pub default_poll: PollReport,
    pub modeset_code: u32,
    pub resume_call_enters: bool,
}

impl Default for MockGpu {
    fn default() -> Self {
        MockGpu {
            rec: Recorder::default(),
            faults: Faults::default(),
            channels_freed: 0,
            polls: VecDeque::new(),
            default_poll: PollReport {
                phase: 33,
                init_done: true,
            },
            modeset_code: 0,
            resume_call_enters: true,
        }
    }
}

impl Gpu for MockGpu {
    fn client_channels_teardown(&mut self) -> u32 {
        let mut freed = self.channels_freed;
        if let Some(fault) = self.faults.take(Method::ClientChannelsTeardown) {
            self.rec.push(Event::Fault {
                method: Method::ClientChannelsTeardown,
                fault,
            });
            // The call has no error channel: a failed teardown is "freed
            // nothing", which is the only thing the C++ can observe.
            freed = 0;
        }
        self.rec.push(Event::ClientChannelsTeardown { freed });
        freed
    }

    fn client_channels_drop(&mut self) {
        self.rec.push(Event::ClientChannelsDrop);
    }

    fn video_drop(&mut self) {
        self.rec.push(Event::VideoDrop);
    }

    fn arena_drop_all(&mut self, keep_contexts: bool) {
        self.rec.push(Event::ArenaDropAll { keep_contexts });
    }

    fn note_gpu_event(&mut self, what: &str) {
        self.rec.push(Event::NoteGpuEvent(what.to_string()));
    }

    fn stall_reset(&mut self) {
        self.rec.push(Event::StallReset);
    }

    fn dp_set_power(&mut self, on: bool) {
        self.rec.push(Event::DpSetPower { on });
    }

    fn enter_resume_call(&mut self) -> bool {
        let mut ok = self.resume_call_enters;
        if let Some(fault) = self.faults.take(Method::EnterResumeCall) {
            self.rec.push(Event::Fault {
                method: Method::EnterResumeCall,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::EnterResumeCall { ok });
        ok
    }

    fn poll_status(&mut self) -> PollReport {
        let mut report = self.polls.pop_front().unwrap_or(self.default_poll);
        if let Some(fault) = self.faults.take(Method::PollStatus) {
            self.rec.push(Event::Fault {
                method: Method::PollStatus,
                fault,
            });
            // Never 32/33 and never `initDone_`: the chain stopped answering.
            report = PollReport {
                phase: 27,
                init_done: false,
            };
        }
        self.rec.push(Event::PollStatus {
            phase: report.phase,
            init_done: report.init_done,
        });
        report
    }

    fn modeset_head0(&mut self) -> u32 {
        let mut code = self.modeset_code;
        if let Some(fault) = self.faults.take(Method::ModesetHead0) {
            self.rec.push(Event::Fault {
                method: Method::ModesetHead0,
                fault,
            });
            code = match fault {
                Fault::Error(code) => code.raw(),
                Fault::Hang => u32::MAX,
            };
        }
        self.rec.push(Event::Modeset { code });
        code
    }

    fn reset_done(&mut self, slot: usize, id: u64) {
        self.rec.push(Event::ResetDone { slot, id });
    }
}

/// Time / deferred-call mock.
#[derive(Debug)]
pub struct MockClock {
    pub rec: Recorder,
    pub faults: Faults,
    pub now_ns: u64,
    pub enter_delayed_ok: bool,
}

impl Default for MockClock {
    fn default() -> Self {
        MockClock {
            rec: Recorder::default(),
            faults: Faults::default(),
            now_ns: 1_000_000_000,
            enter_delayed_ok: true,
        }
    }
}

impl Clock for MockClock {
    fn uptime_ns(&mut self) -> u64 {
        self.rec.push(Event::UptimeNs { ns: self.now_ns });
        self.now_ns
    }

    fn sleep_ms(&mut self, ms: u32) {
        self.rec.push(Event::SleepMs { ms });
        self.now_ns = self.now_ns.wrapping_add(u64::from(ms) * 1_000_000);
    }

    fn sleep_us(&mut self, us: u32) {
        self.rec.push(Event::SleepUs { us });
        self.now_ns = self.now_ns.wrapping_add(u64::from(us) * 1_000);
    }

    fn enter_delayed(&mut self, call: CallId, delay_ns: u64) -> bool {
        let mut ok = self.enter_delayed_ok;
        if let Some(fault) = self.faults.take(Method::EnterDelayed) {
            self.rec.push(Event::Fault {
                method: Method::EnterDelayed,
                fault,
            });
            ok = false;
        }
        self.rec.push(Event::EnterDelayed { call, delay_ns });
        ok
    }
}

/// `setProperty` mock.
#[derive(Debug, Default)]
pub struct MockProps {
    pub rec: Recorder,
}

impl Properties for MockProps {
    fn set(&mut self, key: &'static str, value: PropValue) {
        self.rec.push(Event::Property { key, value });
    }
}

/// One driver instance plus its mocks.
#[derive(Debug)]
pub struct Rig {
    log: Log,
    pub faults: Faults,
    pub mmio: MockMmio,
    pub rpc: MockRpc,
    pub vram: MockVram,
    pub booter: MockBooter,
    pub pcie: MockPcie,
    pub gpu: MockGpu,
    pub clock: MockClock,
    pub props: MockProps,
    pub state: State,
    pub nvram: Nvram,
}

impl Default for Rig {
    fn default() -> Self {
        Self::new()
    }
}

impl Rig {
    pub fn new() -> Self {
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        let rec = Recorder::new(log.clone());
        let faults = Faults::default();
        let mut rig = Rig {
            log,
            faults: faults.clone(),
            mmio: MockMmio::default(),
            rpc: MockRpc::default(),
            vram: MockVram::default(),
            booter: MockBooter::default(),
            pcie: MockPcie::default(),
            gpu: MockGpu::default(),
            clock: MockClock::default(),
            props: MockProps::default(),
            state: State::default(),
            nvram: Nvram::default(),
        };
        rig.mmio.rec = rec.clone();
        rig.mmio.faults = faults.clone();
        rig.rpc.rec = rec.clone();
        rig.rpc.faults = faults.clone();
        rig.vram.rec = rec.clone();
        rig.vram.faults = faults.clone();
        rig.booter.rec = rec.clone();
        rig.booter.faults = faults.clone();
        rig.pcie.rec = rec.clone();
        rig.pcie.faults = faults.clone();
        rig.gpu.rec = rec.clone();
        rig.gpu.faults = faults.clone();
        rig.clock.rec = rec.clone();
        rig.clock.faults = faults.clone();
        rig.props.rec = rec;
        rig
    }

    pub fn events(&self) -> Vec<Event> {
        self.log.borrow().clone()
    }

    pub fn actions(&self) -> Vec<Event> {
        actions(&self.events())
    }

    pub fn clear(&self) {
        self.log.borrow_mut().clear();
    }

    pub fn set_reg(&mut self, offset: u32, value: u32) {
        self.mmio.regs.insert(offset, value);
    }

    pub fn machine(&mut self) -> Machine<'_> {
        Machine {
            state: &mut self.state,
            nvram: &self.nvram,
            mmio: &mut self.mmio,
            rpc: &mut self.rpc,
            vram: &mut self.vram,
            booter: &mut self.booter,
            pcie: &mut self.pcie,
            gpu: &mut self.gpu,
            clock: &mut self.clock,
            props: &mut self.props,
        }
    }
}
