//! Exact client-GR stage codes and the per-phase transition machine.
//!
//! `runClientGr615` writes one monotonically non-decreasing `g.stage` value.
//! The values are ABI-visible: `NVGspControl-client615-stage` is read by the
//! tools, and the slot-reuse rule tests `stage == 13` exactly. They are
//! reproduced here, not renumbered.
//!
//! | Code | Phase | Meaning in the source |
//! |---|---|---|
//! | 1 | setup | preflight: layout, reservation and `computeNak615` done |
//! | 2 | setup | VAS/page tree/window plan accepted |
//! | 3 | setup | instance/method/userd/gpfifo backings allocated and zeroed |
//! | 4 | setup | PTEs written, runlist invalidated |
//! | 5 | setup | TSG, context share, channel, promote and preempt mode |
//! | 6 | setup | GR objects + optional copy engine, engine set, scheduled |
//! | 7 | setup | HOST-only release fence observed |
//! | 8 | setup | NAK (or touch-only) fence observed; setup success |
//! | 9 | teardown | NVDEC channel gone, GR channel schedule-off |
//! | 10 | teardown | GR engine objects freed |
//! | 11 | teardown | GR channel freed |
//! | 12 | teardown | recorded leaf PTEs cleared, TLB invalidated, buffer unpinned |
//! | 13 | teardown | every backing released and verified; slot reusable |
//! | 14 | cancel | cancel armed (BAR0 replay registers snapshotted) |
//! | 15 | cancel | cancel fence observed and GET advanced to PUT |
//! | 16 | hang reset | preflight done, nothing freed yet |
//! | 17 | hang reset | old channel/objects freed (a failure here pins the slot) |
//! | 18 | hang reset | channel rebuilt, release + touch fences observed |
//!
//! Phase 3 (post-cancel recovery) reuses the teardown steps 9-13; phase 2
//! calls `step(15)` twice (once before the fence wait, once after GET is
//! advanced), which is why repeats are legal in [`PhaseMachine`].

/// One client-GR stage code.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum Stage {
    /// No step recorded yet (`bzero` of the client record).
    Idle = 0,
    /// Setup preflight: health, root ring, GR layout, VAS and reservation.
    SetupPreflight = 1,
    /// Owned page tree and VA window planned and written.
    SetupLayout = 2,
    /// Instance/method/USERD/GPFIFO backings allocated, zeroed and ranged.
    SetupBackings = 3,
    /// Client PTEs written; runlist invalidated.
    SetupMapped = 4,
    /// TSG/share/channel exist; promote blob accepted; preempt mode set.
    SetupPromoted = 5,
    /// GR class objects (and copy engine) allocated; channel scheduled.
    SetupScheduled = 6,
    /// First HOST release submission completed.
    SetupHostFence = 7,
    /// NAK (or touch-only) submission completed; setup success.
    SetupComplete = 8,
    /// Channel detached, NVDEC channel freed, GR schedule-off.
    TeardownDetached = 9,
    /// GR engine objects freed.
    TeardownEngines = 10,
    /// GR channel freed.
    TeardownChannel = 11,
    /// Recorded PTE runs cleared and TLB invalidated.
    TeardownUnmapped = 12,
    /// Every object released and verified; slot may be reused.
    TeardownComplete = 13,
    /// Cancel armed (snapshot of the replay GET/PUT/size).
    CancelArmed = 14,
    /// Cancel fence observed and GET advanced to PUT.
    Cancelled = 15,
    /// Hang reset started; nothing freed yet.
    ResetStarted = 16,
    /// Old channel and objects freed; failure here pins the slot.
    ResetFreed = 17,
    /// Channel rebuilt and both fences observed.
    ResetRebuilt = 18,
}

/// Every stage code, in numeric order.
pub const CLIENT_STAGES: [Stage; 19] = [
    Stage::Idle,
    Stage::SetupPreflight,
    Stage::SetupLayout,
    Stage::SetupBackings,
    Stage::SetupMapped,
    Stage::SetupPromoted,
    Stage::SetupScheduled,
    Stage::SetupHostFence,
    Stage::SetupComplete,
    Stage::TeardownDetached,
    Stage::TeardownEngines,
    Stage::TeardownChannel,
    Stage::TeardownUnmapped,
    Stage::TeardownComplete,
    Stage::CancelArmed,
    Stage::Cancelled,
    Stage::ResetStarted,
    Stage::ResetFreed,
    Stage::ResetRebuilt,
];

impl Stage {
    /// Decode a stage property value.
    pub const fn from_code(code: u32) -> Option<Stage> {
        match code {
            0 => Some(Stage::Idle),
            1 => Some(Stage::SetupPreflight),
            2 => Some(Stage::SetupLayout),
            3 => Some(Stage::SetupBackings),
            4 => Some(Stage::SetupMapped),
            5 => Some(Stage::SetupPromoted),
            6 => Some(Stage::SetupScheduled),
            7 => Some(Stage::SetupHostFence),
            8 => Some(Stage::SetupComplete),
            9 => Some(Stage::TeardownDetached),
            10 => Some(Stage::TeardownEngines),
            11 => Some(Stage::TeardownChannel),
            12 => Some(Stage::TeardownUnmapped),
            13 => Some(Stage::TeardownComplete),
            14 => Some(Stage::CancelArmed),
            15 => Some(Stage::Cancelled),
            16 => Some(Stage::ResetStarted),
            17 => Some(Stage::ResetFreed),
            18 => Some(Stage::ResetRebuilt),
            _ => None,
        }
    }

    /// The numeric code written to `NVGspControl-client615-stage`.
    pub const fn code(self) -> u32 {
        self as u32
    }
}

/// The `phase` argument of `runClientGr615`.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum ClientPhase {
    /// `phase 0`: create/setup an owned client.
    Setup = 0,
    /// `phase 1`: normal teardown.
    Teardown = 1,
    /// `phase 2`: cancel a failed external negative client's replayable faults.
    Cancel = 2,
    /// `phase 3`: post-cancel recovery teardown (frees the maintenance channel
    /// first, then the client).
    PostCancelRecovery = 3,
    /// `phase 4`: owned-client cancel on the permanent MMU channel.
    OwnedCancel = 4,
    /// `phase 5`: rebuild only a hung client's channel, keeping its VAS.
    HangReset = 5,
    /// `phase 6`: open NVDEC0/NVENC0 inside the client.
    VideoOpen = 6,
    /// `phase 7`: submit on that video channel.
    VideoSubmit = 7,
}

impl ClientPhase {
    /// Decode the phase argument; values above 7 are rejected before any work.
    pub const fn from_code(code: u32) -> Option<ClientPhase> {
        match code {
            0 => Some(ClientPhase::Setup),
            1 => Some(ClientPhase::Teardown),
            2 => Some(ClientPhase::Cancel),
            3 => Some(ClientPhase::PostCancelRecovery),
            4 => Some(ClientPhase::OwnedCancel),
            5 => Some(ClientPhase::HangReset),
            6 => Some(ClientPhase::VideoOpen),
            7 => Some(ClientPhase::VideoSubmit),
            _ => None,
        }
    }

    /// `phase == 1 || phase == 3`, the source's `teardown` flag.
    pub const fn is_teardown(self) -> bool {
        matches!(
            self,
            ClientPhase::Teardown | ClientPhase::PostCancelRecovery
        )
    }

    /// The one step the source writes twice: phase 2's `step(15)` before and
    /// after the replay GET is advanced.
    pub const fn allows_repeat(self, stage: Stage) -> bool {
        matches!(self, ClientPhase::Cancel) && matches!(stage, Stage::Cancelled)
    }

    /// The stage sequence this phase may write. Video phases do not touch
    /// `g.stage`; their progress lives in `g.nvdecStage` 1-7.
    pub const fn steps(self) -> &'static [Stage] {
        match self {
            ClientPhase::Setup => &[
                Stage::SetupPreflight,
                Stage::SetupLayout,
                Stage::SetupBackings,
                Stage::SetupMapped,
                Stage::SetupPromoted,
                Stage::SetupScheduled,
                Stage::SetupHostFence,
                Stage::SetupComplete,
            ],
            ClientPhase::Teardown | ClientPhase::PostCancelRecovery => &[
                Stage::TeardownDetached,
                Stage::TeardownEngines,
                Stage::TeardownChannel,
                Stage::TeardownUnmapped,
                Stage::TeardownComplete,
            ],
            ClientPhase::Cancel | ClientPhase::OwnedCancel => {
                &[Stage::CancelArmed, Stage::Cancelled]
            }
            ClientPhase::HangReset => {
                &[Stage::ResetStarted, Stage::ResetFreed, Stage::ResetRebuilt]
            }
            ClientPhase::VideoOpen | ClientPhase::VideoSubmit => &[],
        }
    }

    /// The stage that means this phase succeeded, if it has one.
    pub const fn terminal(self) -> Option<Stage> {
        match self {
            ClientPhase::Setup => Some(Stage::SetupComplete),
            ClientPhase::Teardown | ClientPhase::PostCancelRecovery => {
                Some(Stage::TeardownComplete)
            }
            ClientPhase::Cancel | ClientPhase::OwnedCancel => Some(Stage::Cancelled),
            ClientPhase::HangReset => Some(Stage::ResetRebuilt),
            ClientPhase::VideoOpen | ClientPhase::VideoSubmit => None,
        }
    }
}

/// A rejected stage transition.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PhaseError {
    /// The stage is not part of this phase's sequence.
    NotInPhase,
    /// A stage was skipped or moved backwards.
    OutOfOrder,
    /// The phase already recorded a failure; no further step may run.
    AlreadyFailed,
    /// A phase with stage codes was asked to succeed before its terminal step.
    Incomplete,
}

/// Progress produced by one `step()` call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Progress {
    /// The stage moved forward.
    Advanced,
    /// The same stage was written again (phase 2 does this for stage 15).
    Repeated,
}

/// The client's stage/status record, driven exactly like `runClientGr615`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PhaseMachine {
    phase: ClientPhase,
    stage: Stage,
    status: u32,
    failed: bool,
    steps_taken: u8,
}

impl PhaseMachine {
    /// A fresh machine for `phase` at stage 0.
    pub const fn new(phase: ClientPhase) -> Self {
        Self {
            phase,
            stage: Stage::Idle,
            status: 0,
            failed: false,
            steps_taken: 0,
        }
    }

    /// The phase this machine is running.
    pub const fn phase(&self) -> ClientPhase {
        self.phase
    }

    /// The last stage written.
    pub const fn stage(&self) -> Stage {
        self.stage
    }

    /// Failure code written by [`Self::fail`] (0 while healthy).
    pub const fn status(&self) -> u32 {
        self.status
    }

    /// `true` once [`Self::fail`] ran.
    pub const fn failed(&self) -> bool {
        self.failed
    }

    /// Number of `step()` calls that advanced or repeated.
    pub const fn steps_taken(&self) -> u8 {
        self.steps_taken
    }

    /// The next stage the source would write, or `None` at the terminal step.
    pub fn next(&self) -> Option<Stage> {
        let steps = self.phase.steps();
        if self.stage == Stage::Idle {
            return steps.first().copied();
        }
        let pos = steps.iter().position(|s| *s == self.stage)?;
        steps.get(pos + 1).copied()
    }

    /// Apply one `step(value)` from `runClientGr615`.
    ///
    /// Repeats are legal (`phase 2` writes 15 twice); skips and backwards
    /// moves are not. A failed machine refuses every later step.
    pub fn step(&mut self, stage: Stage) -> Result<Progress, PhaseError> {
        if self.failed {
            return Err(PhaseError::AlreadyFailed);
        }
        let steps = self.phase.steps();
        let target = steps
            .iter()
            .position(|s| *s == stage)
            .ok_or(PhaseError::NotInPhase)?;
        let current = if self.stage == Stage::Idle {
            None
        } else {
            Some(
                steps
                    .iter()
                    .position(|s| *s == self.stage)
                    .ok_or(PhaseError::OutOfOrder)?,
            )
        };
        match current {
            None if target != 0 => return Err(PhaseError::OutOfOrder),
            Some(pos) if target < pos => return Err(PhaseError::OutOfOrder),
            Some(pos) if target == pos => {
                if !self.phase.allows_repeat(stage) {
                    return Err(PhaseError::OutOfOrder);
                }
                self.steps_taken = self.steps_taken.saturating_add(1);
                return Ok(Progress::Repeated);
            }
            _ => {}
        }
        self.stage = stage;
        self.steps_taken = self.steps_taken.saturating_add(1);
        Ok(Progress::Advanced)
    }

    /// Record a failure the way `fail(value)` does: status and stop.
    pub fn fail(&mut self, status: u32) {
        self.failed = true;
        if status != 0 {
            self.status = status;
        }
    }

    /// The source's `if(!g.status)g.status=static_cast<UInt32>(r)` after a
    /// failed transaction: keep the first concrete code.
    pub fn note_result(&mut self, result: u32) {
        if self.status == 0 {
            self.status = result;
        }
    }

    /// `true` when the machine reached its phase's terminal stage.
    pub fn complete(&self) -> bool {
        self.phase.terminal() == Some(self.stage) && !self.failed
    }

    /// Phase-5 rule: stage 17 means the old channel is partly freed, so the
    /// client may not be torn down normally afterwards.
    pub const fn pinned(&self) -> bool {
        self.failed && matches!(self.stage, Stage::ResetFreed)
    }

    /// The slot-reuse predicate from `nativeClient615`: stage 13, status 0.
    pub const fn reusable(&self) -> bool {
        matches!(self.stage, Stage::TeardownComplete) && self.status == 0 && !self.failed
    }
}

/// `initializeNative615`'s bootstrap stage codes (a separate namespace from
/// the client stages above; the runtime publishes them as
/// `NVGspControl-native615-stage`).
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum BootstrapStage {
    /// Claimed the runtime and set `native615Busy_`.
    Claimed = 1,
    /// GPFIFO window allocated.
    GpFifo = 2,
    /// GR reservation and VA obtained.
    Reservation = 3,
    /// GR backing zeroed and mapped.
    Mapped = 4,
    /// Channel backings and the mapped maintenance ring.
    Backings = 5,
    /// Channel object allocated (`internalFlags == 0x14`).
    Channel = 6,
    /// Promoted GR context accepted.
    Promoted = 7,
    /// First GR class object (`0xc997`) accepted.
    GrObjectA = 8,
    /// Second GR class object (`0xc9c0`) accepted.
    GrObjectB = 9,
    /// Engine and schedule set.
    Scheduled = 10,
    /// Root compute proved the host fence; setup success.
    Proved = 11,
}

impl BootstrapStage {
    /// Decode the published bootstrap stage.
    pub const fn from_code(code: u32) -> Option<BootstrapStage> {
        match code {
            1 => Some(BootstrapStage::Claimed),
            2 => Some(BootstrapStage::GpFifo),
            3 => Some(BootstrapStage::Reservation),
            4 => Some(BootstrapStage::Mapped),
            5 => Some(BootstrapStage::Backings),
            6 => Some(BootstrapStage::Channel),
            7 => Some(BootstrapStage::Promoted),
            8 => Some(BootstrapStage::GrObjectA),
            9 => Some(BootstrapStage::GrObjectB),
            10 => Some(BootstrapStage::Scheduled),
            11 => Some(BootstrapStage::Proved),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_round_trips() {
        for (code, stage) in CLIENT_STAGES.iter().enumerate() {
            assert_eq!(Stage::from_code(code as u32), Some(*stage));
            assert_eq!(stage.code(), code as u32);
        }
        assert_eq!(Stage::from_code(19), None);
        assert_eq!(ClientPhase::from_code(8), None);
        assert_eq!(
            ClientPhase::from_code(3),
            Some(ClientPhase::PostCancelRecovery)
        );
        assert!(ClientPhase::PostCancelRecovery.is_teardown());
        assert!(!ClientPhase::Cancel.is_teardown());
    }

    #[test]
    fn phase_two_repeats_are_legal_but_skips_are_not() {
        let mut m = PhaseMachine::new(ClientPhase::Cancel);
        assert_eq!(m.step(Stage::CancelArmed), Ok(Progress::Advanced));
        assert_eq!(m.step(Stage::Cancelled), Ok(Progress::Advanced));
        assert_eq!(m.step(Stage::Cancelled), Ok(Progress::Repeated));
        assert!(m.complete());
        let mut m = PhaseMachine::new(ClientPhase::Setup);
        assert_eq!(m.step(Stage::SetupLayout), Err(PhaseError::OutOfOrder));
        assert_eq!(m.step(Stage::TeardownDetached), Err(PhaseError::NotInPhase));
    }

    #[test]
    fn failure_and_pinning() {
        let mut m = PhaseMachine::new(ClientPhase::HangReset);
        m.step(Stage::ResetStarted).unwrap();
        m.step(Stage::ResetFreed).unwrap();
        m.fail(0xe000_02ca);
        assert!(m.pinned());
        m.note_result(0xe000_02d8);
        assert_eq!(m.status(), 0xe000_02ca);
        assert_eq!(m.step(Stage::ResetRebuilt), Err(PhaseError::AlreadyFailed));
        assert!(!m.complete());
    }
}
