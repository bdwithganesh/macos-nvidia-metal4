//! Golden transition tables for `runClientGr615` and the bootstrap stage map.

use nvgsp_native615::{
    BootstrapStage, CLIENT_STAGES, ClientPhase, PhaseError, PhaseMachine, Progress, Stage,
};

fn codes(steps: &[Stage]) -> Vec<u32> {
    steps.iter().map(|s| s.code()).collect()
}

#[test]
fn golden_steps_per_phase() {
    assert_eq!(
        codes(ClientPhase::Setup.steps()),
        vec![1, 2, 3, 4, 5, 6, 7, 8]
    );
    assert_eq!(
        codes(ClientPhase::Teardown.steps()),
        vec![9, 10, 11, 12, 13]
    );
    assert_eq!(
        codes(ClientPhase::PostCancelRecovery.steps()),
        vec![9, 10, 11, 12, 13]
    );
    assert_eq!(codes(ClientPhase::Cancel.steps()), vec![14, 15]);
    assert_eq!(codes(ClientPhase::OwnedCancel.steps()), vec![14, 15]);
    assert_eq!(codes(ClientPhase::HangReset.steps()), vec![16, 17, 18]);
    assert!(ClientPhase::VideoOpen.steps().is_empty());
    assert!(ClientPhase::VideoSubmit.steps().is_empty());
}

#[test]
fn golden_terminals() {
    assert_eq!(ClientPhase::Setup.terminal(), Some(Stage::SetupComplete));
    assert_eq!(
        ClientPhase::Teardown.terminal(),
        Some(Stage::TeardownComplete)
    );
    assert_eq!(
        ClientPhase::PostCancelRecovery.terminal(),
        Some(Stage::TeardownComplete)
    );
    assert_eq!(ClientPhase::Cancel.terminal(), Some(Stage::Cancelled));
    assert_eq!(ClientPhase::OwnedCancel.terminal(), Some(Stage::Cancelled));
    assert_eq!(ClientPhase::HangReset.terminal(), Some(Stage::ResetRebuilt));
    assert_eq!(ClientPhase::VideoOpen.terminal(), None);
    assert_eq!(ClientPhase::VideoSubmit.terminal(), None);
}

#[test]
fn drive_every_phase_to_success() {
    for phase in [
        ClientPhase::Setup,
        ClientPhase::Teardown,
        ClientPhase::PostCancelRecovery,
        ClientPhase::Cancel,
        ClientPhase::OwnedCancel,
        ClientPhase::HangReset,
    ] {
        let mut machine = PhaseMachine::new(phase);
        assert_eq!(machine.stage(), Stage::Idle);
        let mut expected = Stage::Idle;
        for step in phase.steps() {
            assert_eq!(machine.next(), Some(*step));
            assert_eq!(machine.step(*step), Ok(Progress::Advanced));
            expected = *step;
        }
        assert_eq!(machine.stage(), expected);
        assert_eq!(machine.stage(), phase.terminal().unwrap());
        assert!(machine.complete());
        assert_eq!(machine.status(), 0);
        assert_eq!(machine.steps_taken() as usize, phase.steps().len());
    }
}

#[test]
fn skip_and_backwards_are_rejected() {
    let mut setup = PhaseMachine::new(ClientPhase::Setup);
    assert_eq!(setup.step(Stage::SetupLayout), Err(PhaseError::OutOfOrder));
    setup.step(Stage::SetupPreflight).unwrap();
    assert_eq!(
        setup.step(Stage::TeardownDetached),
        Err(PhaseError::NotInPhase)
    );
    setup.step(Stage::SetupLayout).unwrap();
    assert_eq!(
        setup.step(Stage::SetupPreflight),
        Err(PhaseError::OutOfOrder)
    );
    let mut hang = PhaseMachine::new(ClientPhase::HangReset);
    hang.step(Stage::ResetStarted).unwrap();
    hang.step(Stage::ResetRebuilt).unwrap();
    assert_eq!(hang.step(Stage::ResetFreed), Err(PhaseError::OutOfOrder));
    let mut cancel = PhaseMachine::new(ClientPhase::Cancel);
    cancel.step(Stage::CancelArmed).unwrap();
    assert_eq!(cancel.step(Stage::CancelArmed), Err(PhaseError::OutOfOrder));
}

#[test]
fn phase_two_writes_fifteen_twice() {
    let mut cancel = PhaseMachine::new(ClientPhase::Cancel);
    cancel.step(Stage::CancelArmed).unwrap();
    cancel.step(Stage::Cancelled).unwrap();
    assert_eq!(cancel.step(Stage::Cancelled), Ok(Progress::Repeated));
    assert!(cancel.complete());
    assert_eq!(cancel.steps_taken(), 3);
}

#[test]
fn stage_seventeen_pins_after_failure() {
    let mut hang = PhaseMachine::new(ClientPhase::HangReset);
    hang.step(Stage::ResetStarted).unwrap();
    hang.step(Stage::ResetFreed).unwrap();
    hang.fail(0xe000_02ca);
    assert!(hang.pinned());
    assert!(!hang.complete());
    assert_eq!(
        hang.step(Stage::ResetRebuilt),
        Err(PhaseError::AlreadyFailed)
    );
    let mut other = PhaseMachine::new(ClientPhase::HangReset);
    other.step(Stage::ResetStarted).unwrap();
    other.fail(0xe000_02d8);
    assert!(!other.pinned());
}

#[test]
fn setup_is_not_complete_early() {
    let mut setup = PhaseMachine::new(ClientPhase::Setup);
    for step in &ClientPhase::Setup.steps()[..7] {
        setup.step(*step).unwrap();
        assert!(!setup.complete());
    }
    setup.step(Stage::SetupComplete).unwrap();
    assert!(setup.complete());
}

#[test]
fn status_keeps_the_first_code() {
    let mut machine = PhaseMachine::new(ClientPhase::Teardown);
    machine.note_result(0xe000_02ca);
    machine.note_result(0xe000_02d8);
    assert_eq!(machine.status(), 0xe000_02ca);
    machine.fail(0);
    assert_eq!(machine.status(), 0xe000_02ca);
}

#[test]
fn bootstrap_codes_are_distinct_from_client_codes() {
    for code in 1..=11 {
        assert!(BootstrapStage::from_code(code).is_some());
    }
    assert_eq!(BootstrapStage::from_code(0), None);
    assert_eq!(BootstrapStage::from_code(12), None);
    assert_eq!(BootstrapStage::from_code(1), Some(BootstrapStage::Claimed));
    assert_eq!(BootstrapStage::from_code(11), Some(BootstrapStage::Proved));
}

#[test]
fn every_stage_code_is_unique() {
    for (index, stage) in CLIENT_STAGES.iter().enumerate() {
        assert_eq!(stage.code(), index as u32);
        assert_eq!(Stage::from_code(index as u32), Some(*stage));
    }
    assert_eq!(Stage::from_code(19), None);
    assert_eq!(Stage::from_code(u32::MAX), None);
}
