//! Runtime gate table: generation mismatch, readiness, idempotent teardown,
//! cancel stage rule, owned recovery and the native runtime observation.

use nvgsp_native615::{
    ClientMode, ClientSlot, ExpectedObservation, Observation, ObservationVerdict,
    OwnedRecoveryState, Return, RuntimeGates, Stage, attempted_result, cancel_gate, dispatch_gate,
    isolation_gate, owned_recovery_gate, recovery_gate, refused_slot_is_local, teardown_gate,
    video_gate,
};

fn live_slot() -> ClientSlot {
    let mut slot = ClientSlot::empty();
    slot.attempted = true;
    slot.live = true;
    slot.gr_scheduled = true;
    slot.gr_fence = 0x6150_c3a1;
    slot.passed = true;
    slot.stage = Stage::SetupComplete;
    slot.user_buffer = true;
    slot.user_va = 0x8000_0000;
    slot.user_next_va = 0x8000_0000 + 0x1_0000;
    slot
}

#[test]
fn generation_mismatch_closes_every_client_gate() {
    let mut gates = RuntimeGates::ready_runtime();
    gates.generation = gates.epoch + 1;
    assert!(!gates.generation_matches());
    let slot = live_slot();
    assert!(!gates.healthy());
    assert_eq!(
        isolation_gate(&gates, false, false, false, false),
        Err(Return::NotReady)
    );
    assert_eq!(teardown_gate(&gates, &slot), Err(Return::NotReady));
    assert_eq!(video_gate(&gates, &slot), Err(Return::NotReady));
    assert_eq!(dispatch_gate(&gates, &slot), Err(Return::NotReady));
    let mut negative = slot;
    negative.mode = ClientMode::for_operation(12);
    negative.stage = Stage::SetupHostFence;
    assert_eq!(cancel_gate(&gates, &negative), Err(Return::NotReady));
}

#[test]
fn isolation_gate_needs_proof_of_three_computes() {
    let mut gates = RuntimeGates::ready_runtime();
    assert_eq!(isolation_gate(&gates, false, false, false, false), Ok(()));
    assert_eq!(
        isolation_gate(&gates, false, false, false, true),
        Ok(()),
        "touch-only needs one proven compute"
    );
    gates.sequence = 2;
    assert_eq!(
        isolation_gate(&gates, false, false, false, false),
        Err(Return::NotReady)
    );
    gates.sequence = 1;
    assert_eq!(isolation_gate(&gates, false, false, false, true), Ok(()));
    gates.sequence = 0;
    assert_eq!(
        isolation_gate(&gates, false, false, false, true),
        Err(Return::NotReady)
    );
    let gates = RuntimeGates::ready_runtime();
    assert_eq!(
        isolation_gate(&gates, true, false, false, false),
        Err(Return::NotReady)
    );
    assert_eq!(
        isolation_gate(&gates, false, true, false, false),
        Err(Return::NotReady)
    );
    assert_eq!(
        isolation_gate(&gates, false, false, true, false),
        Err(Return::NotReady)
    );
    let mut no_nak = gates;
    no_nak.proven_nak_bytes = 0;
    assert_eq!(
        isolation_gate(&no_nak, false, false, false, false),
        Err(Return::NotReady)
    );
}

#[test]
fn attempted_results_are_not_retried() {
    assert_eq!(attempted_result(true, true), Return::Success);
    assert_eq!(attempted_result(true, false), Return::NotReady);
    assert_eq!(attempted_result(false, true), Return::NotReady);
    assert_eq!(attempted_result(false, false), Return::NotReady);
}

#[test]
fn teardown_is_idempotent_only_after_stage_thirteen() {
    let gates = RuntimeGates::ready_runtime();
    let mut slot = live_slot();
    assert_eq!(teardown_gate(&gates, &slot), Ok(()));
    slot.torn_down = true;
    slot.live = false;
    slot.stage = Stage::TeardownComplete;
    slot.status = 0;
    assert_eq!(teardown_gate(&gates, &slot), Ok(()));
    slot.status = Return::IoError.raw();
    assert_eq!(teardown_gate(&gates, &slot), Err(Return::NotReady));
    slot.status = 0;
    slot.stage = Stage::TeardownUnmapped;
    assert_eq!(teardown_gate(&gates, &slot), Err(Return::NotReady));
}

#[test]
fn cancel_requires_stage_seven_and_the_negative_external_client() {
    let gates = RuntimeGates::ready_runtime();
    let mut slot = live_slot();
    slot.mode = ClientMode::for_operation(12);
    slot.stage = Stage::SetupHostFence;
    slot.passed = false;
    assert_eq!(cancel_gate(&gates, &slot), Ok(()));
    slot.stage = Stage::SetupComplete;
    assert_eq!(cancel_gate(&gates, &slot), Err(Return::NotReady));
    slot.stage = Stage::SetupHostFence;
    slot.mode.external = false;
    assert_eq!(cancel_gate(&gates, &slot), Err(Return::NotReady));
    slot.mode = ClientMode::for_operation(12);
    slot.cancel_channel = true;
    assert_eq!(cancel_gate(&gates, &slot), Err(Return::NotReady));
}

#[test]
fn recovery_needs_a_cancelled_client_and_attribution_for_a_pending_fault() {
    let mut gates = RuntimeGates::ready_runtime();
    let mut slot = live_slot();
    slot.cancelled = true;
    assert_eq!(recovery_gate(&gates, &slot, false), Ok(()));
    gates.mmu_fault_pending = true;
    assert_eq!(recovery_gate(&gates, &slot, false), Err(Return::NotReady));
    assert_eq!(recovery_gate(&gates, &slot, true), Ok(()));
    slot.cancelled = false;
    assert_eq!(recovery_gate(&gates, &slot, true), Err(Return::NotReady));
}

#[test]
fn owned_recovery_gate_golden() {
    let mut gates = RuntimeGates::ready_runtime();
    gates.ready = false;
    gates.mmu_fault_pending = true;
    let state = OwnedRecoveryState {
        recovery_attempted: false,
        fault_registered: true,
        isolation_attempted: true,
        isolation_passed: false,
        mode: 2,
        stage: 3,
        object_count: 20,
        freed_count: 0,
    };
    assert_eq!(owned_recovery_gate(&gates, state), Ok(()));
    let mut bad = state;
    bad.stage = 2;
    assert_eq!(owned_recovery_gate(&gates, bad), Err(Return::NotReady));
    let mut bad = state;
    bad.object_count = 19;
    assert_eq!(owned_recovery_gate(&gates, bad), Err(Return::NotReady));
    let mut bad = state;
    bad.mode = 4;
    assert_eq!(owned_recovery_gate(&gates, bad), Err(Return::NotReady));
    let mut bad = state;
    bad.freed_count = 1;
    assert_eq!(owned_recovery_gate(&gates, bad), Err(Return::NotReady));
    assert_eq!(owned_recovery_gate(&gates, state), Ok(()));
    gates.ready = true;
    assert_eq!(owned_recovery_gate(&gates, state), Err(Return::NotReady));
}

#[test]
fn refused_slot_is_local_only_for_rm_style_refusals() {
    let gates = RuntimeGates::ready_runtime();
    assert!(refused_slot_is_local(Return::NoMemory, 0, &gates));
    assert!(refused_slot_is_local(Return::NoSpace, 0, &gates));
    assert!(refused_slot_is_local(Return::NotReady, 0x51, &gates));
    assert!(!refused_slot_is_local(
        Return::NotReady,
        0xe000_02ca,
        &gates
    ));
    assert!(!refused_slot_is_local(Return::Success, 0x51, &gates));
    let mut faulted = gates;
    faulted.mmu_fault_pending = true;
    assert!(!refused_slot_is_local(Return::NoMemory, 0, &faulted));
}

#[test]
fn observation_must_match_every_owned_value() {
    let expected = ExpectedObservation {
        fence: 0x6150_c039,
        put: 1,
        gr_pte: 0x1234_5000,
    };
    let good = Observation {
        readable: true,
        generation_ok: true,
        gr_pte_address: 0x1_0000,
        fence: expected.fence,
        counters: 1 | (1 << 32),
        gr_pte: expected.gr_pte,
        ramfc_high: 0,
    };
    assert_eq!(good.check(&expected), ObservationVerdict::Consistent);
    let mut bad = good;
    bad.fence = 0x6150_c038;
    assert_eq!(bad.check(&expected), ObservationVerdict::Invalidated);
    let mut bad = good;
    bad.counters = 2 | (1 << 32);
    assert_eq!(bad.check(&expected), ObservationVerdict::Invalidated);
    let mut bad = good;
    bad.counters = 1 | (2 << 32);
    assert_eq!(bad.check(&expected), ObservationVerdict::Invalidated);
    let mut bad = good;
    bad.gr_pte = 0;
    assert_eq!(bad.check(&expected), ObservationVerdict::Invalidated);
    let mut bad = good;
    bad.ramfc_high = 0x100;
    assert_eq!(bad.check(&expected), ObservationVerdict::Invalidated);
    let mut bad = good;
    bad.generation_ok = false;
    assert_eq!(bad.check(&expected), ObservationVerdict::Invalidated);
    let mut bad = good;
    bad.readable = false;
    assert_eq!(bad.check(&expected), ObservationVerdict::Invalidated);
    let mut bad = good;
    bad.gr_pte_address = 0;
    assert_eq!(bad.check(&expected), ObservationVerdict::Invalidated);
}
