//! Privilege, reset-generation and dispatch policy.
//!
//! The order below is the order of `IOAccelNVGspUserClient::externalMethod`
//! (`NVGspControlUserClient.cpp:390-497`) and it is observable by userspace:
//!
//! 1. selector 37 is answered before the table (so it is available to normal
//!    clients and its own argument checks are the only ones that run);
//! 2. an unregistered selector is `kIOReturnUnsupported` - even for a normal
//!    client, because the bounds check precedes the admin check;
//! 3. the admin gate (`kIOReturnNotPrivileged`) precedes argument validation,
//!    so a normal client probing an admin selector never learns whether its
//!    arguments were well formed;
//! 4. the reset-generation gate (`kIOReturnNotReady` while a reset runs,
//!    `kIOReturnOffline` when the client predates a reset) precedes the IOKit
//!    dispatch size checks, so a stale client that sends the wrong number of
//!    scalars is told about the generation, not about the scalars;
//! 5. only then do the `IOExternalMethodDispatch` count/size checks run, and
//!    finally the handler's own argument rules.
//!
//! Nothing here touches a driver object, allocates or copies.

use crate::call::Call;
use crate::error::IoReturn;
use crate::rules::{self, Plan};
use crate::table::{Access, Dispatch, Entry, Handler, lookup};

/// `kIOClientPrivilegeAdministrator`.
pub const ADMIN_PRIVILEGE_KEY: &str = "root";

/// Result of `clientHasPrivilege(securityID, kIOClientPrivilegeAdministrator)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Privilege {
    /// `clientHasPrivilege` returned `kIOReturnSuccess`.
    Administrator,
    /// Every other client, including desktop apps.
    Normal,
}

impl Privilege {
    /// Map the boolean captured in `initWithTask`.
    pub const fn from_admin_flag(administrator: bool) -> Self {
        if administrator {
            Privilege::Administrator
        } else {
            Privilege::Normal
        }
    }

    /// Whether this client may call admin-only selectors.
    pub const fn is_administrator(self) -> bool {
        matches!(self, Privilege::Administrator)
    }
}

/// Why a call was rejected, before any handler ran.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rule {
    /// Selector past the end of the dispatch table.
    UnknownSelector,
    /// Admin-only selector called by a normal client.
    NotAdministrator,
    /// The handler repeats the admin check (RPC, diagnostics) and denied.
    HandlerNotAdministrator,
    /// A GPU reset is in progress (`resetBusy_`).
    ResetInProgress,
    /// The client was opened before the current GPU reset generation.
    StaleGeneration,
    /// The driver object is gone (`driver_ == nullptr`).
    NoDriver,
    /// `scalarInputCount` does not match the dispatch entry.
    ScalarInputCount,
    /// `structureInputSize` does not match the dispatch entry.
    StructureInputSize,
    /// `scalarOutputCount` does not match the dispatch entry.
    ScalarOutputCount,
    /// `structureOutputSize` does not match the dispatch entry.
    StructureOutputSize,
    /// No `structureInput` pointer / descriptor.
    StructureInputMissing,
    /// Structure input shorter than the handler's minimum.
    StructureInputTooSmall,
    /// Structure input longer than the handler's maximum.
    StructureInputTooLarge,
    /// Structure input length is not a multiple of the element/word size.
    StructureInputMisaligned,
    /// No `structureOutput` pointer.
    StructureOutputMissing,
    /// Structure output shorter than the handler requires.
    StructureOutputTooSmall,
    /// Structure output longer than the handler accepts.
    StructureOutputTooLarge,
    /// No `scalarOutput` pointer where the handler requires one.
    ScalarOutputMissing,
    /// A count scalar is zero or above the handler's limit.
    CountOutOfRange,
    /// A 64-bit scalar carries data in bits 63:32 that must be zero.
    HighBitsSet,
    /// Video engine index above the handler's limit.
    EngineOutOfRange,
    /// Native615 op not implemented by this selector.
    OperationOutOfRange,
    /// Scalar count does not match one of the handler's accepted shapes.
    ScalarShape,
    /// `nativeClientSubmit615` flag bits outside `0xf`.
    FlagBits,
    /// `commit` before the admin client mapped the package (type 0).
    PackageNotMapped,
    /// `commit` length outside `[32, 128 MiB]`.
    PackageLength,
    /// The package was staged already (`kIOReturnExclusiveAccess`).
    PackageAlreadyStaged,
    /// The package bytes do not parse.
    PackageMalformed,
    /// The package has no ucodes entry (always true for a v1 package).
    PackageUcodesMissing,
    /// The GPU registers could not be read or report no framebuffer.
    RegistersNotReady,
    /// One of the package staging stages failed.
    StagingFailed,
    /// `nativeDiag615` needs the first eight input bytes to read `op`.
    StructureInputHeadUnavailable,
    /// `nativeDiag615` op is neither 1 nor 2.
    UnsupportedOperation,
    /// The caller asked for admin-only `nativeClientSubmit615` display flags.
    FlagsRequireAdministrator,
}

impl Rule {
    /// Short stable identifier, used by tests and logs.
    pub const fn as_str(self) -> &'static str {
        match self {
            Rule::UnknownSelector => "unknown-selector",
            Rule::NotAdministrator => "not-administrator",
            Rule::HandlerNotAdministrator => "handler-not-administrator",
            Rule::ResetInProgress => "reset-in-progress",
            Rule::StaleGeneration => "stale-generation",
            Rule::NoDriver => "no-driver",
            Rule::ScalarInputCount => "scalar-input-count",
            Rule::StructureInputSize => "structure-input-size",
            Rule::ScalarOutputCount => "scalar-output-count",
            Rule::StructureOutputSize => "structure-output-size",
            Rule::StructureInputMissing => "structure-input-missing",
            Rule::StructureInputTooSmall => "structure-input-too-small",
            Rule::StructureInputTooLarge => "structure-input-too-large",
            Rule::StructureInputMisaligned => "structure-input-misaligned",
            Rule::StructureOutputMissing => "structure-output-missing",
            Rule::StructureOutputTooSmall => "structure-output-too-small",
            Rule::StructureOutputTooLarge => "structure-output-too-large",
            Rule::ScalarOutputMissing => "scalar-output-missing",
            Rule::CountOutOfRange => "count-out-of-range",
            Rule::HighBitsSet => "high-bits-set",
            Rule::EngineOutOfRange => "engine-out-of-range",
            Rule::OperationOutOfRange => "operation-out-of-range",
            Rule::ScalarShape => "scalar-shape",
            Rule::FlagBits => "flag-bits",
            Rule::PackageNotMapped => "package-not-mapped",
            Rule::PackageLength => "package-length",
            Rule::PackageAlreadyStaged => "package-already-staged",
            Rule::PackageMalformed => "package-malformed",
            Rule::PackageUcodesMissing => "package-ucodes-missing",
            Rule::RegistersNotReady => "registers-not-ready",
            Rule::StagingFailed => "staging-failed",
            Rule::StructureInputHeadUnavailable => "structure-input-head-unavailable",
            Rule::UnsupportedOperation => "unsupported-operation",
            Rule::FlagsRequireAdministrator => "flags-require-administrator",
        }
    }
}

/// A rejected call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Denied {
    /// Selector that was requested, when it is a registered one.
    pub selector: Option<u32>,
    /// Value to return to userspace.
    pub code: IoReturn,
    /// First failing rule.
    pub rule: Rule,
}

/// An accepted call plus what the handler will do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Allowed {
    /// Selector.
    pub selector: u32,
    /// Registered dispatch variant (one per selector).
    pub dispatch: Dispatch,
    /// C++ function the selector dispatches to.
    pub handler: Handler,
    /// Validated execution plan.
    pub plan: Plan,
}

/// Outcome of the pre-handler gate.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Decision {
    /// Passed every check; the handler may run.
    Allowed(Allowed),
    /// Rejected; no handler, no copy, no allocation ran.
    Denied(Denied),
}

impl Decision {
    /// Whether the call may proceed.
    pub const fn is_allowed(self) -> bool {
        matches!(self, Decision::Allowed(_))
    }

    /// The `IOReturn` to hand back.
    pub const fn code(self) -> IoReturn {
        match self {
            Decision::Allowed(_) => IoReturn::Success,
            Decision::Denied(denied) => denied.code,
        }
    }

    /// The allowed payload, if any.
    pub const fn allowed(self) -> Option<Allowed> {
        match self {
            Decision::Allowed(allowed) => Some(allowed),
            Decision::Denied(_) => None,
        }
    }

    /// The denial, if any.
    pub const fn denied(self) -> Option<Denied> {
        match self {
            Decision::Denied(denied) => Some(denied),
            Decision::Allowed(_) => None,
        }
    }
}

/// Per-client state that the boundary checks read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClientState {
    /// Result of the `kIOClientPrivilegeAdministrator` check.
    pub privilege: Privilege,
    /// `driver_ != nullptr`.
    pub driver_present: bool,
    /// `package_ != nullptr` - an admin client mapped `clientMemoryForType(0)`.
    pub package_mapped: bool,
    /// `resetGen_`, captured in `start()`.
    pub generation_at_open: u32,
    /// `driver_->resetGeneration()` = `gpuResets_ + genEnd_`.
    pub driver_generation: u32,
    /// `driver_->resetBusy()`.
    pub reset_busy: bool,
    /// `driver_->ownChannelAuto()` (NVRAM `nvgsp-ownchannel=1`).
    pub own_channel_auto: bool,
    /// `ownTries_`, the auto-channel attempt counter.
    pub own_channel_tries: u8,
}

impl Default for ClientState {
    fn default() -> Self {
        ClientState {
            privilege: Privilege::Normal,
            driver_present: true,
            package_mapped: false,
            generation_at_open: 0,
            driver_generation: 0,
            reset_busy: false,
            own_channel_auto: false,
            own_channel_tries: 0,
        }
    }
}

impl ClientState {
    /// An administrator client on a live, reset-free driver.
    pub const fn administrator() -> Self {
        ClientState {
            privilege: Privilege::Administrator,
            driver_present: true,
            package_mapped: false,
            generation_at_open: 0,
            driver_generation: 0,
            reset_busy: false,
            own_channel_auto: false,
            own_channel_tries: 0,
        }
    }

    /// A normal (non-root) client on a live, reset-free driver.
    pub const fn normal() -> Self {
        ClientState {
            privilege: Privilege::Normal,
            ..ClientState::administrator()
        }
    }

    /// The exact `generationStatus()` body from lines 384-388.
    pub const fn generation_status(&self) -> IoReturn {
        if !self.driver_present {
            return IoReturn::Offline;
        }
        if self.reset_busy {
            return IoReturn::NotReady;
        }
        if self.generation_at_open != self.driver_generation {
            return IoReturn::Offline;
        }
        IoReturn::Success
    }

    /// Whether the pre-dispatch auto-channel block would run for `entry`.
    pub const fn should_open_own_channel(&self, entry: &Entry) -> bool {
        self.own_channel_tries < OwnChannelBudget::MAX_TRIES
            && self.driver_present
            && entry.auto_channel
            && self.own_channel_auto
    }

    /// Validate `call` and decide whether the handler may run.
    pub fn evaluate(&self, call: &Call) -> Decision {
        let Some(entry) = lookup(call.selector) else {
            return denied(
                Some(call.selector),
                IoReturn::Unsupported,
                Rule::UnknownSelector,
            );
        };

        if entry.dispatch == Dispatch::GenerationStatus {
            return self.evaluate_generation_query(call);
        }

        if entry.access == Access::Administrator && !self.privilege.is_administrator() {
            return denied(
                Some(entry.selector),
                IoReturn::NotPrivileged,
                Rule::NotAdministrator,
            );
        }

        if entry.generation_gate {
            match self.generation_status() {
                IoReturn::Success => {}
                IoReturn::NotReady => {
                    return denied(
                        Some(entry.selector),
                        IoReturn::NotReady,
                        Rule::ResetInProgress,
                    );
                }
                _ => {
                    let rule = if self.driver_present {
                        Rule::StaleGeneration
                    } else {
                        Rule::NoDriver
                    };
                    return denied(Some(entry.selector), IoReturn::Offline, rule);
                }
            }
        }

        // IOKit's IOExternalMethodDispatch checks, in the same order.
        if !entry.scalar_input.accepts(call.scalars_in.len()) {
            return denied(
                Some(entry.selector),
                IoReturn::BadArgument,
                Rule::ScalarInputCount,
            );
        }
        if !entry.structure_input.accepts(call.struct_in.len() as u32) {
            return denied(
                Some(entry.selector),
                IoReturn::BadArgument,
                Rule::StructureInputSize,
            );
        }
        if !entry.scalar_output.accepts(call.scalar_out_count) {
            return denied(
                Some(entry.selector),
                IoReturn::BadArgument,
                Rule::ScalarOutputCount,
            );
        }
        if !entry.structure_output.accepts(call.struct_out.len()) {
            return denied(
                Some(entry.selector),
                IoReturn::BadArgument,
                Rule::StructureOutputSize,
            );
        }

        match rules::validate(&entry, self, call) {
            Ok(mut plan) => {
                plan.auto_channel_open = self.should_open_own_channel(&entry);
                Decision::Allowed(Allowed {
                    selector: entry.selector,
                    dispatch: entry.dispatch,
                    handler: entry.handler(),
                    plan,
                })
            }
            Err((rule, code)) => denied(Some(entry.selector), code, rule),
        }
    }

    /// Selector 37, answered before the table (lines 395-402).
    fn evaluate_generation_query(&self, call: &Call) -> Decision {
        let selector = Some(call.selector);
        if !call.scalars_in.is_empty() {
            return denied(selector, IoReturn::BadArgument, Rule::ScalarInputCount);
        }
        if call.struct_in.present() || !call.struct_in.is_empty() {
            return denied(selector, IoReturn::BadArgument, Rule::StructureInputSize);
        }
        if call.scalar_out_count != 1 {
            return denied(selector, IoReturn::BadArgument, Rule::ScalarOutputCount);
        }
        if !call.scalar_out_present {
            return denied(selector, IoReturn::BadArgument, Rule::ScalarOutputMissing);
        }
        match self.generation_status() {
            IoReturn::Success => {
                let mut plan = Plan::base(Handler::GenerationStatus);
                plan.writes_scalar_out = 1;
                plan.scalar_out_value = Some(u64::from(self.generation_at_open));
                Decision::Allowed(Allowed {
                    selector: 37,
                    dispatch: Dispatch::GenerationStatus,
                    handler: Handler::GenerationStatus,
                    plan,
                })
            }
            IoReturn::NotReady => denied(selector, IoReturn::NotReady, Rule::ResetInProgress),
            _ => {
                let rule = if self.driver_present {
                    Rule::StaleGeneration
                } else {
                    Rule::NoDriver
                };
                denied(selector, IoReturn::Offline, rule)
            }
        }
    }
}

fn denied(selector: Option<u32>, code: IoReturn, rule: Rule) -> Decision {
    Decision::Denied(Denied {
        selector,
        code,
        rule,
    })
}

/// `ownTries_` state machine for the automatic own-GR-channel open
/// (`0.178.6/0.178.10`: three attempts, success pins it at three).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct OwnChannelBudget {
    /// Attempts made so far (`ownTries_`).
    pub tries: u8,
}

impl OwnChannelBudget {
    /// The source's `ownTries_ < 3` bound.
    pub const MAX_TRIES: u8 = 3;

    /// Whether another open should be attempted.
    pub const fn should_attempt(&self) -> bool {
        self.tries < Self::MAX_TRIES
    }

    /// Record the result: success pins the counter, failure advances it.
    pub fn record(&mut self, opened: bool) {
        self.tries = if opened {
            Self::MAX_TRIES
        } else {
            self.tries.saturating_add(1)
        };
    }
}
