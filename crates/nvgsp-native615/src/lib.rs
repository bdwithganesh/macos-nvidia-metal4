//! Pure state machine of the native615 runtime used by Metal and VideoToolbox.
//!
//! This crate is a hardware-free port of the *decision* half of the native615
//! code in `NVGspControl`. It never touches a register, a DMA buffer, IOKit or
//! the GSP RPC transport: a caller feeds it what it observed (a fault queue
//! header, a clock-sample reply, a memory allocation result) and gets back
//! either a validated plan or the `IOReturn` the C++ would have produced.
//!
//! Ported blocks (paths relative to
//! `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVGspControl`):
//!
//! | Source | Lines | Rust |
//! |---|---|---|
//! | `NVGspIsolation615.inc` slot table, `nativeClient615*` | 551-761 | [`slot`], [`gate`] |
//! | `NVGspIsolation615.inc` `recoverOwnedFault615` | 1371-1508 | [`fault::plan_external_cancel`], [`gate::recovery_gate`] |
//! | `NVGspClientGr615.inc` `runClientGr615` phases 0-7 | 1-1049 | [`stage`] |
//! | `NVGspNative615.inc` `initializeNative615` stage codes | 78-360 | [`stage`], [`gate::Observation`] |
//! | `NVGspControl.cpp` `clockSample615` / `boostCallout` / `nativeControl615` | 4490-4608 | [`boost`] |
//! | `NVGspControl.cpp` RC/MMU notice pairing | 8417-8442, 8575-8702 | [`fault::FaultTracker`] |
//! | `NVGspCore/NVGspFault615.hpp` record/queue/plan codecs | 1-169 | [`fault`] |
//! | `NVGspCore/NVGspClientGr615.hpp` client layout/constants | 1-175 | [`vas`], [`slot`] |
//! | `NVGspCore/NVGspExternalVas615.hpp` owned page tree | 1-95 | [`vas::external_layout`] |
//! | `NVGspCore/NVGspMmu615.hpp` VID/SYS PTE encoding | 1-27 | [`vas::encode_vid`] |
//!
//! Deliberately not modelled: the RPC marshalling (`userRpcImpl`, control
//! builders/reply decoders, already ported in `nvgsp-gsp`), VRAM heap
//! bookkeeping, DMA mapping and every register read or write. Those are inputs
//! here: [`fault::CancelRegs`], [`vas::AllocEnv`], [`boost::ClockReport`], ...
//! See `docs/PORT-nvgsp-native615.md` for the coverage table and deferred list.
//!
//! The crate is `no_std`: it allocates nothing and uses no floating point, so
//! the same code can be linked into the kernel-side staticlib.
#![no_std]
#![forbid(unsafe_code)]

pub mod boost;
pub mod error;
pub mod fault;
pub mod gate;
pub mod slot;
pub mod stage;
pub mod vas;

pub use error::Return;
pub use fault::{
    CancelAdvance, CancelPlan, CancelRegs, FaultError, FaultQueueHeader, FaultRecord, FaultTracker,
    GmmuStaticInfo, NoticeOutcome, RcEvent, RcOutcome, ShadowFaultPlan, VideoChannelView,
    advance_cancel_get, decode_record, non_replayable_plan, owned_cross_vas_denial,
    owned_read_only_denial, plan_external_cancel, plan_owned_cancel, replayable_plan,
};
pub use gate::{
    ClientOp, ClientView, ExpectedObservation, Observation, ObservationVerdict, OwnedRecoveryState,
    RuntimeGates, attempted_result, cancel_gate, client_gate, dispatch_gate, isolation_gate,
    owned_recovery_gate, recovery_gate, refused_slot_is_local, teardown_gate, video_gate,
};
pub use slot::{
    CLIENT_SLOTS, ClientKind, ClientMode, ClientSlot, CloseOutcome, ConnId, CreateGrant,
    Reservation, Reservations, SlotTable, TeardownAttempt, VideoBind, VideoChannel, video_engine,
};
pub use stage::{
    BootstrapStage, CLIENT_STAGES, ClientPhase, PhaseError, PhaseMachine, Progress, Stage,
};
pub use vas::{
    AllocEnv, AllocPlan, ExternalLayout, ExternalLayoutEnv, GrLayoutInput, LayoutError, MapRun,
    PageKind, PteSpec, PteTarget, QueryEntry, QueryError, QueryRegion, WindowParams, alloc_plan,
    decode_aperture, decode_kind, decode_privileged, decode_read_only, decode_valid, encode_pte,
    encode_sys, encode_vid, external_layout, external_tree_bytes, external_tree_tables,
    plan_map_run, plan_query_region, validate_window,
};

/// Crate version string, independent of the driver version.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The native615 epoch value at which client work is admitted: post-init
/// phase 27. Any other value fails every native gate closed.
pub const NATIVE_READY_PHASE: u32 = 27;

/// Root-proven compute sequence before a replayable client may be created.
pub const PROVEN_SEQUENCE: u32 = 3;
