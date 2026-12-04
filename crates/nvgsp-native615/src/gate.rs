//! Runtime-wide admission gates, exactly as the native615 call sites test them.
//!
//! Every path repeats the same `&&` chain over `native615Ready_`,
//! `native615Busy_`, `native615Stopping_`, `sleeping_`, `resetBusy_`,
//! `gmcMmuFaultPending_`, `userRpcLatePending_`, `postInitPhase_ == 27` and the
//! reset generation. This module centralises that chain so the shim and the
//! tests cannot drift from it, and keeps the few places where the source
//! *omits* a term (notably `nativeControl615`, which does not test `stopping_`)
//! visibly different.

use crate::Return;
use crate::slot::ClientSlot;
use crate::stage::Stage;
use crate::{NATIVE_READY_PHASE, PROVEN_SEQUENCE};

/// The mutable runtime state the gates read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RuntimeGates {
    /// `native615Ready_`.
    pub ready: bool,
    /// `native615Busy_`.
    pub busy: bool,
    /// `native615Stopping_`.
    pub stopping: bool,
    /// `sleeping_`.
    pub sleeping: bool,
    /// `resetBusy_`.
    pub reset_busy: bool,
    /// `gmcMmuFaultPending_`.
    pub mmu_fault_pending: bool,
    /// `userRpcLatePending_`.
    pub user_rpc_late_pending: bool,
    /// `userRpcActive_`.
    pub user_rpc_active: bool,
    /// `userRpcOutstanding_`.
    pub user_rpc_outstanding: bool,
    /// `postInitPhase_`; only [`NATIVE_READY_PHASE`] (27) admits work.
    pub post_init_phase: u32,
    /// `gmcInitReady_`.
    pub gmc_init_ready: bool,
    /// `native615_->generation`.
    pub generation: u32,
    /// `resetGeneration()`.
    pub epoch: u32,
    /// `native615_->sequence`: proven compute submissions.
    pub sequence: u32,
    /// `native615_->provenNakBytes`: a NAK the root channel already ran.
    pub proven_nak_bytes: u32,
    /// `native615_->faultAttempted`: the large fault buffers were claimed.
    pub fault_attempted: bool,
}

impl RuntimeGates {
    /// A healthy, ready runtime in phase 27 with a matching generation.
    pub const fn ready_runtime() -> RuntimeGates {
        RuntimeGates {
            ready: true,
            busy: false,
            stopping: false,
            sleeping: false,
            reset_busy: false,
            mmu_fault_pending: false,
            user_rpc_late_pending: false,
            user_rpc_active: false,
            user_rpc_outstanding: false,
            post_init_phase: NATIVE_READY_PHASE,
            gmc_init_ready: true,
            generation: 7,
            epoch: 7,
            sequence: PROVEN_SEQUENCE,
            proven_nak_bytes: 4096,
            fault_attempted: true,
        }
    }

    /// The `healthy()` predicate shared by `initializeNative615`,
    /// `runClientGr615`, `nativeCompute615` and `recoverOwnedFault615`:
    /// no fault, no late reply, no reset, no sleep, not stopping, phase 27 and
    /// the same GPU epoch.
    pub const fn healthy(&self) -> bool {
        !self.mmu_fault_pending
            && !self.user_rpc_late_pending
            && !self.reset_busy
            && !self.sleeping
            && !self.stopping
            && self.post_init_phase == NATIVE_READY_PHASE
            && self.generation == self.epoch
    }

    /// `native615Ready_ && !native615Busy_ && healthy()`.
    pub const fn ready_for_client(&self) -> bool {
        self.ready && !self.busy && self.healthy()
    }

    /// The eight-term chain of `nativeIsolation615` operations 6, 8-13.
    ///
    /// `nativeIsolation615` also tests `userRpcActive_`/`userRpcOutstanding_`;
    /// the client dispatch path does not. They are only in this predicate.
    pub const fn isolation_ready(&self) -> bool {
        self.ready_for_client() && !self.user_rpc_active && !self.user_rpc_outstanding
    }

    /// `nativeControl615`'s predicate (0.180.164).
    ///
    /// Note the source does **not** test `native615Stopping_` here, and it
    /// requires a proven NAK and three proven computes.
    pub const fn native_control_ready(&self) -> bool {
        self.ready
            && !self.busy
            && self.gmc_init_ready
            && self.post_init_phase == NATIVE_READY_PHASE
            && !self.mmu_fault_pending
            && !self.user_rpc_late_pending
            && !self.user_rpc_active
            && !self.user_rpc_outstanding
            && !self.reset_busy
            && !self.sleeping
            && self.sequence >= PROVEN_SEQUENCE
            && self.proven_nak_bytes != 0
    }

    /// `clockSample615` adds one term: the fault buffers must already be
    /// claimed, because the clock request reuses `faultRequest`/`faultReply`.
    pub const fn clock_sample_ready(&self) -> bool {
        self.native_control_ready() && self.fault_attempted
    }

    /// `nativeRuntime615`'s staleness rule: a ready runtime is invalidated by
    /// a stop, sleep or reset in progress, a pending fault or a late reply.
    pub const fn runtime_needs_invalidation(&self) -> bool {
        self.ready
            && (self.stopping
                || self.sleeping
                || self.reset_busy
                || self.mmu_fault_pending
                || self.user_rpc_late_pending)
    }

    /// `snapshotNativeFault615()`'s precondition: stopping, no state, no
    /// registration, a different epoch or a released queue all fail closed.
    pub const fn fault_snapshot_allowed(&self, registered: bool, queue_bytes: u64) -> bool {
        !self.stopping && registered && self.generation == self.epoch && queue_bytes != 0
    }

    /// The generation test every client path performs.
    pub const fn generation_matches(&self) -> bool {
        self.generation == self.epoch
    }

    /// A copy with `ready` cleared, as the failure paths write it.
    pub const fn invalidated(mut self) -> RuntimeGates {
        self.ready = false;
        self
    }
}

/// One of the six `nativeClient615` operations.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClientOp {
    /// Operation 0: plain GR client.
    Create,
    /// Operation 3: GR client with the caller buffer.
    CreateUserBuffer,
    /// Operation 1: destroy, also used by close.
    Destroy,
    /// Operation 2: read stage/status/live.
    Query,
    /// Operation 4: open/bind an NVDEC0/NVENC0 channel.
    VideoOpen,
    /// Operation 5: submit on that channel.
    VideoSubmit,
}

/// What the caller knows about the connection and its slot.
#[derive(Clone, Copy, Debug)]
pub struct ClientView<'a> {
    /// `clientGrs[ownedSlot]`, if the connection owns one.
    pub slot: Option<&'a ClientSlot>,
    /// `anyOwned615()`.
    pub any_owned: bool,
}

/// The outer `nativeClient615` gate, before `nativeIsolation615` runs.
///
/// This is only the owner/slot half. The runtime half is
/// [`RuntimeGates::isolation_ready`] and the per-transaction half is
/// [`teardown_gate`] / [`video_gate`] / [`cancel_gate`] / [`recovery_gate`].
pub fn client_gate(op: ClientOp, view: ClientView<'_>) -> Result<(), Return> {
    match op {
        ClientOp::Create | ClientOp::CreateUserBuffer => {
            if view.slot.is_some() {
                Err(Return::Busy)
            } else {
                Ok(())
            }
        }
        ClientOp::Destroy => {
            let Some(slot) = view.slot else {
                return Err(if view.any_owned {
                    Return::NotPermitted
                } else {
                    Return::NotFound
                });
            };
            // A verified, already-completed teardown is idempotent in the
            // source: the outer returns success when tornDown && stage 13.
            if slot.torn_down && matches!(slot.stage, Stage::TeardownComplete) && slot.status == 0 {
                return Ok(());
            }
            if !slot.attempted || !slot.live || slot.torn_down {
                return Err(Return::NotReady);
            }
            Ok(())
        }
        ClientOp::Query => {
            if view.slot.is_some() {
                Ok(())
            } else {
                Err(Return::NotFound)
            }
        }
        ClientOp::VideoOpen | ClientOp::VideoSubmit => match view.slot {
            Some(slot) if slot.user_buffer => Ok(()),
            Some(_) => Err(Return::NotFound),
            None => Err(Return::NotFound),
        },
    }
}

/// The result code for an operation whose isolation record was already
/// attempted: passed means success, anything else is not retried.
pub const fn attempted_result(attempted: bool, passed: bool) -> Return {
    if attempted && passed {
        Return::Success
    } else {
        Return::NotReady
    }
}

/// `nativeIsolation615` operations 8-13: may a client setup start?
pub fn isolation_gate(
    gates: &RuntimeGates,
    client_attempted: bool,
    isolation_attempted: bool,
    recovery_attempted: bool,
    touch_only: bool,
) -> Result<(), Return> {
    if client_attempted {
        return Err(Return::NotReady);
    }
    if !gates.isolation_ready()
        || isolation_attempted
        || recovery_attempted
        || (touch_only && gates.sequence < 1)
        || (!touch_only && (gates.sequence < PROVEN_SEQUENCE || gates.proven_nak_bytes == 0))
    {
        return Err(Return::NotReady);
    }
    Ok(())
}

/// `nativeIsolation615` operation 7: may this live client be torn down?
pub fn teardown_gate(gates: &RuntimeGates, slot: &ClientSlot) -> Result<(), Return> {
    if slot.torn_down && matches!(slot.stage, Stage::TeardownComplete) && slot.status == 0 {
        return Ok(());
    }
    if !slot.attempted || !slot.live || slot.torn_down || !gates.ready_for_client() {
        return Err(Return::NotReady);
    }
    Ok(())
}

/// `nativeIsolation615` operations 16/17: video open/submit in an owned client.
pub fn video_gate(gates: &RuntimeGates, slot: &ClientSlot) -> Result<(), Return> {
    if !slot.attempted || !slot.live || slot.torn_down || !gates.isolation_ready() {
        return Err(Return::NotReady);
    }
    Ok(())
}

/// `nativeIsolation615` operation 14: cancel a failed negative client's
/// replayable faults.
///
/// The source requires stage 7 exactly: the NAK submission that faults never
/// reached `step(8)`.
pub fn cancel_gate(gates: &RuntimeGates, slot: &ClientSlot) -> Result<(), Return> {
    if !slot.attempted
        || !slot.mode.negative
        || !slot.mode.external
        || slot.passed
        || !matches!(slot.stage, Stage::SetupHostFence)
        || slot.cancel_channel
        || gates.busy
        || !gates.healthy()
        || gates.user_rpc_active
        || gates.user_rpc_outstanding
    {
        return Err(Return::NotReady);
    }
    Ok(())
}

/// `nativeIsolation615` operation 15: post-cancel recovery of an owned client.
///
/// `attributed` is the strict single-RC pairing of
/// [`crate::fault::FaultTracker::attributed_cancel`]. An unattributed pending
/// MMU notice blocks the recovery, which is how a fault from another process
/// can never be cleared here.
pub fn recovery_gate(
    gates: &RuntimeGates,
    slot: &ClientSlot,
    attributed: bool,
) -> Result<(), Return> {
    if !slot.attempted
        || !slot.cancelled
        || gates.busy
        || gates.stopping
        || gates.sleeping
        || gates.reset_busy
        || (gates.mmu_fault_pending && !attributed)
        || gates.user_rpc_late_pending
        || gates.user_rpc_active
        || gates.user_rpc_outstanding
        || !gates.generation_matches()
    {
        return Err(Return::NotReady);
    }
    Ok(())
}

/// `nativeIsolation615` operation 3 inputs for the owned full recovery.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OwnedRecoveryState {
    /// `s->recovery.attempted`.
    pub recovery_attempted: bool,
    /// `s->faultRegistered`.
    pub fault_registered: bool,
    /// `p.attempted`.
    pub isolation_attempted: bool,
    /// `p.passed`.
    pub isolation_passed: bool,
    /// `p.mode` must be 2 (read-only denial) or 5 (cross-VAS denial).
    pub mode: u8,
    /// `p.stage` must be 3 (the isolation stage namespace, not [`Stage`]).
    pub stage: u32,
    /// `p.objectCount` must be 20.
    pub object_count: u32,
    /// `p.freedCount` must be 0.
    pub freed_count: u32,
}

/// `nativeIsolation615` operation 3: the full owned-fault recovery.
///
/// This one runs with `native615Ready_ == false` (the fault invalidated the
/// runtime); every other client gate requires it true.
pub fn owned_recovery_gate(gates: &RuntimeGates, state: OwnedRecoveryState) -> Result<(), Return> {
    if state.recovery_attempted
        || gates.busy
        || gates.stopping
        || gates.sleeping
        || gates.reset_busy
        || gates.user_rpc_late_pending
        || gates.user_rpc_active
        || gates.user_rpc_outstanding
        || !gates.gmc_init_ready
        || gates.post_init_phase != NATIVE_READY_PHASE
        || !gates.generation_matches()
        || !state.fault_registered
        || !gates.mmu_fault_pending
        || gates.ready
        || !state.isolation_attempted
        || state.isolation_passed
        || !(state.mode == 2 || state.mode == 5)
        || state.stage != 3
        || state.object_count != 20
        || state.freed_count != 0
    {
        return Err(Return::NotReady);
    }
    Ok(())
}

/// `nativeClient615` operation 5, `nativeIsolation615` operation 17: the
/// owner's own dispatch precondition.
pub fn dispatch_gate(gates: &RuntimeGates, slot: &ClientSlot) -> Result<(), Return> {
    if !slot.dispatchable()
        || slot.user_va == 0
        || !gates.ready
        || gates.busy
        || !gates.healthy()
        || !gates.generation_matches()
    {
        return Err(Return::NotReady);
    }
    Ok(())
}

/// The op-13 refusal rule (0.180.127): a GSP-RM or VRAM refusal that costs
/// only this slot instead of invalidating every other process.
///
/// `status` is the recorded GSP status; NV_STATUS values are below 0x10000,
/// while an IOReturn has the 0xe000_xxxx shape.
pub fn refused_slot_is_local(result: Return, status: u32, gates: &RuntimeGates) -> bool {
    !result.is_success()
        && ((status != 0 && status < 0x1_0000)
            || matches!(result, Return::NoMemory | Return::NoSpace))
        && gates.healthy()
}

/// The native runtime's fence/counter/PTE observation (`nativeRuntime615`
/// operation 0, second connection).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Observation {
    /// `postInitPhase_ == 27` and the PRAMIN reads all succeeded.
    pub readable: bool,
    /// `native615_->generation == resetGeneration()`.
    pub generation_ok: bool,
    /// `native615_->firstGrPteAddress != 0`.
    pub gr_pte_address: u64,
    /// HOST fence at `gpfifo + 0xe00`.
    pub fence: u32,
    /// GET/PUT at `userd + 0x88`.
    pub counters: u64,
    /// The PTE value at `firstGrPteAddress`.
    pub gr_pte: u64,
    /// The high word of `instance + 0xf0` (RAMFC config).
    pub ramfc_high: u32,
}

/// The owned values a re-read must equal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ExpectedObservation {
    pub fence: u32,
    pub put: u32,
    pub gr_pte: u64,
}

/// Result of comparing an observation with the owned values.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ObservationVerdict {
    /// Every value equals what the bootstrap observed.
    Consistent,
    /// The runtime must be invalidated with `kIOReturnIOError`.
    Invalidated,
}

impl Observation {
    /// Apply `nativeRuntime615`'s exact comparison.
    ///
    /// The counter word packs GET in the low half and PUT in the high half;
    /// both must equal the owned PUT. RAMFC bit 8 (`0x100` in the high word)
    /// means the channel's privilege changed, which is a failure.
    pub const fn check(&self, expected: &ExpectedObservation) -> ObservationVerdict {
        let low = self.counters as u32;
        let high = (self.counters >> 32) as u32;
        if self.readable
            && self.generation_ok
            && self.gr_pte_address != 0
            && self.fence == expected.fence
            && low == expected.put
            && high == expected.put
            && self.gr_pte == expected.gr_pte
            && (self.ramfc_high & 0x100) == 0
        {
            ObservationVerdict::Consistent
        } else {
            ObservationVerdict::Invalidated
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slot::ClientSlot;

    #[test]
    fn healthy_requires_every_term() {
        let mut g = RuntimeGates::ready_runtime();
        assert!(g.healthy());
        g.post_init_phase = 26;
        assert!(!g.healthy());
        g.post_init_phase = NATIVE_READY_PHASE;
        g.stopping = true;
        assert!(!g.healthy());
        assert!(g.runtime_needs_invalidation());
    }

    #[test]
    fn control_gate_ignores_stopping_like_the_source() {
        let mut g = RuntimeGates::ready_runtime();
        g.stopping = true;
        assert!(g.native_control_ready());
        assert!(!g.isolation_ready());
        g.sequence = 2;
        assert!(!g.native_control_ready());
    }

    #[test]
    fn query_has_no_runtime_gate() {
        let slot = ClientSlot::empty();
        assert_eq!(
            client_gate(
                ClientOp::Query,
                ClientView {
                    slot: Some(&slot),
                    any_owned: true
                }
            ),
            Ok(())
        );
        assert_eq!(
            client_gate(
                ClientOp::Query,
                ClientView {
                    slot: None,
                    any_owned: false
                }
            ),
            Err(Return::NotFound)
        );
    }
}
