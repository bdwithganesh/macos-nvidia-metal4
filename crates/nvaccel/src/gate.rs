//! Launch gate, boot-hold contract and `start()` step order.
//!
//! Two gates exist and both are ported here:
//!
//! 1. **Userspace gate** (`tools/nvaccel/nvaccel-go.sh`): requires the file
//!    `/usr/local/share/nvgsp/accel.enable`, waits for `NVGspControl` to reach
//!    post-init phase 33 with `NVGspControl-ready = Yes`, waits (best effort) for
//!    `NVGspControl-gr-persistent = Yes`, then runs `nvaccel_go` (selector 32 on
//!    NVGspControl's user client) up to three times under a 20 s alarm, and
//!    finally publishes the `NVAcceleratorGo` resource.
//! 2. **Kernel launcher** (`NVAccelLauncher`, `NVAccelerator.cpp:1919-2025`):
//!    matches `IOResources` only, polls once a second for the resource, and then
//!    attaches/starts `NVAccelerator` on the GPU. Nothing matches the GPU
//!    personality, because `IOResourceMatch` on it parked IOKit's matching thread
//!    and WindowServer timed out after 240 s (`NVAccelerator.cpp:16-23`).
//!
//! The boot hold is the third contract: `NVGspControl::start` takes
//! `adjustBusy(1)` with a 60 s cap so `IOKitWaitQuiet` does not let SkyLight pick
//! the software compositor, and only `NVAccelerator::start` releases it
//! (`NVGspControl.cpp:1178-1198`, `2157-2165`, `1208-1219`).
//!
//! Keys read here that live in `NVGspControl.cpp` / the shell script rather than
//! in `NVAccelerator.cpp` (context, not part of [`crate::props::KEYS`]):
//! `NVGspControl-post-init-phase`, `NVGspControl-ready`,
//! `NVGspControl-gr-persistent`, `NVGspControl-boot-hold`, and the NVRAM switch
//! `nvgsp-boothold`.

use crate::clock::{deadline, ms_to_ns};
use crate::ports::{AcceleratorPort, PortError, ServiceToken};
use crate::props;

/// `NVGspControl-post-init-phase` value that means the GSP chain is parked.
pub const PHASE_READY: u32 = 33;
/// Poll interval while waiting for the chain.
pub const PREREQ_POLL_MS: u64 = 2_000;
/// Polls before giving up on the chain (120 × 2 s = 240 s).
pub const PREREQ_MAX_POLLS: u32 = 120;
/// Poll interval while waiting for the persistent GR context.
pub const GR_PERSISTENT_POLL_MS: u64 = 2_000;
/// Polls before proceeding without `gr-persistent` (15 × 2 s = 30 s).
pub const GR_PERSISTENT_MAX_POLLS: u32 = 15;
/// `nvaccel_go` invocations.
pub const GO_ATTEMPTS: u32 = 3;
/// `perl -e 'alarm 20'` around one invocation.
pub const GO_ALARM_MS: u64 = 20_000;
/// `sleep 5` between invocations.
pub const GO_RETRY_DELAY_MS: u64 = 5_000;
/// Launcher poll interval.
pub const LAUNCHER_POLL_MS: u64 = 1_000;
/// Display-machine framebuffer retry interval.
pub const FB_RETRY_MS: u64 = 2_000;
/// Display-machine framebuffer retries before it gives up.
pub const FB_RETRY_MAX: u32 = 90;
/// Cap on the NVGspControl boot hold (`60 * kSecondScale`).
pub const BOOT_HOLD_CAP_MS: u64 = 60_000;

/// Launcher property text while the resource is absent.
pub const LAUNCHER_WAITING: &str = "waiting for NVAcceleratorGo";
/// Launcher property text: personality dictionary incomplete.
pub const LAUNCHER_BAD_PERSONALITY: &str = "bad personality";
/// Launcher property text: no PCI device with the configured vendor id.
pub const LAUNCHER_NO_GPU: &str = "no GPU";
/// Launcher property text: `start()` returned true.
pub const LAUNCHER_STARTED: &str = "started";
/// Launcher property text: `start()` returned false.
pub const LAUNCHER_START_FAILED: &str = "start failed";

/// Why the gate stopped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GateFailure {
    /// `/usr/local/share/nvgsp/accel.enable` is absent (`exit 0`).
    Disabled,
    /// The chain never reached phase 33 with `ready = Yes`.
    ChainNotReady { phase: u32, ready: bool },
    /// All three `nvaccel_go` invocations failed (or timed out).
    GoFailed,
}

/// What the script observes in the registry before each decision.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Observation {
    /// `NVGspControl-post-init-phase`.
    pub phase: u32,
    /// `NVGspControl-ready`.
    pub ready: bool,
    /// `NVGspControl-gr-persistent`.
    pub gr_persistent: bool,
}

/// What the harness should do next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// No enable file: `exit 0`, the accelerator is administratively off.
    Disabled,
    /// Evaluate again as soon as possible (state moved on without waiting).
    PollNow,
    /// Sleep until this absolute nanosecond time, then observe again.
    SleepUntil(u64),
    /// Run `nvaccel_go` under a [`GO_ALARM_MS`] alarm for this attempt.
    SendGo { attempt: u32 },
    /// The alarm fired: kill the invocation and report failure through
    /// [`LaunchSequence::on_go`].
    GoTimedOut { attempt: u32 },
    /// The `nvaccel_go` call is running; wait for it.
    WaitGo { attempt: u32 },
    /// The accelerator was started by the `NVAcceleratorGo` resource.
    Started,
    /// Stop the sequence.
    GiveUp(GateFailure),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Initial,
    Prereq { polls: u32 },
    GrPersistent { polls: u32 },
    SendGo { attempt: u32, alarm_at: u64 },
    Backoff { attempt: u32, retry_at: u64 },
    Started,
    GaveUp(GateFailure),
}

/// The userspace launch sequence.
#[derive(Clone, Copy, Debug)]
pub struct LaunchSequence {
    state: State,
}

impl LaunchSequence {
    /// Start the sequence. `enabled` is "the `accel.enable` file exists".
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            state: if enabled {
                State::Initial
            } else {
                State::GaveUp(GateFailure::Disabled)
            },
        }
    }

    /// Current state failure, if any.
    #[must_use]
    pub const fn failure(&self) -> Option<GateFailure> {
        match self.state {
            State::GaveUp(f) => Some(f),
            _ => None,
        }
    }

    /// True once the resource was published.
    #[must_use]
    pub const fn started(&self) -> bool {
        matches!(self.state, State::Started)
    }

    /// Next step for the current observation.
    pub fn step(&mut self, now_ns: u64, obs: Observation) -> Action {
        match self.state {
            State::Initial => {
                // The script reads the registry before its first sleep.
                self.state = State::Prereq { polls: 0 };
                self.step(now_ns, obs)
            }
            State::Prereq { polls } => {
                if obs.phase == PHASE_READY && obs.ready {
                    self.state = State::GrPersistent { polls: 0 };
                    return Action::PollNow;
                }
                let polls = polls + 1;
                if polls >= PREREQ_MAX_POLLS {
                    self.state = State::GaveUp(GateFailure::ChainNotReady {
                        phase: obs.phase,
                        ready: obs.ready,
                    });
                    return Action::GiveUp(GateFailure::ChainNotReady {
                        phase: obs.phase,
                        ready: obs.ready,
                    });
                }
                self.state = State::Prereq { polls };
                Action::SleepUntil(deadline(now_ns, ms_to_ns(PREREQ_POLL_MS)))
            }
            State::GrPersistent { polls } => {
                if obs.gr_persistent {
                    // Preferred, and the usual path.
                    self.state = State::SendGo {
                        attempt: 1,
                        alarm_at: deadline(now_ns, ms_to_ns(GO_ALARM_MS)),
                    };
                    return Action::SendGo { attempt: 1 };
                }
                let polls = polls + 1;
                if polls >= GR_PERSISTENT_MAX_POLLS {
                    // Best effort: the persistent context is not required.
                    self.state = State::SendGo {
                        attempt: 1,
                        alarm_at: deadline(now_ns, ms_to_ns(GO_ALARM_MS)),
                    };
                    return Action::SendGo { attempt: 1 };
                }
                self.state = State::GrPersistent { polls };
                Action::SleepUntil(deadline(now_ns, ms_to_ns(GR_PERSISTENT_POLL_MS)))
            }
            State::SendGo { attempt, alarm_at } => {
                if now_ns >= alarm_at {
                    return Action::GoTimedOut { attempt };
                }
                Action::WaitGo { attempt }
            }
            State::Backoff { attempt, retry_at } => {
                if now_ns >= retry_at {
                    self.state = State::SendGo {
                        attempt,
                        alarm_at: deadline(now_ns, ms_to_ns(GO_ALARM_MS)),
                    };
                    return Action::SendGo { attempt };
                }
                Action::SleepUntil(retry_at)
            }
            State::Started => Action::Started,
            State::GaveUp(f) => Action::GiveUp(f),
        }
    }

    /// Report the result of a `nvaccel_go` invocation.
    ///
    /// Ignored (with the current action returned) when no invocation is in
    /// flight, so a late report cannot consume a prerequisite poll.
    pub fn on_go(&mut self, now_ns: u64, ok: bool) -> Action {
        let attempt = match self.state {
            State::SendGo { attempt, .. } => attempt,
            _ => return self.current_action(),
        };
        if ok {
            self.state = State::Started;
            return Action::Started;
        }
        if attempt >= GO_ATTEMPTS {
            self.state = State::GaveUp(GateFailure::GoFailed);
            return Action::GiveUp(GateFailure::GoFailed);
        }
        self.state = State::Backoff {
            attempt: attempt + 1,
            retry_at: deadline(now_ns, ms_to_ns(GO_RETRY_DELAY_MS)),
        };
        Action::SleepUntil(deadline(now_ns, ms_to_ns(GO_RETRY_DELAY_MS)))
    }

    /// The action implied by the current state, without mutating anything.
    #[must_use]
    pub fn current_action(&self) -> Action {
        match self.state {
            State::Initial => Action::PollNow,
            State::Prereq { .. } | State::GrPersistent { .. } => Action::WaitGo { attempt: 0 },
            State::SendGo { attempt, .. } => Action::WaitGo { attempt },
            State::Backoff { retry_at, .. } => Action::SleepUntil(retry_at),
            State::Started => Action::Started,
            State::GaveUp(f) => Action::GiveUp(f),
        }
    }

    /// The alarm deadline of the running `nvaccel_go`, if one is running.
    #[must_use]
    pub const fn go_alarm_at(&self) -> Option<u64> {
        match self.state {
            State::SendGo { alarm_at, .. } => Some(alarm_at),
            _ => None,
        }
    }
}

/// The file-based crash guard (`/var/db/nvaccel.pending`).
///
/// 0.180.11: a stale marker must **not** skip the accelerator. The marker only
/// exists so the script can log "accelerator survived 300 s".
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CrashGuard {
    marker: bool,
}

impl CrashGuard {
    /// Existing marker state at boot.
    #[must_use]
    pub const fn new(marker_present: bool) -> Self {
        Self {
            marker: marker_present,
        }
    }

    /// What the script logs; the returned bool is "a stale marker was removed".
    pub fn on_boot(&mut self) -> bool {
        let stale = self.marker;
        self.marker = false;
        stale
    }

    /// The marker is touched before `nvaccel_go` runs.
    pub fn arm(&mut self) {
        self.marker = true;
    }

    /// Removed when the sequence gives up.
    pub fn disarm(&mut self) {
        self.marker = false;
    }

    /// Still set for the 300 s survival window.
    #[must_use]
    pub const fn armed(&self) -> bool {
        self.marker
    }
}

/// Outcome of `NVAccelLauncher::launch()`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LaunchOutcome {
    /// `NVAcceleratorPCIID` or `NVAcceleratorProperties` missing.
    BadPersonality,
    /// No `IOPCIDevice` with the wanted vendor id.
    NoGpu,
    /// `init` + `attach` + `start` succeeded.
    Started,
    /// `start()` returned false.
    StartFailed,
}

/// The kernel-side launcher.
#[derive(Clone, Copy, Debug)]
pub struct LauncherGate {
    tries: u32,
    launched: bool,
    waiting: bool,
    text: &'static str,
}

/// What the launcher does next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LauncherAction {
    /// Poll again after one second.
    PollLater(u64),
    /// The resource exists: run `launch()` and report through
    /// [`LauncherGate::settle`].
    Launch,
    /// Already launched or permanently idle.
    Idle,
}

impl LauncherGate {
    /// Launcher started (`start()` succeeded), property "waiting".
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tries: 0,
            launched: false,
            waiting: true,
            text: LAUNCHER_WAITING,
        }
    }

    /// Polls performed so far (logged with the launch result).
    #[must_use]
    pub const fn tries(&self) -> u32 {
        self.tries
    }

    /// Current `NVAccelerator-launcher` text.
    #[must_use]
    pub const fn text(&self) -> &'static str {
        self.text
    }

    /// One `pollCallout`: `resource_visible` is `IOResources`'s
    /// `NVAcceleratorGo` property.
    pub fn poll(&mut self, now_ns: u64, resource_visible: bool) -> LauncherAction {
        if self.launched {
            return LauncherAction::Idle;
        }
        if resource_visible {
            self.launched = true;
            self.waiting = false;
            return LauncherAction::Launch;
        }
        self.tries += 1;
        LauncherAction::PollLater(deadline(now_ns, ms_to_ns(LAUNCHER_POLL_MS)))
    }

    /// Record the launch result and return the property text to publish.
    pub fn settle(&mut self, outcome: LaunchOutcome) -> &'static str {
        self.text = match outcome {
            LaunchOutcome::BadPersonality => LAUNCHER_BAD_PERSONALITY,
            LaunchOutcome::NoGpu => LAUNCHER_NO_GPU,
            LaunchOutcome::Started => LAUNCHER_STARTED,
            LaunchOutcome::StartFailed => LAUNCHER_START_FAILED,
        };
        self.text
    }

    /// True while the launcher has not reached a final text.
    #[must_use]
    pub const fn waiting(&self) -> bool {
        self.waiting
    }

    /// Publish `NVAccelerator-launcher` on the launcher service.
    pub fn publish(&self, port: &mut impl AcceleratorPort) {
        port.publish(crate::ports::Property::text(props::LAUNCHER, self.text));
    }
}

impl Default for LauncherGate {
    fn default() -> Self {
        Self::new()
    }
}

/// Display-machine framebuffer retry counter (`scheduleFbRetry`/`fbRetryCallout`).
#[derive(Clone, Copy, Debug, Default)]
pub struct FbRetry {
    tries: u32,
    done: bool,
}

impl FbRetry {
    /// Fresh state.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            tries: 0,
            done: false,
        }
    }

    /// True when another retry should be scheduled.
    #[must_use]
    pub const fn should_retry(&self) -> bool {
        !self.done && self.tries < FB_RETRY_MAX
    }

    /// One callout: `arrived` is `attachNVDisplay()`. Returns a log tag.
    pub fn on_poll(&mut self, arrived: bool) -> Option<FbLog> {
        if self.done {
            return None;
        }
        if arrived {
            self.done = true;
            return Some(FbLog::Arrived { tries: self.tries });
        }
        self.tries += 1;
        if self.tries >= FB_RETRY_MAX {
            Some(FbLog::GaveUp { tries: self.tries })
        } else {
            Some(FbLog::Retry)
        }
    }

    /// Delay to arm the next callout for.
    #[must_use]
    pub const fn next_delay_ms(&self) -> u64 {
        FB_RETRY_MS
    }
}

/// Retry bookkeeping for the display machine.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FbLog {
    /// "framebuffer arrived after N tries".
    Arrived {
        /// Retries consumed.
        tries: u32,
    },
    /// Schedule the next look.
    Retry,
    /// "no framebuffer after N tries, giving up".
    GaveUp {
        /// Retries consumed.
        tries: u32,
    },
}

/// Why the boot hold was released; the string is what `NVGspControl` publishes
/// as `NVGspControl-boot-hold`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HoldReason {
    /// `NVAccelerator::start` reached its end.
    AcceleratorStarted,
    /// `NVGspControl::stop`.
    Stop,
    /// No cap timer could be allocated.
    NoCapTimer,
}

impl HoldReason {
    /// Property text.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::AcceleratorStarted => "accelerator started",
            Self::Stop => "stop",
            Self::NoCapTimer => "no cap timer",
        }
    }
}

/// The `adjustBusy` delta plus the property to publish.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HoldChange {
    /// `+1` when armed, `-1` when released, `0` when nothing happened.
    pub busy_delta: i32,
    /// New `NVGspControl-boot-hold` text, if it changed.
    pub property: Option<&'static str>,
}

/// The 60 s-capped boot hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HoldState {
    /// `nvgsp-boothold` was not 1.
    Off,
    /// Holding, with the cap deadline.
    Holding {
        /// Release time.
        release_at_ns: u64,
    },
    /// Released, with the reason text.
    Released(&'static str),
}

/// Boot-hold state machine.
#[derive(Clone, Copy, Debug)]
pub struct BootHold {
    state: HoldState,
}

impl BootHold {
    /// `nvgsp-boothold != 1`.
    #[must_use]
    pub const fn off() -> Self {
        Self {
            state: HoldState::Off,
        }
    }

    /// Arm the hold and take the cap deadline.
    #[must_use]
    pub fn arm(now_ns: u64) -> Self {
        Self {
            state: HoldState::Holding {
                release_at_ns: deadline(now_ns, ms_to_ns(BOOT_HOLD_CAP_MS)),
            },
        }
    }

    /// Current state.
    #[must_use]
    pub const fn state(&self) -> HoldState {
        self.state
    }

    /// `NVGspControl-boot-hold` text.
    #[must_use]
    pub const fn text(&self) -> &'static str {
        match self.state {
            HoldState::Off => "off",
            HoldState::Holding { .. } => "holding",
            HoldState::Released(why) => why,
        }
    }

    /// The cap timer firing.
    pub fn on_cap(&mut self, now_ns: u64) -> HoldChange {
        match self.state {
            HoldState::Holding { release_at_ns } if now_ns >= release_at_ns => {
                self.state = HoldState::Released("cap");
                HoldChange {
                    busy_delta: -1,
                    property: Some("cap"),
                }
            }
            _ => HoldChange {
                busy_delta: 0,
                property: None,
            },
        }
    }

    /// `nvgsp-boot-hold-release`. Idempotent, like `releaseBootHold`.
    pub fn release(&mut self, reason: HoldReason) -> HoldChange {
        match self.state {
            HoldState::Holding { .. } => {
                self.state = HoldState::Released(reason.text());
                HoldChange {
                    busy_delta: -1,
                    property: Some(reason.text()),
                }
            }
            _ => HoldChange {
                busy_delta: 0,
                property: None,
            },
        }
    }

    /// The property change for arming.
    #[must_use]
    pub const fn arm_change(&self) -> HoldChange {
        match self.state {
            HoldState::Holding { .. } => HoldChange {
                busy_delta: 1,
                property: Some("holding"),
            },
            HoldState::Off => HoldChange {
                busy_delta: 0,
                property: Some("off"),
            },
            HoldState::Released(_) => HoldChange {
                busy_delta: 0,
                property: None,
            },
        }
    }
}

/// One step of `NVAccelerator::start`, in source order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartStep {
    /// `IOLockAlloc` for task/stat/submit/cancel; `start` returns false without
    /// the last two.
    AllocateLocks,
    /// Read `nvaccel-native`.
    ReadNativeSwitch,
    /// `nvgsp-stamp-region`; needs `region[2] >= 0x1000`.
    StampRegion,
    /// 64 KiB `IOBufferMemoryDescriptor` (options 0x890) as the family's stamp
    /// memory when the native region is unavailable.
    StampBufferFallback,
    /// `IOGraphicsAccelerator2::start`; false aborts.
    FamilyStart,
    /// `NVAccelerator-version`.
    PublishVersion,
    /// `removeProperty("IOCFPlugInTypes")`.
    RemoveCfPlugInTypes,
    /// `nativeStart()` when a GPU stamp VA is known.
    NativeChannels,
    /// `ioaf2EnableAccelerator` (non-virtual, exported).
    EnableAccelerator,
    /// `NVAccelerator-enabled-at-start`.
    PublishEnabledAtStart,
    /// Start the display machine ourselves when the family did not.
    DisplayMachineStart,
    /// `IOAccelDisplayPipeCapabilities`.
    PublishPipeCapabilities,
    /// `registerService()` so Metal's matching finds the accelerator.
    RegisterService,
    /// AGDC service unless `nvaccel-agdc=0`.
    AgdcService,
    /// 60 s `okCallout`; publishes `NVAccelerator-alive-60s`.
    AliveCallout,
    /// `startStats()` (100 Hz GR-busy sampler and 1 s publisher).
    StartStats,
    /// `nvgsp-boot-hold-release`: the last thing `start` does.
    ReleaseBootHold,
}

/// The order `start()` performs these steps in, transcribed from
/// `NVAccelerator.cpp:1571-1678`. `start()` returning false at
/// [`StartStep::AllocateLocks`] or [`StartStep::FamilyStart`] is what the source
/// does; every other step is best effort.
pub const START_SEQUENCE: &[StartStep] = &[
    StartStep::AllocateLocks,
    StartStep::ReadNativeSwitch,
    StartStep::StampRegion,
    StartStep::StampBufferFallback,
    StartStep::FamilyStart,
    StartStep::PublishVersion,
    StartStep::RemoveCfPlugInTypes,
    StartStep::NativeChannels,
    StartStep::EnableAccelerator,
    StartStep::PublishEnabledAtStart,
    StartStep::DisplayMachineStart,
    StartStep::PublishPipeCapabilities,
    StartStep::RegisterService,
    StartStep::AgdcService,
    StartStep::AliveCallout,
    StartStep::StartStats,
    StartStep::ReleaseBootHold,
];

/// Position of a step in [`START_SEQUENCE`].
#[must_use]
pub fn step_index(step: StartStep) -> Option<usize> {
    START_SEQUENCE.iter().position(|s| *s == step)
}

/// Minimum stamp-region length `start()` accepts (`region[2] >= 0x1000`).
pub const STAMP_REGION_MIN_BYTES: u64 = 0x1000;
/// Stamp buffer allocated when the native region is not offered (64 KiB).
pub const STAMP_BUFFER_BYTES: usize = 0x10000;
/// `IOBufferMemoryDescriptor::withOptions` options for the stamp buffer.
pub const STAMP_BUFFER_OPTIONS: u32 = 0x890;

/// Everything `start()` needs from the outside world.
#[derive(Clone, Copy, Debug)]
pub struct StartInputs {
    /// Provider (the GPU's `IOPCIDevice`).
    pub provider: ServiceToken,
    /// `KEXT_BUNDLE_VERSION`.
    pub version: &'static str,
    /// `nvaccel-native` NVRAM switch (true unless the first byte is `'0'`).
    pub native_allowed: bool,
    /// The stamp region `nvgsp-stamp-region` offered, if any.
    pub stamp_region: Option<crate::ports::StampRegion>,
    /// `nvaccel-agdc` (true unless `'0'`).
    pub agdc_allowed: bool,
    /// Whether the family started the display machine itself.
    pub display_machine_started: bool,
}

/// Result of the ported `start()`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StartOutcome {
    /// `start` returned true; the boot hold was released.
    Started,
    /// `start` returned false: lock allocation.
    NoLocks,
    /// `start` returned false: no stamp memory could be allocated.
    NoStampMemory,
    /// `start` returned false: `IOGraphicsAccelerator2::start`.
    FamilyStartFailed,
}

/// The parts of `start()` that are decisions.
///
/// The IOKit steps themselves are performed by [`AcceleratorPort::start`]; this
/// function decides the order, the fallbacks and the failure cases.
pub fn start(
    port: &mut impl AcceleratorPort,
    inputs: StartInputs,
    locks_ok: bool,
    stamp_buffer_ok: bool,
) -> StartOutcome {
    if !locks_ok {
        return StartOutcome::NoLocks;
    }
    // Native stamps only when NVGspControl offers a big enough region and
    // nvaccel-native is not "0".
    let native_region = if inputs.native_allowed {
        inputs
            .stamp_region
            .filter(|r| r.bytes >= STAMP_REGION_MIN_BYTES)
    } else {
        None
    };
    if native_region.is_none() && !stamp_buffer_ok {
        return StartOutcome::NoStampMemory;
    }
    // IOGraphicsAccelerator2::start refuses, or the stamp interrupt is refused.
    // The latter only turns the native path off; the source keeps starting.
    if let Err(error) = port.start(inputs.provider) {
        return match error {
            PortError::FamilyStartFailed => StartOutcome::FamilyStartFailed,
            PortError::NoStampMemory => StartOutcome::NoStampMemory,
            PortError::StampInterruptRefused(_) => StartOutcome::Started,
        };
    }
    props::publish_start_properties(port, inputs.version);
    let _ = inputs.agdc_allowed;
    let _ = inputs.display_machine_started;
    StartOutcome::Started
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::us_to_ns;
    use crate::clock::{Clock, VirtualClock, ms_to_ns};
    use crate::ports::{IoReturn, PortError};

    fn obs(phase: u32, ready: bool, gr: bool) -> Observation {
        Observation {
            phase,
            ready,
            gr_persistent: gr,
        }
    }

    #[test]
    fn disabled_without_the_enable_file() {
        let mut g = LaunchSequence::new(false);
        assert_eq!(
            g.step(0, obs(33, true, true)),
            Action::GiveUp(GateFailure::Disabled)
        );
        assert_eq!(g.failure(), Some(GateFailure::Disabled));
    }

    #[test]
    fn chain_wait_is_120_polls_of_two_seconds() {
        let clock = VirtualClock::new(0);
        let mut g = LaunchSequence::new(true);
        // First observation happens immediately.
        assert_eq!(
            g.step(0, obs(0, false, false)),
            Action::SleepUntil(ms_to_ns(2_000))
        );
        clock.advance(ms_to_ns(2_000));
        let mut sleeps = 1;
        loop {
            match g.step(clock.now_ns(), obs(0, false, false)) {
                Action::SleepUntil(t) => {
                    assert_eq!(t, clock.now_ns() + ms_to_ns(2_000));
                    sleeps += 1;
                    clock.advance_to(t);
                }
                Action::GiveUp(GateFailure::ChainNotReady { .. }) => break,
                other => panic!("unexpected {other:?}"),
            }
            assert!(sleeps <= PREREQ_MAX_POLLS, "no give-up");
        }
        // 120 reads total, the first one immediate, so 119 sleeps.
        assert_eq!(sleeps, 119);
        assert_eq!(clock.now_ns(), 238_000_000_000);
    }

    #[test]
    fn chain_ready_moves_to_the_gr_wait_without_sleeping() {
        let mut g = LaunchSequence::new(true);
        assert_eq!(g.step(0, obs(33, true, false)), Action::PollNow);
        assert_eq!(
            g.step(0, obs(33, true, false)),
            Action::SleepUntil(ms_to_ns(2_000))
        );
    }

    #[test]
    fn gr_persistent_is_best_effort_and_bounded_to_30s() {
        let clock = VirtualClock::new(0);
        let mut g = LaunchSequence::new(true);
        assert_eq!(g.step(0, obs(33, true, false)), Action::PollNow);
        for i in 0..GR_PERSISTENT_MAX_POLLS {
            match g.step(clock.now_ns(), obs(33, true, false)) {
                Action::SleepUntil(t) => clock.advance_to(t),
                Action::SendGo { attempt } => {
                    assert_eq!(attempt, 1);
                    assert_eq!(i, GR_PERSISTENT_MAX_POLLS - 1);
                    assert_eq!(clock.now_ns(), ms_to_ns(2_000) * u64::from(i));
                    return;
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        panic!("no go");
    }

    #[test]
    fn gr_persistent_present_goes_immediately() {
        let mut g = LaunchSequence::new(true);
        assert_eq!(g.step(0, obs(33, true, false)), Action::PollNow);
        assert_eq!(
            g.step(0, obs(33, true, true)),
            Action::SendGo { attempt: 1 }
        );
        assert_eq!(g.go_alarm_at(), Some(ms_to_ns(GO_ALARM_MS)));
    }

    #[test]
    fn three_go_attempts_with_alarm_and_backoff() {
        let clock = VirtualClock::new(0);
        let mut g = LaunchSequence::new(true);
        assert_eq!(g.step(0, obs(33, true, true)), Action::PollNow);
        assert_eq!(
            g.step(0, obs(33, true, true)),
            Action::SendGo { attempt: 1 }
        );

        // Attempt 1 fails immediately -> 5 s backoff.
        assert_eq!(g.on_go(0, false), Action::SleepUntil(ms_to_ns(5_000)));
        clock.advance_to(ms_to_ns(5_000));
        assert_eq!(
            g.step(clock.now_ns(), obs(33, true, true)),
            Action::SendGo { attempt: 2 }
        );

        // Attempt 2 times out at the 20 s alarm, then fails.
        clock.advance_to(ms_to_ns(5_000 + 20_000));
        assert_eq!(
            g.step(clock.now_ns(), obs(33, true, true)),
            Action::GoTimedOut { attempt: 2 }
        );
        assert_eq!(
            g.on_go(clock.now_ns(), false),
            Action::SleepUntil(ms_to_ns(30_000))
        );
        clock.advance_to(ms_to_ns(30_000));
        assert_eq!(
            g.step(clock.now_ns(), obs(33, true, true)),
            Action::SendGo { attempt: 3 }
        );

        // Attempt 3 is the last one.
        assert_eq!(
            g.on_go(clock.now_ns(), false),
            Action::GiveUp(GateFailure::GoFailed)
        );
        assert_eq!(g.failure(), Some(GateFailure::GoFailed));
    }

    #[test]
    fn third_attempt_can_succeed() {
        let mut g = LaunchSequence::new(true);
        let _ = g.step(0, obs(33, true, true));
        let _ = g.step(0, obs(33, true, true));
        let _ = g.on_go(0, false);
        let _ = g.step(ms_to_ns(5_000), obs(33, true, true));
        let _ = g.on_go(ms_to_ns(5_000), false);
        assert_eq!(
            g.step(ms_to_ns(10_000), obs(33, true, true)),
            Action::SendGo { attempt: 3 }
        );
        assert_eq!(g.on_go(ms_to_ns(10_000), true), Action::Started);
        assert!(g.started());
        assert_eq!(g.step(u64::MAX, obs(0, false, false)), Action::Started);
    }

    #[test]
    fn stale_crash_marker_does_not_skip_the_boot() {
        let mut guard = CrashGuard::new(true);
        assert!(guard.on_boot(), "stale marker reported");
        assert!(!guard.armed());
        // The sequence still runs to a go.
        let mut g = LaunchSequence::new(true);
        assert_eq!(g.step(0, obs(33, true, true)), Action::PollNow);
        assert_eq!(
            g.step(0, obs(33, true, true)),
            Action::SendGo { attempt: 1 }
        );
        guard.arm();
        assert!(guard.armed());
        guard.disarm();
        assert!(!guard.armed());
    }

    #[test]
    fn launcher_polls_forever_until_the_resource_appears() {
        let clock = VirtualClock::new(0);
        let mut l = LauncherGate::new();
        assert_eq!(l.text(), LAUNCHER_WAITING);
        for _ in 0..10_000 {
            match l.poll(clock.now_ns(), false) {
                LauncherAction::PollLater(t) => {
                    assert_eq!(t, clock.now_ns() + ms_to_ns(LAUNCHER_POLL_MS));
                    clock.advance_to(t);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(l.tries(), 10_000);
        assert_eq!(l.poll(clock.now_ns(), true), LauncherAction::Launch);
        assert_eq!(l.poll(clock.now_ns(), true), LauncherAction::Idle);
        assert_eq!(l.settle(LaunchOutcome::Started), LAUNCHER_STARTED);
    }

    #[test]
    fn launcher_texts_match_the_source_strings() {
        let mut l = LauncherGate::new();
        assert_eq!(l.settle(LaunchOutcome::BadPersonality), "bad personality");
        assert_eq!(l.settle(LaunchOutcome::NoGpu), "no GPU");
        assert_eq!(l.settle(LaunchOutcome::StartFailed), "start failed");
        assert_eq!(l.settle(LaunchOutcome::Started), "started");
    }

    #[test]
    fn fb_retry_gives_up_after_90() {
        let mut r = FbRetry::new();
        for i in 0..(FB_RETRY_MAX - 1) {
            assert_eq!(r.on_poll(false), Some(FbLog::Retry));
            assert!(r.should_retry(), "still below the cap after {}", i + 1);
        }
        // The 90th look logs the give-up instead of scheduling another.
        assert_eq!(
            r.on_poll(false),
            Some(FbLog::GaveUp {
                tries: FB_RETRY_MAX
            })
        );
        assert!(!r.should_retry());
    }

    #[test]
    fn fb_retry_arrival_stops_the_loop() {
        let mut r = FbRetry::new();
        let _ = r.on_poll(false);
        assert_eq!(r.on_poll(true), Some(FbLog::Arrived { tries: 1 }));
        assert!(!r.should_retry());
        assert_eq!(r.on_poll(true), None);
    }

    #[test]
    fn boot_hold_cap_releases_after_60s() {
        let clock = VirtualClock::new(0);
        let mut hold = BootHold::off();
        assert_eq!(hold.text(), "off");
        assert_eq!(hold.arm_change().busy_delta, 0);

        hold = BootHold::arm(clock.now_ns());
        assert_eq!(hold.text(), "holding");
        assert_eq!(
            hold.arm_change(),
            HoldChange {
                busy_delta: 1,
                property: Some("holding")
            }
        );
        clock.advance_to(ms_to_ns(BOOT_HOLD_CAP_MS) - 1);
        assert_eq!(hold.on_cap(clock.now_ns()).busy_delta, 0);
        clock.advance(1);
        assert_eq!(
            hold.on_cap(clock.now_ns()),
            HoldChange {
                busy_delta: -1,
                property: Some("cap")
            }
        );
        assert_eq!(hold.text(), "cap");
        // Idempotent afterwards.
        assert_eq!(hold.on_cap(clock.now_ns()).busy_delta, 0);
    }

    #[test]
    fn boot_hold_release_wins_over_the_cap() {
        let clock = VirtualClock::new(0);
        let mut hold = BootHold::arm(clock.now_ns());
        clock.advance(ms_to_ns(17_000));
        assert_eq!(
            hold.release(HoldReason::AcceleratorStarted),
            HoldChange {
                busy_delta: -1,
                property: Some("accelerator started")
            }
        );
        assert_eq!(hold.text(), "accelerator started");
        // The cap timer firing later must not release again.
        clock.advance_to(ms_to_ns(120_000));
        assert_eq!(hold.on_cap(clock.now_ns()).busy_delta, 0);
        // And stop is a no-op too.
        assert_eq!(hold.release(HoldReason::Stop).busy_delta, 0);
    }

    #[test]
    fn boot_hold_reason_texts() {
        assert_eq!(HoldReason::Stop.text(), "stop");
        assert_eq!(HoldReason::NoCapTimer.text(), "no cap timer");
        let mut hold = BootHold::arm(0);
        assert_eq!(
            hold.release(HoldReason::NoCapTimer).property,
            Some("no cap timer")
        );
    }

    #[test]
    fn start_sequence_order_matches_the_source() {
        assert_eq!(START_SEQUENCE.first(), Some(&StartStep::AllocateLocks));
        assert_eq!(START_SEQUENCE.last(), Some(&StartStep::ReleaseBootHold));
        assert_eq!(START_SEQUENCE.len(), 17);
        assert_eq!(step_index(StartStep::ReleaseBootHold), Some(16));
        assert!(step_index(StartStep::StampRegion) < step_index(StartStep::FamilyStart));
        assert!(step_index(StartStep::FamilyStart) < step_index(StartStep::PublishVersion));
        assert!(step_index(StartStep::PublishVersion) < step_index(StartStep::RemoveCfPlugInTypes));
        assert!(step_index(StartStep::NativeChannels) < step_index(StartStep::EnableAccelerator));
        assert!(
            step_index(StartStep::EnableAccelerator) < step_index(StartStep::PublishEnabledAtStart)
        );
        assert!(
            step_index(StartStep::PublishEnabledAtStart)
                < step_index(StartStep::DisplayMachineStart)
        );
        assert!(
            step_index(StartStep::DisplayMachineStart)
                < step_index(StartStep::PublishPipeCapabilities)
        );
        assert!(
            step_index(StartStep::PublishPipeCapabilities) < step_index(StartStep::RegisterService)
        );
        assert!(step_index(StartStep::RegisterService) < step_index(StartStep::AgdcService));
        assert!(step_index(StartStep::AgdcService) < step_index(StartStep::AliveCallout));
        assert!(step_index(StartStep::StartStats) < step_index(StartStep::ReleaseBootHold));
    }

    fn inputs(native: bool, region: Option<crate::ports::StampRegion>) -> StartInputs {
        StartInputs {
            provider: ServiceToken(1),
            version: "0.5.37",
            native_allowed: native,
            stamp_region: region,
            agdc_allowed: true,
            display_machine_started: false,
        }
    }

    #[test]
    fn start_requires_stamp_memory() {
        let mut port = crate::mock::MockPort::new();
        assert_eq!(
            start(&mut port, inputs(true, None), true, false),
            StartOutcome::NoStampMemory
        );
        assert!(!port.started, "the family start is never reached");
        assert_eq!(
            start(&mut port, inputs(true, None), false, true),
            StartOutcome::NoLocks
        );
        // The family itself refuses to start.
        port.start_error = Some(PortError::FamilyStartFailed);
        assert_eq!(
            start(&mut port, inputs(true, None), true, true),
            StartOutcome::FamilyStartFailed
        );
        // A refused stamp interrupt only turns the native path off; start
        // still succeeds (nativeStart sets stampGpuVa_ = 0).
        port.start_error = Some(PortError::StampInterruptRefused(IoReturn::Error));
        assert_eq!(
            start(&mut port, inputs(true, None), true, true),
            StartOutcome::Started
        );
        // And a successful start publishes the version and pipe capabilities.
        port.start_error = None;
        assert_eq!(
            start(&mut port, inputs(true, None), true, true),
            StartOutcome::Started
        );
        assert!(port.started);
        assert_eq!(port.text(props::VERSION), Some("0.5.37"));
        assert!(port.flag(props::ENABLED_AT_START).unwrap_or(false));
    }

    #[test]
    fn small_stamp_region_is_ignored_and_the_buffer_is_used() {
        let mut port = crate::mock::MockPort::new();
        let small = crate::ports::StampRegion {
            bar1_offset: 0x1000,
            gpu_va: 0x1_069F_0000,
            bytes: 0x800,
        };
        assert_eq!(
            start(&mut port, inputs(true, Some(small)), true, true),
            StartOutcome::Started
        );
        assert_eq!(
            start(&mut port, inputs(true, Some(small)), true, false),
            StartOutcome::NoStampMemory
        );
        // A big region removes the need for the fallback buffer.
        let big = crate::ports::StampRegion {
            bytes: 0xF000,
            ..small
        };
        assert_eq!(
            start(&mut port, inputs(true, Some(big)), true, false),
            StartOutcome::Started
        );
        // ... but not when nvaccel-native=0.
        assert_eq!(
            start(&mut port, inputs(false, Some(big)), true, false),
            StartOutcome::NoStampMemory
        );
    }

    #[test]
    fn poll_cadence_constants_are_the_sources() {
        assert_eq!(u64::from(PREREQ_MAX_POLLS) * PREREQ_POLL_MS, 240_000);
        assert_eq!(
            u64::from(GR_PERSISTENT_MAX_POLLS) * GR_PERSISTENT_POLL_MS,
            30_000
        );
        assert_eq!(GO_ATTEMPTS, 3);
        assert_eq!(GO_ALARM_MS, 20_000);
        assert_eq!(us_to_ns(1), 1_000);
        assert_eq!(u64::from(FB_RETRY_MAX) * FB_RETRY_MS, 180_000);
        assert_eq!(BOOT_HOLD_CAP_MS, 60_000);
    }
}
