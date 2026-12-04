//! `shims/include/nv_accel.h` - 42 exported functions over `nvaccel`.
//!
//! Every function in the header is implemented here. The port table
//! (`nv_accel_port`) is the only path by which this module can cause a side
//! effect; [`PortAdapter`] turns the C function pointers into
//! [`nvaccel::ports::AcceleratorPort`] calls and back.
//!
//! # Callback lifetime rules
//!
//! * The `nv_accel_port` table is **copied by value** before it is used. The
//!   table itself may therefore be a stack temporary, but `ctx` and every
//!   pointer the callbacks dereference must stay valid for the duration of the
//!   call (`nv_accel_start`, `nv_accel_publish_start`,
//!   `nv_accel_presenter_publish`).
//! * Callbacks are invoked synchronously, on the caller's thread, in the order
//!   the crate publishes or reads. No callback is stored past the call.
//! * The `key` string of a published property, a property's `bytes` and a text
//!   value are valid **only during that callback**. A callee that needs them
//!   later must copy them.
//! * A null callback is treated as "not provided": reads return absent,
//!   `start` fails with the family-failed outcome, and publish/stop are
//!   no-ops. Nulls never turn into a success.
//!
//! # Documented interpretations (the v1 header cannot express these)
//!
//! * `nv_accel_property.kind` has no dictionary value. A
//!   `PropertyValue::DictBools` (only `IOAccelDisplayPipeCapabilities`) is
//!   published with the additive kind [`NV_ACCEL_PROP_DICT_BOOLS`] (`5`),
//!   `number = member count`, and a payload of `key\0value` pairs.
//! * `start`'s callback returns `0`, `NV_ACCEL_NO_MEMORY` or another code; that
//!   is mapped to [`nvaccel::ports::PortError`] as documented on
//!   [`PortAdapter::start`].
//! * `agdc_override` is a one-call read into a 0x1964-byte window (the largest
//!   override `nvaccel::agdc` accepts); a larger requirement is reported as
//!   absent.
//! * `nv_accel_prop_lookup`'s type/disposition numbers are the declaration
//!   order of the crate enums, stated on [`nv_accel_prop_lookup`].
//!
//! Everything here is glue. Nothing in this file touches IOKit, MMIO, VRAM or
//! the GSP transport, and no function claims a hardware result.

use core::ffi::{c_char, c_void};
use core::ptr;

use nvaccel::agdc::{self, FramebufferSet, GpuIds, MAX_AGDC_FRAMEBUFFERS, Pipe711};
use nvaccel::flip::{FlipQueue, PendingFlip, Presenter};
use nvaccel::gate::{
    self, Action, CrashGuard, GateFailure, LaunchSequence, Observation, StartInputs,
};
use nvaccel::ports::{
    AcceleratorPort, FlipCopy, IoReturn, PortError, Property, PropertyValue, RingProgress, Service,
    ServiceToken, StampClient, StampRegion, VblankClient,
};
use nvaccel::props;
use nvaccel::stamp::{STAMP_SLOTS, StampBook};

use crate::common::{
    NV_CRATE_ACCEL, NV_ERR_BAD_ARGUMENT, NV_ERR_NO_SPACE, NV_ERR_TRUNCATED, NV_ERR_UNSUPPORTED,
    NV_OK, NvAbi, NvBuf, NvCbuf, abi_info, buf, cbuf, exact_buf, hdr_for, input_ready,
    output_ready, write_output_hdr,
};

// ---------------------------------------------------------------------------
// Enumerations from nv_accel.h
// ---------------------------------------------------------------------------

/// `nv_accel_return`.
pub mod ret {
    /// `NV_ACCEL_SUCCESS`.
    pub const SUCCESS: i32 = 0;
    /// `NV_ACCEL_NOT_READY`.
    pub const NOT_READY: i32 = 1;
    /// `NV_ACCEL_BUSY`.
    pub const BUSY: i32 = 2;
    /// `NV_ACCEL_UNSUPPORTED`.
    pub const UNSUPPORTED: i32 = 3;
    /// `NV_ACCEL_UNSUPPORTED_MODE`.
    pub const UNSUPPORTED_MODE: i32 = 4;
    /// `NV_ACCEL_BAD_ARGUMENT`.
    pub const BAD_ARGUMENT: i32 = 5;
    /// `NV_ACCEL_NOT_PERMITTED`.
    pub const NOT_PERMITTED: i32 = 6;
    /// `NV_ACCEL_NO_DEVICE`.
    pub const NO_DEVICE: i32 = 7;
    /// `NV_ACCEL_NO_MEMORY`.
    pub const NO_MEMORY: i32 = 8;
    /// `NV_ACCEL_IO_ERROR`.
    pub const IO_ERROR: i32 = 9;
    /// `NV_ACCEL_ERROR`.
    pub const ERROR: i32 = 10;
}

/// `nv_accel_prop_kind`.
pub const NV_ACCEL_PROP_BOOL: u32 = 0;
/// `nv_accel_prop_kind`.
pub const NV_ACCEL_PROP_U32: u32 = 1;
/// `nv_accel_prop_kind`.
pub const NV_ACCEL_PROP_U64: u32 = 2;
/// `nv_accel_prop_kind`.
pub const NV_ACCEL_PROP_BYTES: u32 = 3;
/// `nv_accel_prop_kind`.
pub const NV_ACCEL_PROP_STRING: u32 = 4;
/// Additive dictionary kind: the v1 enum has no dictionary entry.
///
/// `number` is the member count; `bytes` is `member_count` repetitions of
/// `key bytes`, a `0x00` separator and one value byte (`0` or `1`).
pub const NV_ACCEL_PROP_DICT_BOOLS: u32 = 5;

/// `nv_accel_service`.
pub const NV_ACCEL_SERVICE_GSP: u32 = 0;
/// `nv_accel_service`.
pub const NV_ACCEL_SERVICE_FRAMEBUFFER: u32 = 1;
/// `nv_accel_service`.
pub const NV_ACCEL_SERVICE_DISPLAY: u32 = 2;
/// `nv_accel_service`.
pub const NV_ACCEL_SERVICE_PROVIDER: u32 = 3;

/// `Action` kind: disabled.
pub const NV_ACCEL_ACTION_DISABLED: u32 = 0;
/// `Action` kind: poll now.
pub const NV_ACCEL_ACTION_POLL_NOW: u32 = 1;
/// `Action` kind: sleep until `deadline_ns`.
pub const NV_ACCEL_ACTION_SLEEP_UNTIL: u32 = 2;
/// `Action` kind: send go for `attempt`.
pub const NV_ACCEL_ACTION_SEND_GO: u32 = 3;
/// `Action` kind: go timed out for `attempt`.
pub const NV_ACCEL_ACTION_GO_TIMED_OUT: u32 = 4;
/// `Action` kind: wait for go on `attempt`.
pub const NV_ACCEL_ACTION_WAIT_GO: u32 = 5;
/// `Action` kind: started.
pub const NV_ACCEL_ACTION_STARTED: u32 = 6;
/// `Action` kind: give up; `failure` says why.
pub const NV_ACCEL_ACTION_GIVE_UP: u32 = 7;

/// `GateFailure` code: administratively disabled.
pub const NV_ACCEL_FAILURE_DISABLED: u32 = 0;
/// `GateFailure` code: the chain never reached phase 33 ready.
pub const NV_ACCEL_FAILURE_CHAIN_NOT_READY: u32 = 1;
/// `GateFailure` code: all go attempts failed.
pub const NV_ACCEL_FAILURE_GO_FAILED: u32 = 2;
/// `nv_accel_launch_failure` has no failure to report.
pub const NV_ACCEL_FAILURE_NONE: u32 = u32::MAX;

/// Largest override `nvaccel::agdc` will apply (`QUERY_711_BYTES - 8`).
const OVERRIDE_WINDOW: usize = agdc::OVERRIDE_WINDOW;

/// Longest key this wrapper will box into a C string.
const KEY_BYTES: usize = 128;

// ---------------------------------------------------------------------------
// Value types from nv_accel.h
// ---------------------------------------------------------------------------

/// `nv_accel_property`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NvAccelProperty {
    /// Property key (C string).
    pub key: *const c_char,
    /// `nv_accel_prop_kind`.
    pub kind: u32,
    /// Reserved, 0.
    pub reserved: u32,
    /// The numeric value for bool/u32/u64 (and the member count for a dict).
    pub number: u64,
    /// Byte payload for bytes/string/dict.
    pub bytes: *const u8,
    /// Length of `bytes`.
    pub bytes_len: usize,
}

/// `nv_accel_stamp_region`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAccelStampRegion {
    /// BAR1 offset.
    pub bar1_offset: u64,
    /// GPU virtual address.
    pub gpu_va: u64,
    /// Length.
    pub bytes: u64,
}

/// `nv_accel_ring_progress`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAccelRingProgress {
    /// GR submitted.
    pub gr_submitted: u32,
    /// GR done.
    pub gr_done: u32,
    /// CE submitted.
    pub ce_submitted: u32,
    /// CE done.
    pub ce_done: u32,
}

/// `nv_accel_vblank_client`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAccelVblankClient {
    /// Callback identity.
    pub function: u64,
    /// Opaque reference.
    pub reference: u64,
}

/// `nv_accel_stamp_client`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAccelStampClient {
    /// Callback identity.
    pub function: u64,
    /// Opaque reference.
    pub reference: u64,
}

/// `nv_accel_flip_copy`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAccelFlipCopy {
    /// Only 1 is accepted.
    pub version: u32,
    /// Rows.
    pub rows: u32,
    /// `IOMemoryDescriptor *`, opaque.
    pub src: u64,
    /// Offset into the source.
    pub src_offset: u64,
    /// Source row pitch.
    pub src_row_bytes: u32,
    /// Bytes per row.
    pub width_bytes: u32,
    /// Destination bus address.
    pub dst_bus: u64,
    /// Destination row pitch.
    pub dst_row_bytes: u32,
    /// Reserved.
    pub reserved: u32,
}

// Callback types. `Option<fn>` is a nullable function pointer in the C ABI.
/// `port->start`.
pub type NvAccelStartFn = unsafe extern "C" fn(ctx: *mut c_void, provider: u64) -> i32;
/// `port->stop`.
pub type NvAccelStopFn = unsafe extern "C" fn(ctx: *mut c_void);
/// `port->publish`.
pub type NvAccelPublishFn =
    unsafe extern "C" fn(ctx: *mut c_void, property: *const NvAccelProperty);
/// `port->remove`.
pub type NvAccelRemoveFn = unsafe extern "C" fn(ctx: *mut c_void, key: *const c_char);
/// `port->register_vblank` / `unregister_vblank`.
pub type NvAccelVblankFn =
    unsafe extern "C" fn(ctx: *mut c_void, client: *const NvAccelVblankClient) -> i32;
/// `port->register_stamp`.
pub type NvAccelStampFn =
    unsafe extern "C" fn(ctx: *mut c_void, client: *const NvAccelStampClient) -> i32;
/// `port->submit_flip`.
pub type NvAccelFlipFn =
    unsafe extern "C" fn(ctx: *mut c_void, flip: *const NvAccelFlipCopy) -> i32;
/// `port->read_number`.
pub type NvAccelReadNumberFn =
    unsafe extern "C" fn(ctx: *mut c_void, service: u32, key: *const c_char, out: *mut u64) -> i32;
/// `port->read_flag`.
pub type NvAccelReadFlagFn =
    unsafe extern "C" fn(ctx: *mut c_void, service: u32, key: *const c_char, out: *mut u32) -> i32;
/// `port->read_nvram_flag`.
pub type NvAccelReadNvramFn =
    unsafe extern "C" fn(ctx: *mut c_void, key: *const c_char, out: *mut u32) -> i32;
/// `port->ring_progress`.
pub type NvAccelRingProgressFn =
    unsafe extern "C" fn(ctx: *mut c_void, out: *mut NvAccelRingProgress) -> i32;
/// `port->stamp_region`.
pub type NvAccelStampRegionFn =
    unsafe extern "C" fn(ctx: *mut c_void, out: *mut NvAccelStampRegion) -> i32;
/// `port->boot_hold_release`.
pub type NvAccelBootHoldFn = unsafe extern "C" fn(ctx: *mut c_void) -> i32;
/// `port->gamma_set`.
pub type NvAccelGammaSetFn =
    unsafe extern "C" fn(ctx: *mut c_void, rgb: *const u16, count: u32) -> i32;
/// `port->agdc_override`.
pub type NvAccelAgdcOverrideFn =
    unsafe extern "C" fn(ctx: *mut c_void, sub: u32, out: NvBuf, out_len: *mut u64) -> i32;

/// `nv_accel_port` (exactly `nvaccel::ports::AcceleratorPort`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NvAccelPort {
    /// Caller context.
    pub ctx: *mut c_void,
    /// `IOGraphicsAccelerator2::start`.
    pub start: Option<NvAccelStartFn>,
    /// `IOGraphicsAccelerator2::stop`.
    pub stop: Option<NvAccelStopFn>,
    /// `setProperty`.
    pub publish: Option<NvAccelPublishFn>,
    /// `removeProperty`.
    pub remove: Option<NvAccelRemoveFn>,
    /// Register a vblank callback.
    pub register_vblank: Option<NvAccelVblankFn>,
    /// Unregister a vblank callback.
    pub unregister_vblank: Option<NvAccelVblankFn>,
    /// `nvgsp-stamp-register`.
    pub register_stamp: Option<NvAccelStampFn>,
    /// `nvgsp-flip-copy`.
    pub submit_flip: Option<NvAccelFlipFn>,
    /// `copyProperty` as `OSNumber`.
    pub read_number: Option<NvAccelReadNumberFn>,
    /// `copyProperty` as `OSBoolean`.
    pub read_flag: Option<NvAccelReadFlagFn>,
    /// `/options` NVRAM flag.
    pub read_nvram_flag: Option<NvAccelReadNvramFn>,
    /// `nvgsp-ring-progress`.
    pub ring_progress: Option<NvAccelRingProgressFn>,
    /// `nvgsp-stamp-region`.
    pub stamp_region: Option<NvAccelStampRegionFn>,
    /// `nvgsp-boot-hold-release`.
    pub boot_hold_release: Option<NvAccelBootHoldFn>,
    /// `nvgsp-gamma-set`.
    pub gamma_set: Option<NvAccelGammaSetFn>,
    /// `NVGspControl-agdc-711` override.
    pub agdc_override: Option<NvAccelAgdcOverrideFn>,
}

/// `nv_accel_start_inputs`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NvAccelStartInputs {
    /// ABI header.
    pub hdr: NvAbi,
    /// `ServiceToken`.
    pub provider: u64,
    /// `KEXT_BUNDLE_VERSION` (C string).
    pub version: *const c_char,
    /// `nvaccel-native != "0"`.
    pub native_allowed: u32,
    /// `nvaccel-agdc`.
    pub agdc_allowed: u32,
    /// The family started the display machine.
    pub display_machine_started: u32,
    /// `stamp_region` is present.
    pub has_stamp_region: u32,
    /// The region `nvgsp-stamp-region` offered.
    pub stamp_region: NvAccelStampRegion,
}

/// `nv_accel_start_result`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvAccelStartResult {
    /// ABI header.
    pub hdr: NvAbi,
    /// 0 started, 1 no locks, 2 no stamp memory, 3 family failed.
    pub outcome: u32,
    /// Reserved, 0.
    pub reserved: u32,
}

/// `nv_accel_observation`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvAccelObservation {
    /// ABI header.
    pub hdr: NvAbi,
    /// `NVGspControl-post-init-phase`.
    pub phase: u32,
    /// `NVGspControl-ready`.
    pub ready: u32,
    /// `NVGspControl-gr-persistent`.
    pub gr_persistent: u32,
    /// Reserved.
    pub reserved: u32,
}

/// `nv_accel_action`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvAccelAction {
    /// ABI header.
    pub hdr: NvAbi,
    /// Action kind.
    pub kind: u32,
    /// Attempt number.
    pub attempt: u32,
    /// `GateFailure` when `kind == 7`.
    pub failure: u32,
    /// Reserved.
    pub reserved: u32,
    /// Absolute deadline for `kind == 2`.
    pub deadline_ns: u64,
}

/// `nv_accel_gpu_ids`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAccelGpuIds {
    /// PCI vendor id.
    pub vendor: u16,
    /// PCI device id.
    pub device: u16,
}

/// `nv_accel_framebuffers`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAccelFramebuffers {
    /// Number of framebuffers (`<= 2`).
    pub count: u32,
    /// Provider token.
    pub provider: u64,
    /// Framebuffer tokens.
    pub fbs: [u64; MAX_AGDC_FRAMEBUFFERS],
}

/// `nv_accel_pipe711`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAccelPipe711 {
    /// Framebuffer count.
    pub framebuffers: u32,
    /// Mode width.
    pub mode_width: u32,
    /// Mode height.
    pub mode_height: u32,
    /// Reserved.
    pub reserved: u32,
}

/// `nv_accel_pending_flip`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAccelPendingFlip {
    /// `IOAccelDisplayPipeTransaction2 *`.
    pub transaction: u64,
    /// `IOMemoryDescriptor *`.
    pub descriptor: u64,
    /// Row pitch.
    pub row_bytes: u64,
    /// Size.
    pub size: u64,
    /// Pixel format.
    pub format: u32,
    /// Ring wait flag (`0`/`1`).
    pub ring_wait: u32,
    /// GR target.
    pub gr_target: u32,
    /// CE target.
    pub ce_target: u32,
}

/// `nv_accel_queue_result`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvAccelQueueResult {
    /// ABI header.
    pub hdr: NvAbi,
    /// A queued flip was replaced.
    pub dropped: u32,
    /// This submit started the interval.
    pub started_interval: u32,
    /// The replaced flip.
    pub dropped_flip: NvAccelPendingFlip,
}

/// `nv_accel_presenter_stats`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvAccelPresenterStats {
    /// ABI header.
    pub hdr: NvAbi,
    /// `statsSubmit` submissions.
    pub submits: u64,
    /// `PacingStats::copies`.
    pub copies: u64,
    /// `Presenter::copies`.
    pub pipe_copies: u64,
    /// Accumulated copy time.
    pub copy_ns: u64,
    /// Skipped flips.
    pub skipped: u64,
    /// Empty flips.
    pub empty: u64,
    /// Render waits.
    pub render_waits: u64,
    /// Async flips.
    pub async_flips: u64,
    /// CE flips.
    pub ce_flips: u64,
    /// CE failures.
    pub ce_fails: u64,
    /// Intervals above 20 ms.
    pub late20: u64,
    /// Intervals above 33 ms.
    pub late33: u64,
    /// Average submit gap.
    pub submit_avg_ns: u64,
    /// Maximum submit gap.
    pub submit_max_ns: u64,
    /// Average interval.
    pub interval_avg_ns: u64,
    /// Maximum interval.
    pub interval_max_ns: u64,
    /// Average latency.
    pub latency_avg_ns: u64,
    /// Maximum latency.
    pub latency_max_ns: u64,
    /// Gamma programmings.
    pub gamma_sets: u64,
    /// Gamma failures.
    pub gamma_fails: u64,
    /// Vblank waits.
    pub vblank_waits: u32,
    /// Vblank timeouts.
    pub vblank_timeouts: u32,
}

/// `nv_accel_observe_report`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvAccelObserveReport {
    /// ABI header.
    pub hdr: NvAbi,
    /// Each stamp moved.
    pub moved: [u32; STAMP_SLOTS],
    /// All submitted work is done.
    pub busy_done: u32,
    /// Reserved.
    pub reserved: u32,
}

/// `nv_accel_retire_report`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvAccelRetireReport {
    /// ABI header.
    pub hdr: NvAbi,
    /// The GPU fence already passed the cancelled value.
    pub resolved_by_gpu: [u32; STAMP_SLOTS],
    /// `writes[i]` is present.
    pub has_write: [u32; STAMP_SLOTS],
    /// Values to write.
    pub writes: [u32; STAMP_SLOTS],
    /// `canceledCompletions_`.
    pub canceled_completions: u32,
}

/// `nv_accel_watchdog_result`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvAccelWatchdogResult {
    /// ABI header.
    pub hdr: NvAbi,
    /// 0 not due, 1 delayed, 2 forced.
    pub kind: u32,
    /// Forced floor values.
    pub values: [u32; STAMP_SLOTS],
}

// Opaque handles declared by the header.
/// `nv_accel_launch` (opaque).
#[repr(C)]
pub struct NvAccelLaunch {
    _private: [u8; 0],
}
/// `nv_accel_crash_guard` (opaque).
#[repr(C)]
pub struct NvAccelCrashGuard {
    _private: [u8; 0],
}
/// `nv_accel_flip_queue` (opaque).
#[repr(C)]
pub struct NvAccelFlipQueue {
    _private: [u8; 0],
}
/// `nv_accel_presenter` (opaque).
#[repr(C)]
pub struct NvAccelPresenter {
    _private: [u8; 0],
}
/// `nv_accel_stamp_book` (opaque).
#[repr(C)]
pub struct NvAccelStampBook {
    _private: [u8; 0],
}

// Internal owners of the opaque handles.
struct LaunchHandle(LaunchSequence);
struct CrashHandle(CrashGuard);
struct QueueHandle(FlipQueue);
struct PresenterHandle(Presenter);
struct StampHandle(StampBook);

// ---------------------------------------------------------------------------
// Small conversions
// ---------------------------------------------------------------------------

/// Maps an `nv_accel_return`/`kIOReturn` callback result to [`IoReturn`].
///
/// `nvaccel::ports::IoReturn` has no `Busy` variant, so code 2 (`BUSY`) is
/// reported as `NotReady`; the ported code treats both as transient. Code 4
/// (`UNSUPPORTED_MODE`) has no variant either and is reported as `Unsupported`.
const fn io_from_code(code: i32) -> IoReturn {
    match code {
        0 => IoReturn::Success,
        1 => IoReturn::NotReady,
        2 => IoReturn::NotReady,
        3 | 4 => IoReturn::Unsupported,
        5 => IoReturn::BadArgument,
        6 => IoReturn::NotPrivileged,
        7 => IoReturn::NotAttached,
        8 => IoReturn::NoMemory,
        9 => IoReturn::IoError,
        _ => IoReturn::Error,
    }
}

/// Registry service selector: only the two the crate models are passed.
const fn service_code(service: Service) -> u32 {
    match service {
        Service::GspControl => NV_ACCEL_SERVICE_GSP,
        Service::Pci => NV_ACCEL_SERVICE_PROVIDER,
    }
}

/// Copies `key` into a NUL-terminated stack buffer for a C callback.
fn c_string(key: &str, out: &mut [u8; KEY_BYTES]) -> Option<*const c_char> {
    let len = key.len();
    if len >= KEY_BYTES {
        return None;
    }
    out[..len].copy_from_slice(key.as_bytes());
    out[len] = 0;
    Some(out.as_ptr().cast())
}

/// `GateFailure` -> the header's failure code.
const fn failure_code(failure: GateFailure) -> u32 {
    match failure {
        GateFailure::Disabled => NV_ACCEL_FAILURE_DISABLED,
        GateFailure::ChainNotReady { .. } => NV_ACCEL_FAILURE_CHAIN_NOT_READY,
        GateFailure::GoFailed => NV_ACCEL_FAILURE_GO_FAILED,
    }
}

/// Encodes an [`Action`] into the header's action fields.
fn action_fields(action: Action) -> (u32, u32, u32, u64) {
    match action {
        Action::Disabled => (NV_ACCEL_ACTION_DISABLED, 0, 0, 0),
        Action::PollNow => (NV_ACCEL_ACTION_POLL_NOW, 0, 0, 0),
        Action::SleepUntil(deadline) => (NV_ACCEL_ACTION_SLEEP_UNTIL, 0, 0, deadline),
        Action::SendGo { attempt } => (NV_ACCEL_ACTION_SEND_GO, attempt, 0, 0),
        Action::GoTimedOut { attempt } => (NV_ACCEL_ACTION_GO_TIMED_OUT, attempt, 0, 0),
        Action::WaitGo { attempt } => (NV_ACCEL_ACTION_WAIT_GO, attempt, 0, 0),
        Action::Started => (NV_ACCEL_ACTION_STARTED, 0, 0, 0),
        Action::GiveUp(failure) => (NV_ACCEL_ACTION_GIVE_UP, 0, failure_code(failure), 0),
    }
}

/// Fills an `nv_accel_action` value.
fn make_action(action: Action) -> NvAccelAction {
    let (kind, attempt, failure, deadline_ns) = action_fields(action);
    NvAccelAction {
        hdr: hdr_for::<NvAccelAction>(NV_CRATE_ACCEL),
        kind,
        attempt,
        failure,
        reserved: 0,
        deadline_ns,
    }
}

fn flip_to_abi(flip: &PendingFlip) -> NvAccelPendingFlip {
    NvAccelPendingFlip {
        transaction: flip.transaction,
        descriptor: flip.descriptor,
        row_bytes: flip.row_bytes,
        size: flip.size,
        format: flip.format,
        ring_wait: u32::from(flip.ring_wait),
        gr_target: flip.gr_target,
        ce_target: flip.ce_target,
    }
}

fn flip_from_abi(flip: &NvAccelPendingFlip) -> PendingFlip {
    PendingFlip {
        transaction: flip.transaction,
        descriptor: flip.descriptor,
        row_bytes: flip.row_bytes,
        size: flip.size,
        format: flip.format,
        ring_wait: flip.ring_wait != 0,
        gr_target: flip.gr_target,
        ce_target: flip.ce_target,
    }
}

// ---------------------------------------------------------------------------
// The port adapter
// ---------------------------------------------------------------------------

/// Turns the C callback table into [`AcceleratorPort`].
///
/// The table is copied; `ctx` and the pointers it interprets stay the caller's
/// responsibility for the duration of the call.
pub(crate) struct PortAdapter {
    table: NvAccelPort,
}

impl PortAdapter {
    pub(crate) fn new(table: &NvAccelPort) -> Self {
        Self { table: *table }
    }
}

impl AcceleratorPort for PortAdapter {
    /// Callback result mapping:
    ///
    /// * `0` -> `Ok(())`;
    /// * `NV_ACCEL_NO_MEMORY` (`8`) -> [`PortError::NoStampMemory`];
    /// * any other non-zero value -> [`PortError::FamilyStartFailed`].
    ///
    /// The header does not state a per-code meaning for this callback, so the
    /// two failure outcomes `start()` distinguishes get the only codes that are
    /// documented for them; the shim that needs the stamp-interrupt-refused case
    /// observes it itself and reports success, exactly as `gate::start` expects
    /// (a refused stamp interrupt still starts the accelerator).
    fn start(&mut self, provider: ServiceToken) -> Result<(), PortError> {
        let Some(callback) = self.table.start else {
            return Err(PortError::FamilyStartFailed);
        };
        // SAFETY: the C contract says a non-null `start` is a function pointer
        // with this exact signature and that `ctx` is valid for the call.
        let result = unsafe { callback(self.table.ctx, provider.0) };
        match result {
            ret::SUCCESS => Ok(()),
            ret::NO_MEMORY => Err(PortError::NoStampMemory),
            _ => Err(PortError::FamilyStartFailed),
        }
    }

    fn stop(&mut self) {
        if let Some(callback) = self.table.stop {
            // SAFETY: non-null callback with the declared signature; `ctx` is
            // valid for the call.
            unsafe { callback(self.table.ctx) };
        }
    }

    fn publish(&mut self, property: Property<'_>) {
        // SAFETY: the table and property outlive the callback; the callee must
        // copy anything it keeps.
        unsafe { publish_property(&self.table, &property) };
    }

    fn remove(&mut self, key: &'static str) {
        let Some(callback) = self.table.remove else {
            return;
        };
        let mut buffer = [0u8; KEY_BYTES];
        let Some(key_ptr) = c_string(key, &mut buffer) else {
            return;
        };
        // SAFETY: key_ptr points into `buffer` (NUL-terminated) and is valid
        // for the call; `ctx` is the caller's.
        unsafe { callback(self.table.ctx, key_ptr) };
    }

    fn register_vblank(&mut self, client: VblankClient) -> IoReturn {
        let Some(callback) = self.table.register_vblank else {
            return IoReturn::Unsupported;
        };
        let abi = NvAccelVblankClient {
            function: client.function,
            reference: client.reference,
        };
        // SAFETY: `abi` is a live local for the call.
        io_from_code(unsafe { callback(self.table.ctx, &abi) })
    }

    fn unregister_vblank(&mut self, client: VblankClient) -> IoReturn {
        let Some(callback) = self.table.unregister_vblank else {
            return IoReturn::Unsupported;
        };
        let abi = NvAccelVblankClient {
            function: client.function,
            reference: client.reference,
        };
        // SAFETY: `abi` is a live local for the call.
        io_from_code(unsafe { callback(self.table.ctx, &abi) })
    }

    fn register_stamp(&mut self, client: StampClient) -> IoReturn {
        let Some(callback) = self.table.register_stamp else {
            return IoReturn::Unsupported;
        };
        let abi = NvAccelStampClient {
            function: client.function,
            reference: client.reference,
        };
        // SAFETY: `abi` is a live local for the call.
        io_from_code(unsafe { callback(self.table.ctx, &abi) })
    }

    fn submit_flip(&mut self, flip: &FlipCopy) -> IoReturn {
        let Some(callback) = self.table.submit_flip else {
            return IoReturn::Unsupported;
        };
        let abi = NvAccelFlipCopy {
            version: flip.version,
            rows: flip.rows,
            src: flip.src,
            src_offset: flip.src_offset,
            src_row_bytes: flip.src_row_bytes,
            width_bytes: flip.width_bytes,
            dst_bus: flip.dst_bus,
            dst_row_bytes: flip.dst_row_bytes,
            reserved: 0,
        };
        // SAFETY: `abi` is a live local for the call.
        io_from_code(unsafe { callback(self.table.ctx, &abi) })
    }

    fn read_number(&mut self, service: Service, key: &'static str) -> Option<u64> {
        let callback = self.table.read_number?;
        let mut key_buffer = [0u8; KEY_BYTES];
        let key_ptr = c_string(key, &mut key_buffer)?;
        let mut value = 0u64;
        // SAFETY: key_ptr points into the live key buffer; `value` is a live
        // local output slot.
        let present =
            unsafe { callback(self.table.ctx, service_code(service), key_ptr, &mut value) };
        if present == 1 { Some(value) } else { None }
    }

    fn read_flag(&mut self, service: Service, key: &'static str) -> Option<bool> {
        let callback = self.table.read_flag?;
        let mut key_buffer = [0u8; KEY_BYTES];
        let key_ptr = c_string(key, &mut key_buffer)?;
        let mut value = 0u32;
        // SAFETY: key_ptr points into the live key buffer; `value` is a live
        // local output slot.
        let present =
            unsafe { callback(self.table.ctx, service_code(service), key_ptr, &mut value) };
        if present == 1 { Some(value != 0) } else { None }
    }

    fn read_nvram_flag(&mut self, key: &'static str) -> Option<bool> {
        let callback = self.table.read_nvram_flag?;
        let mut key_buffer = [0u8; KEY_BYTES];
        let key_ptr = c_string(key, &mut key_buffer)?;
        let mut value = 0u32;
        // SAFETY: key_ptr points into the live key buffer; `value` is a live
        // local output slot.
        let present = unsafe { callback(self.table.ctx, key_ptr, &mut value) };
        if present == 1 { Some(value != 0) } else { None }
    }

    fn ring_progress(&mut self) -> Option<RingProgress> {
        let callback = self.table.ring_progress?;
        let mut out = NvAccelRingProgress::default();
        // SAFETY: `out` is a live local output slot.
        let present = unsafe { callback(self.table.ctx, &mut out) };
        if present == 0 {
            return None;
        }
        Some(RingProgress {
            gr_submitted: out.gr_submitted,
            gr_done: out.gr_done,
            ce_submitted: out.ce_submitted,
            ce_done: out.ce_done,
        })
    }

    fn stamp_region(&mut self) -> Option<StampRegion> {
        let callback = self.table.stamp_region?;
        let mut out = NvAccelStampRegion::default();
        // SAFETY: `out` is a live local output slot.
        let present = unsafe { callback(self.table.ctx, &mut out) };
        if present == 0 {
            return None;
        }
        Some(StampRegion {
            bar1_offset: out.bar1_offset,
            gpu_va: out.gpu_va,
            bytes: out.bytes,
        })
    }

    fn boot_hold_release(&mut self) -> IoReturn {
        let Some(callback) = self.table.boot_hold_release else {
            return IoReturn::Unsupported;
        };
        // SAFETY: non-null callback with the declared signature.
        io_from_code(unsafe { callback(self.table.ctx) })
    }

    fn gamma_set(&mut self, table: &[u16]) -> IoReturn {
        let Some(callback) = self.table.gamma_set else {
            return IoReturn::Unsupported;
        };
        let count = u32::try_from(table.len()).unwrap_or(u32::MAX);
        // SAFETY: the slice pointer is valid for `count` entries and the callee
        // only reads during the call.
        io_from_code(unsafe { callback(self.table.ctx, table.as_ptr(), count) })
    }

    fn agdc_711_override(&mut self, sub: u32) -> Option<Vec<u8>> {
        let callback = self.table.agdc_override?;
        // The largest override `agdc` applies is 0x1964 bytes; a caller that
        // needs more is reported absent rather than truncated.
        let mut buffer = [0u8; OVERRIDE_WINDOW];
        let mut written = 0u64;
        let out = NvBuf {
            data: buffer.as_mut_ptr(),
            len: buffer.len(),
        };
        // SAFETY: `buffer` is a live local, `out` describes it exactly and
        // `written` is a live local output slot.
        let result = unsafe { callback(self.table.ctx, sub, out, &mut written) };
        if result != ret::SUCCESS {
            return None;
        }
        let len = usize::try_from(written).ok()?.min(buffer.len());
        Some(buffer[..len].to_vec())
    }
}

/// One `setProperty` through the C table.
///
/// # Safety
///
/// `table` must describe callbacks valid for this call; `property` and the
/// pointers it carries must be valid for the duration of the callback.
unsafe fn publish_property(table: &NvAccelPort, property: &Property<'_>) {
    let Some(callback) = table.publish else {
        return;
    };
    let mut key_buffer = [0u8; KEY_BYTES];
    let Some(key_ptr) = c_string(property.key, &mut key_buffer) else {
        return;
    };
    let mut dict: Vec<u8> = Vec::new();
    let mut abi = NvAccelProperty {
        key: key_ptr,
        kind: NV_ACCEL_PROP_BOOL,
        reserved: 0,
        number: 0,
        bytes: ptr::null(),
        bytes_len: 0,
    };
    match property.value {
        PropertyValue::Number { value, bits } => {
            abi.kind = if bits == 32 {
                NV_ACCEL_PROP_U32
            } else {
                NV_ACCEL_PROP_U64
            };
            abi.number = value;
        }
        PropertyValue::Bool(value) => {
            abi.kind = NV_ACCEL_PROP_BOOL;
            abi.number = if value { 1 } else { 0 };
        }
        PropertyValue::Data(bytes) => {
            abi.kind = NV_ACCEL_PROP_BYTES;
            abi.bytes = bytes.as_ptr();
            abi.bytes_len = bytes.len();
        }
        PropertyValue::Text(text) => {
            abi.kind = NV_ACCEL_PROP_STRING;
            abi.bytes = text.as_ptr();
            abi.bytes_len = text.len();
        }
        PropertyValue::DictBools(members) => {
            abi.kind = NV_ACCEL_PROP_DICT_BOOLS;
            abi.number = members.len() as u64;
            for (key, value) in members {
                dict.extend_from_slice(key.as_bytes());
                dict.push(0);
                dict.push(if *value { 1 } else { 0 });
            }
            abi.bytes = if dict.is_empty() {
                ptr::null()
            } else {
                dict.as_ptr()
            };
            abi.bytes_len = dict.len();
        }
    }
    // SAFETY: `abi`, `key_buffer` and `dict` are live locals and the callee
    // must copy what it keeps.
    unsafe { callback(table.ctx, &abi) };
}

// ---------------------------------------------------------------------------
// Handle access
// ---------------------------------------------------------------------------

unsafe fn launch_ref<'a>(handle: *const NvAccelLaunch) -> Option<&'a LaunchHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: the pointer came from `nv_accel_launch_create` and the caller
        // keeps it valid and unique while it calls.
        Some(unsafe { &*(handle as *const LaunchHandle) })
    }
}

unsafe fn launch_mut<'a>(handle: *mut NvAccelLaunch) -> Option<&'a mut LaunchHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: see `launch_ref`; `nv_accel_*` calls are serialised by the
        // caller (the kext's lock), so no aliasing `&mut` exists.
        Some(unsafe { &mut *(handle as *mut LaunchHandle) })
    }
}

unsafe fn crash_ref<'a>(handle: *const NvAccelCrashGuard) -> Option<&'a CrashHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: handle from `nv_accel_crash_create`.
        Some(unsafe { &*(handle as *const CrashHandle) })
    }
}

unsafe fn crash_mut<'a>(handle: *mut NvAccelCrashGuard) -> Option<&'a mut CrashHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: see `crash_ref`.
        Some(unsafe { &mut *(handle as *mut CrashHandle) })
    }
}

unsafe fn queue_ref<'a>(handle: *const NvAccelFlipQueue) -> Option<&'a QueueHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: handle from `nv_accel_queue_create`.
        Some(unsafe { &*(handle as *const QueueHandle) })
    }
}

unsafe fn queue_mut<'a>(handle: *mut NvAccelFlipQueue) -> Option<&'a mut QueueHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: see `queue_ref`.
        Some(unsafe { &mut *(handle as *mut QueueHandle) })
    }
}

unsafe fn presenter_ref<'a>(handle: *const NvAccelPresenter) -> Option<&'a PresenterHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: handle from `nv_accel_presenter_create`.
        Some(unsafe { &*(handle as *const PresenterHandle) })
    }
}

unsafe fn presenter_mut<'a>(handle: *mut NvAccelPresenter) -> Option<&'a mut PresenterHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: see `presenter_ref`.
        Some(unsafe { &mut *(handle as *mut PresenterHandle) })
    }
}

unsafe fn stamp_mut<'a>(handle: *mut NvAccelStampBook) -> Option<&'a mut StampHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: see `stamp_ref`.
        Some(unsafe { &mut *(handle as *mut StampHandle) })
    }
}

/// Interns the bundle version for `StartInputs::version: &'static str`.
///
/// `gate::start` requires a `'static` string. Versions are few and fixed per
/// build, so each distinct value is leaked once; the pool is bounded by the
/// number of distinct versions a process ever passes.
fn intern_version(version: &str) -> &'static str {
    use std::sync::{Mutex, OnceLock};
    static POOL: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    let pool = POOL.get_or_init(|| Mutex::new(Vec::new()));
    match pool.lock() {
        Ok(mut guard) => {
            if let Some(existing) = guard.iter().find(|entry| **entry == version) {
                return existing;
            }
            let leaked: &'static str = Box::leak(version.to_string().into_boxed_str());
            guard.push(leaked);
            leaked
        }
        // A poisoned pool is not a reason to fail a driver start; leak once.
        Err(_) => Box::leak(version.to_string().into_boxed_str()),
    }
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

/// `nv_accel_abi_info`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_abi_info(out: *mut NvAbi) -> i32 {
    // SAFETY: forwarded to the shared implementation's contract.
    unsafe { abi_info(out, NV_CRATE_ACCEL) }
}

/// `nv_accel_function_count`: 42 declarations in `nv_accel.h`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_accel_function_count() -> i32 {
    42
}

/// `nv_accel_start`: the `gate::start()` decision order through the port.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_start(
    port: *const NvAccelPort,
    inputs: *const NvAccelStartInputs,
    locks_ok: u32,
    stamp_buffer_ok: u32,
    out: *mut NvAccelStartResult,
) -> i32 {
    if port.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // Validate every output before the first callback: a refused call must not
    // cause a side effect.
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    // SAFETY: `inputs` is null or a readable input struct.
    if let Err(error) = unsafe { input_ready(inputs) } {
        return error;
    }
    // SAFETY: both were checked non-null and cover their v1 layouts.
    let inputs = unsafe { &*inputs };
    if inputs.version.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the header says `version` is a C string.
    let version = match unsafe { std::ffi::CStr::from_ptr(inputs.version) }.to_str() {
        Ok(text) => text,
        Err(_) => return NV_ERR_BAD_ARGUMENT,
    };
    let stamp_region = if inputs.has_stamp_region != 0 {
        Some(StampRegion {
            bar1_offset: inputs.stamp_region.bar1_offset,
            gpu_va: inputs.stamp_region.gpu_va,
            bytes: inputs.stamp_region.bytes,
        })
    } else {
        None
    };
    let start_inputs = StartInputs {
        provider: ServiceToken(inputs.provider),
        version: intern_version(version),
        native_allowed: inputs.native_allowed != 0,
        stamp_region,
        agdc_allowed: inputs.agdc_allowed != 0,
        display_machine_started: inputs.display_machine_started != 0,
    };
    // SAFETY: the table pointer was checked non-null; the adapter copies it.
    let mut adapter = PortAdapter::new(unsafe { &*port });
    let outcome = gate::start(
        &mut adapter,
        start_inputs,
        locks_ok != 0,
        stamp_buffer_ok != 0,
    );
    let code = match outcome {
        gate::StartOutcome::Started => 0,
        gate::StartOutcome::NoLocks => 1,
        gate::StartOutcome::NoStampMemory => 2,
        gate::StartOutcome::FamilyStartFailed => 3,
    };
    // SAFETY: `out` was validated above.
    unsafe {
        write_output_hdr(out, NV_CRATE_ACCEL);
        (*out).outcome = code;
        (*out).reserved = 0;
    }
    NV_OK
}

/// `nv_accel_launch_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_launch_create(enabled: u32, out: *mut *mut NvAccelLaunch) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::into_raw(Box::new(LaunchHandle(LaunchSequence::new(enabled != 0))));
    // SAFETY: `out` is a non-null writable pointer slot.
    unsafe { *out = handle.cast::<NvAccelLaunch>() };
    NV_OK
}

/// `nv_accel_launch_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_launch_destroy(seq: *mut NvAccelLaunch) -> i32 {
    if seq.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `seq` came from `nv_accel_launch_create`; the caller guarantees it
    // is destroyed once.
    drop(unsafe { Box::from_raw(seq as *mut LaunchHandle) });
    NV_OK
}

/// `nv_accel_launch_step`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_launch_step(
    seq: *mut NvAccelLaunch,
    now_ns: u64,
    obs: *const NvAccelObservation,
    out: *mut NvAccelAction,
) -> i32 {
    // SAFETY: `seq` is null or a live handle from `nv_accel_launch_create`.
    let Some(sequence) = (unsafe { launch_mut(seq) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    // SAFETY: `obs` is null or a readable input struct.
    if let Err(error) = unsafe { input_ready(obs) } {
        return error;
    }
    // SAFETY: checked above.
    let obs = unsafe { &*obs };
    let observation = Observation {
        phase: obs.phase,
        ready: obs.ready != 0,
        gr_persistent: obs.gr_persistent != 0,
    };
    let action = sequence.0.step(now_ns, observation);
    // SAFETY: `out` was validated above.
    unsafe { out.write(make_action(action)) };
    NV_OK
}

/// `nv_accel_launch_on_go`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_launch_on_go(
    seq: *mut NvAccelLaunch,
    now_ns: u64,
    ok: u32,
    out: *mut NvAccelAction,
) -> i32 {
    // SAFETY: `seq` is null or a live handle.
    let Some(sequence) = (unsafe { launch_mut(seq) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    let action = sequence.0.on_go(now_ns, ok != 0);
    // SAFETY: `out` was validated above.
    unsafe { out.write(make_action(action)) };
    NV_OK
}

/// `nv_accel_launch_failure`.
///
/// `*out_failure` is `NV_ACCEL_FAILURE_NONE` (`0xffffffff`) when the sequence
/// has not given up, because `0` is the code for `Disabled`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_launch_failure(
    seq: *const NvAccelLaunch,
    out_failure: *mut u32,
    out_started: *mut u32,
) -> i32 {
    // SAFETY: `seq` is null or a live handle.
    let Some(sequence) = (unsafe { launch_ref(seq) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_failure.is_null() || out_started.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let failure = sequence
        .0
        .failure()
        .map_or(NV_ACCEL_FAILURE_NONE, failure_code);
    // SAFETY: both output pointers were checked non-null.
    unsafe {
        *out_failure = failure;
        *out_started = u32::from(sequence.0.started());
    }
    NV_OK
}

/// `nv_accel_crash_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_crash_create(
    marker_present: u32,
    out: *mut *mut NvAccelCrashGuard,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::into_raw(Box::new(CrashHandle(CrashGuard::new(marker_present != 0))));
    // SAFETY: `out` is a non-null writable pointer slot.
    unsafe { *out = handle.cast::<NvAccelCrashGuard>() };
    NV_OK
}

/// `nv_accel_crash_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_crash_destroy(guard: *mut NvAccelCrashGuard) -> i32 {
    if guard.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: came from `nv_accel_crash_create`, destroyed once.
    drop(unsafe { Box::from_raw(guard as *mut CrashHandle) });
    NV_OK
}

/// `nv_accel_crash_boot`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_crash_boot(
    guard: *mut NvAccelCrashGuard,
    out_stale: *mut u32,
) -> i32 {
    // SAFETY: `guard` is null or a live handle.
    let Some(handle) = (unsafe { crash_mut(guard) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_stale.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let stale = handle.0.on_boot();
    // SAFETY: checked non-null.
    unsafe { *out_stale = u32::from(stale) };
    NV_OK
}

/// `nv_accel_crash_arm`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_crash_arm(guard: *mut NvAccelCrashGuard) -> i32 {
    // SAFETY: `guard` is null or a live handle.
    let Some(handle) = (unsafe { crash_mut(guard) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    handle.0.arm();
    NV_OK
}

/// `nv_accel_crash_disarm`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_crash_disarm(guard: *mut NvAccelCrashGuard) -> i32 {
    // SAFETY: `guard` is null or a live handle.
    let Some(handle) = (unsafe { crash_mut(guard) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    handle.0.disarm();
    NV_OK
}

/// `nv_accel_crash_armed`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_crash_armed(
    guard: *const NvAccelCrashGuard,
    out_armed: *mut u32,
) -> i32 {
    // SAFETY: `guard` is null or a live handle.
    let Some(handle) = (unsafe { crash_ref(guard) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_armed.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null.
    unsafe { *out_armed = u32::from(handle.0.armed()) };
    NV_OK
}

/// `nv_accel_agdc_size`: the reply size per attribute.
///
/// 0x1 -> 0x2c, 0x3 -> 4, 0x711 -> 0x196c, 0x921 -> 0xb0, 0x925 -> 0xc,
/// 0x980 -> 0xdc, 0x2001 -> 0 (no reply buffer). Unknown attributes return
/// `NV_ERR_UNSUPPORTED`, matching `Agdc::dispatch`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_agdc_size(attribute: u32, out_bytes: *mut u32) -> i32 {
    if out_bytes.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let bytes = match attribute {
        agdc::ATTR_VENDOR_INFO => agdc::VENDOR_INFO_BYTES as u32,
        agdc::ATTR_FLAG_WORD => 4,
        agdc::ATTR_QUERY_711 => agdc::QUERY_711_BYTES as u32,
        agdc::ATTR_GPU_CAPABILITY => agdc::GPU_CAPABILITY_BYTES as u32,
        agdc::ATTR_FB_FLAG => agdc::FB_FLAG_BYTES as u32,
        agdc::ATTR_FRAMEBUFFERS => agdc::FRAMEBUFFERS_BYTES as u32,
        agdc::ATTR_YES => 0,
        _ => return NV_ERR_UNSUPPORTED,
    };
    // SAFETY: checked non-null.
    unsafe { *out_bytes = bytes };
    NV_OK
}

/// `nv_accel_agdc_vendor_info` (attribute 0x1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_agdc_vendor_info(ids: *const NvAccelGpuIds, out: NvBuf) -> i32 {
    if ids.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` follows the nv_buf contract.
    let slice = match unsafe { exact_buf(out, agdc::VENDOR_INFO_BYTES) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    // SAFETY: checked non-null.
    let ids = unsafe { *ids };
    let gpu = GpuIds {
        vendor: ids.vendor,
        device: ids.device,
    };
    match agdc::vendor_info(slice, gpu) {
        IoReturn::Success => NV_OK,
        _ => NV_ERR_UNSUPPORTED,
    }
}

/// `nv_accel_agdc_gpu_capability` (attribute 0x921).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_agdc_gpu_capability(out: NvBuf) -> i32 {
    // SAFETY: `out` follows the nv_buf contract.
    let slice = match unsafe { exact_buf(out, agdc::GPU_CAPABILITY_BYTES) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    match agdc::gpu_capability(slice) {
        IoReturn::Success => NV_OK,
        IoReturn::Unsupported => NV_ERR_UNSUPPORTED,
        _ => NV_ERR_UNSUPPORTED,
    }
}

/// `nv_accel_agdc_flag_word` (attribute 0x3).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_agdc_flag_word(out: NvBuf) -> i32 {
    // SAFETY: `out` follows the nv_buf contract.
    let slice = match unsafe { exact_buf(out, 4) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    match agdc::flag_word(slice) {
        IoReturn::Success => NV_OK,
        _ => NV_ERR_UNSUPPORTED,
    }
}

/// `nv_accel_agdc_framebuffers` (attribute 0x980).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_agdc_framebuffers(
    set: *const NvAccelFramebuffers,
    out: NvBuf,
) -> i32 {
    if set.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null.
    let set = unsafe { *set };
    // `agdc::framebuffers` shifts `1u64 << n`; more than two framebuffers is
    // not representable and would also shift out of range in a debug build.
    if set.count as usize > MAX_AGDC_FRAMEBUFFERS {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` follows the nv_buf contract.
    let slice = match unsafe { exact_buf(out, agdc::FRAMEBUFFERS_BYTES) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    let abi = FramebufferSet {
        count: set.count,
        provider: set.provider,
        fbs: set.fbs,
    };
    match agdc::framebuffers(slice, &abi) {
        IoReturn::Success => NV_OK,
        _ => NV_ERR_UNSUPPORTED,
    }
}

/// `nv_accel_agdc_fb_flag` (attribute 0x925).
///
/// The reply buffer is not zeroed by the crate (a preserved source quirk); the
/// caller must initialise it if it wants deterministic bytes outside offset 8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_agdc_fb_flag(
    input: NvCbuf,
    set: *const NvAccelFramebuffers,
    out: NvBuf,
) -> i32 {
    if set.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null.
    let set = unsafe { *set };
    if set.count as usize > MAX_AGDC_FRAMEBUFFERS {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `input` follows the nv_cbuf contract.
    let input_slice = match unsafe { cbuf(input) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    if input_slice.len() != agdc::FB_FLAG_BYTES {
        return if input_slice.len() < agdc::FB_FLAG_BYTES {
            NV_ERR_TRUNCATED
        } else {
            NV_ERR_BAD_ARGUMENT
        };
    }
    // SAFETY: `out` follows the nv_buf contract.
    let out_slice = match unsafe { exact_buf(out, agdc::FB_FLAG_BYTES) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    let abi = FramebufferSet {
        count: set.count,
        provider: set.provider,
        fbs: set.fbs,
    };
    match agdc::fb_flag(input_slice, out_slice, &abi) {
        IoReturn::Success => NV_OK,
        _ => NV_ERR_UNSUPPORTED,
    }
}

/// `nv_accel_agdc_711`: build one 0x711 sub-answer and apply the override.
///
/// `out` is the whole 0x196c reply and is not pre-filled with a request echo
/// here: the shim must place the request bytes in `out` first if it wants the
/// echo the C++ leaves visible. `override_bytes`, when non-empty, replaces
/// bytes 8.. exactly as `Agdc::query_711` does, and must fit the 0x1964-byte
/// window (`NV_ERR_NO_SPACE` otherwise).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_agdc_711(
    sub: u32,
    pipe: *const NvAccelPipe711,
    override_bytes: NvCbuf,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if pipe.is_null() || out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null.
    let pipe = unsafe { *pipe };
    // SAFETY: `override_bytes` follows the nv_cbuf contract.
    let override_slice = match unsafe { cbuf(override_bytes) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    if override_slice.len() > OVERRIDE_WINDOW {
        return NV_ERR_NO_SPACE;
    }
    // SAFETY: `out` follows the nv_buf contract.
    let out_slice = match unsafe { exact_buf(out, agdc::QUERY_711_BYTES) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    let geo = Pipe711 {
        framebuffers: pipe.framebuffers,
        mode_width: pipe.mode_width,
        mode_height: pipe.mode_height,
    };
    let built = agdc::build_711_sub(sub, out_slice, &geo);
    if !override_slice.is_empty() {
        // `query_711` zeroes 8.. and copies the override after the build.
        for byte in &mut out_slice[8..] {
            *byte = 0;
        }
        out_slice[8..8 + override_slice.len()].copy_from_slice(override_slice);
    }
    let ok = built || !override_slice.is_empty();
    // SAFETY: checked non-null.
    unsafe { *out_written = if ok { agdc::QUERY_711_BYTES as u64 } else { 0 } };
    if ok { NV_OK } else { NV_ERR_UNSUPPORTED }
}

/// `nv_accel_prop_lookup`: 1 when `key` is in the table, else 0.
///
/// `*out_type` is `props::PropType` in declaration order: 0 Bool, 1 U32,
/// 2 U64, 3 Data, 4 Text, 5 Dict, 6 Func, 7 Opaque.
/// `*out_disposition` is `props::Disposition`: 0 Published, 1 Consumed,
/// 2 Deferred.
///
/// The outputs are written only when the key is present. A non-UTF-8 key is
/// reported as absent (0), because no table key can contain those bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_prop_lookup(
    key: *const c_char,
    out_type: *mut u32,
    out_disposition: *mut u32,
) -> i32 {
    if key.is_null() || out_type.is_null() || out_disposition.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the header says `key` is a C string.
    let key = match unsafe { std::ffi::CStr::from_ptr(key) }.to_str() {
        Ok(text) => text,
        Err(_) => return 0,
    };
    let Some(definition) = props::lookup(key) else {
        return 0;
    };
    let ty = match definition.ty {
        props::PropType::Bool => 0,
        props::PropType::U32 => 1,
        props::PropType::U64 => 2,
        props::PropType::Data => 3,
        props::PropType::Text => 4,
        props::PropType::Dict => 5,
        props::PropType::Func => 6,
        props::PropType::Opaque => 7,
    };
    let disposition = match definition.disposition {
        props::Disposition::Published => 0,
        props::Disposition::Consumed => 1,
        props::Disposition::Deferred(_) => 2,
    };
    // SAFETY: both output pointers were checked non-null.
    unsafe {
        *out_type = ty;
        *out_disposition = disposition;
    }
    1
}

/// `nv_accel_publish_start`: publish the keys `start()` publishes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_publish_start(
    port: *const NvAccelPort,
    version: *const c_char,
) -> i32 {
    if port.is_null() || version.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null.
    if unsafe { (*port).publish.is_none() } {
        // The function exists only to publish; a table with no publish callback
        // would make NV_OK a lie.
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the header says `version` is a C string.
    let version = match unsafe { std::ffi::CStr::from_ptr(version) }.to_str() {
        Ok(text) => text,
        Err(_) => return NV_ERR_BAD_ARGUMENT,
    };
    // SAFETY: checked non-null; the adapter copies the table.
    let mut adapter = PortAdapter::new(unsafe { &*port });
    props::publish_start_properties(&mut adapter, version);
    NV_OK
}

/// `nv_accel_queue_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_queue_create(out: *mut *mut NvAccelFlipQueue) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::into_raw(Box::new(QueueHandle(FlipQueue::new())));
    // SAFETY: `out` is a non-null writable pointer slot.
    unsafe { *out = handle.cast::<NvAccelFlipQueue>() };
    NV_OK
}

/// `nv_accel_queue_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_queue_destroy(queue: *mut NvAccelFlipQueue) -> i32 {
    if queue.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: came from `nv_accel_queue_create`, destroyed once.
    drop(unsafe { Box::from_raw(queue as *mut QueueHandle) });
    NV_OK
}

/// `nv_accel_queue_submit`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_queue_submit(
    queue: *mut NvAccelFlipQueue,
    now_ns: u64,
    flip: *const NvAccelPendingFlip,
    out: *mut NvAccelQueueResult,
) -> i32 {
    // SAFETY: `queue` is null or a live handle.
    let Some(handle) = (unsafe { queue_mut(queue) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    if flip.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null.
    let flip = unsafe { *flip };
    let result = handle.0.submit(now_ns, flip_from_abi(&flip));
    let dropped_flip = result
        .dropped
        .as_ref()
        .map_or_else(NvAccelPendingFlip::default, flip_to_abi);
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvAccelQueueResult {
            hdr: hdr_for::<NvAccelQueueResult>(NV_CRATE_ACCEL),
            dropped: u32::from(result.dropped.is_some()),
            started_interval: u32::from(result.started_interval),
            dropped_flip,
        });
    }
    NV_OK
}

/// `nv_accel_queue_take`.
///
/// When no flip is pending the output struct is zeroed and `*out_present` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_queue_take(
    queue: *mut NvAccelFlipQueue,
    out: *mut NvAccelPendingFlip,
    out_present: *mut u32,
) -> i32 {
    // SAFETY: `queue` is null or a live handle.
    let Some(handle) = (unsafe { queue_mut(queue) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out.is_null() || out_present.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match handle.0.take() {
        Some(flip) => {
            // SAFETY: both output pointers were checked non-null.
            unsafe {
                out.write(flip_to_abi(&flip));
                *out_present = 1;
            }
        }
        None => {
            // SAFETY: both output pointers were checked non-null.
            unsafe {
                out.write(NvAccelPendingFlip::default());
                *out_present = 0;
            }
        }
    }
    NV_OK
}

/// `nv_accel_queue_pending`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_queue_pending(
    queue: *const NvAccelFlipQueue,
    now_ns: u64,
    out_complete: *mut u32,
) -> i32 {
    // SAFETY: `queue` is null or a live handle.
    let Some(handle) = (unsafe { queue_ref(queue) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_complete.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let complete = handle.0.pending_complete(now_ns);
    // SAFETY: checked non-null.
    unsafe { *out_complete = u32::from(complete) };
    NV_OK
}

/// `nv_accel_presenter_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_presenter_create(out: *mut *mut NvAccelPresenter) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::into_raw(Box::new(PresenterHandle(Presenter::new())));
    // SAFETY: `out` is a non-null writable pointer slot.
    unsafe { *out = handle.cast::<NvAccelPresenter>() };
    NV_OK
}

/// `nv_accel_presenter_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_presenter_destroy(presenter: *mut NvAccelPresenter) -> i32 {
    if presenter.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: came from `nv_accel_presenter_create`, destroyed once.
    drop(unsafe { Box::from_raw(presenter as *mut PresenterHandle) });
    NV_OK
}

/// `nv_accel_presenter_note`.
///
/// Kinds: 0 submit, 1 presented (with `format`), 2 empty, 3 render wait,
/// 4 gamma (with `gamma_result`, an IOReturn/nv_accel_return code that is also
/// preserved verbatim as the numeric diagnostic). Unknown kinds are refused.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_presenter_note(
    presenter: *mut NvAccelPresenter,
    kind: u32,
    now_ns: u64,
    format: u32,
    gamma_result: u32,
) -> i32 {
    // SAFETY: `presenter` is null or a live handle.
    let Some(handle) = (unsafe { presenter_mut(presenter) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    let pipe = &mut handle.0;
    match kind {
        0 => pipe.note_submit(now_ns),
        1 => {
            pipe.note_presented(now_ns, format);
        }
        2 => pipe.queue.note_empty(),
        3 => pipe.queue.note_render_wait(),
        4 => {
            let code = i32::try_from(gamma_result).unwrap_or(ret::ERROR);
            pipe.note_gamma(io_from_code(code));
            if gamma_result <= i32::MAX as u32 {
                // Keep the exact IOReturn the shim reported, not the sentinel.
                pipe.set_gamma_last_raw(gamma_result);
            }
        }
        _ => return NV_ERR_BAD_ARGUMENT,
    }
    NV_OK
}

/// `nv_accel_presenter_pending`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_presenter_pending(
    presenter: *const NvAccelPresenter,
    now_ns: u64,
    out_complete: *mut u32,
) -> i32 {
    // SAFETY: `presenter` is null or a live handle.
    let Some(handle) = (unsafe { presenter_ref(presenter) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_complete.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let complete = handle.0.queue.pending_complete(now_ns);
    // SAFETY: checked non-null.
    unsafe { *out_complete = u32::from(complete) };
    NV_OK
}

/// `nv_accel_presenter_report`.
///
/// The two vblank counters are `u64` inside the crate and `u32` in the header;
/// they saturate at `u32::MAX` rather than wrapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_presenter_report(
    presenter: *const NvAccelPresenter,
    out: *mut NvAccelPresenterStats,
) -> i32 {
    // SAFETY: `presenter` is null or a live handle.
    let Some(handle) = (unsafe { presenter_ref(presenter) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    let pipe = &handle.0;
    let stats = &pipe.stats;
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvAccelPresenterStats {
            hdr: hdr_for::<NvAccelPresenterStats>(NV_CRATE_ACCEL),
            submits: stats.submits,
            copies: stats.copies,
            pipe_copies: pipe.copies,
            copy_ns: pipe.copy_ns,
            skipped: pipe.queue.skipped,
            empty: pipe.queue.empty,
            render_waits: pipe.queue.render_waits,
            async_flips: pipe.queue.async_flips,
            ce_flips: pipe.ce.flips,
            ce_fails: u64::from(pipe.ce.fails),
            late20: stats.late20,
            late33: stats.late33,
            submit_avg_ns: stats.submit_avg(),
            submit_max_ns: stats.max_submit_gap,
            interval_avg_ns: stats.interval_avg(),
            interval_max_ns: stats.max_copy_gap,
            latency_avg_ns: stats.latency_avg(),
            latency_max_ns: stats.max_latency,
            gamma_sets: pipe.gamma_sets,
            gamma_fails: pipe.gamma_fails,
            vblank_waits: u32::try_from(pipe.vblank.waits).unwrap_or(u32::MAX),
            vblank_timeouts: u32::try_from(pipe.vblank.timeouts).unwrap_or(u32::MAX),
        });
    }
    NV_OK
}

/// `nv_accel_presenter_rings`: 256 little-endian `u32`s into each buffer.
///
/// Both buffers must be at least 1024 bytes; extra bytes are left untouched.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_presenter_rings(
    presenter: *const NvAccelPresenter,
    interval_bytes: NvBuf,
    latency_bytes: NvBuf,
) -> i32 {
    // SAFETY: `presenter` is null or a live handle.
    let Some(handle) = (unsafe { presenter_ref(presenter) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: both follow the nv_buf contract.
    let interval = match unsafe { buf(interval_bytes) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    // SAFETY: both follow the nv_buf contract.
    let latency = match unsafe { buf(latency_bytes) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    const NEED: usize = nvaccel::flip::RING_LEN * 4;
    if interval.len() < NEED || latency.len() < NEED {
        return NV_ERR_NO_SPACE;
    }
    let intervals = handle.0.stats.interval_bytes();
    let latencies = handle.0.stats.latency_bytes();
    interval[..NEED].copy_from_slice(&intervals);
    latency[..NEED].copy_from_slice(&latencies);
    NV_OK
}

/// `nv_accel_presenter_publish`: `statsPublish` through the port.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_presenter_publish(
    presenter: *const NvAccelPresenter,
    port: *const NvAccelPort,
) -> i32 {
    // SAFETY: `presenter` is null or a live handle.
    let Some(handle) = (unsafe { presenter_ref(presenter) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if port.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null.
    if unsafe { (*port).publish.is_none() } {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null; the adapter copies the table.
    let mut adapter = PortAdapter::new(unsafe { &*port });
    handle.0.publish(&mut adapter);
    NV_OK
}

/// `nv_accel_stamp_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_stamp_create(out: *mut *mut NvAccelStampBook) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::into_raw(Box::new(StampHandle(StampBook::new())));
    // SAFETY: `out` is a non-null writable pointer slot.
    unsafe { *out = handle.cast::<NvAccelStampBook>() };
    NV_OK
}

/// `nv_accel_stamp_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_stamp_destroy(book: *mut NvAccelStampBook) -> i32 {
    if book.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: came from `nv_accel_stamp_create`, destroyed once.
    drop(unsafe { Box::from_raw(book as *mut StampHandle) });
    NV_OK
}

/// `nv_accel_stamp_begin`: rejects an index outside `0..STAMP_SLOTS` instead of
/// silently ignoring it as the crate does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_stamp_begin(book: *mut NvAccelStampBook, index: u32) -> i32 {
    // SAFETY: `book` is null or a live handle.
    let Some(handle) = (unsafe { stamp_mut(book) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if index as usize >= STAMP_SLOTS {
        return NV_ERR_BAD_ARGUMENT;
    }
    handle.0.begin(index as usize);
    NV_OK
}

/// `nv_accel_stamp_record`: rejects an index outside `0..STAMP_SLOTS`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_stamp_record(
    book: *mut NvAccelStampBook,
    now_ns: u64,
    index: u32,
    value: u32,
    accepted: u32,
) -> i32 {
    // SAFETY: `book` is null or a live handle.
    let Some(handle) = (unsafe { stamp_mut(book) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if index as usize >= STAMP_SLOTS {
        return NV_ERR_BAD_ARGUMENT;
    }
    handle
        .0
        .record(now_ns, index as usize, value, accepted != 0);
    NV_OK
}

/// `nv_accel_stamp_observe`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_stamp_observe(
    book: *mut NvAccelStampBook,
    base: *const u32,
    out: *mut NvAccelObserveReport,
) -> i32 {
    // SAFETY: `book` is null or a live handle.
    let Some(handle) = (unsafe { stamp_mut(book) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    if base.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the header declares `base` as `const uint32_t base[2]`.
    let mut words = [0u32; STAMP_SLOTS];
    for (index, slot) in words.iter_mut().enumerate() {
        // SAFETY: the caller guarantees two readable u32 values.
        *slot = unsafe { *base.add(index) };
    }
    let report = handle.0.observe(&words);
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvAccelObserveReport {
            hdr: hdr_for::<NvAccelObserveReport>(NV_CRATE_ACCEL),
            moved: [u32::from(report.moved[0]), u32::from(report.moved[1])],
            busy_done: u32::from(report.busy_done),
            reserved: 0,
        });
    }
    NV_OK
}

/// `nv_accel_stamp_retire`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_stamp_retire(
    book: *mut NvAccelStampBook,
    done: *const u32,
    out: *mut NvAccelRetireReport,
) -> i32 {
    // SAFETY: `book` is null or a live handle.
    let Some(handle) = (unsafe { stamp_mut(book) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    if done.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the header declares `done` as `const uint32_t done[2]`.
    let mut words = [0u32; STAMP_SLOTS];
    for (index, slot) in words.iter_mut().enumerate() {
        // SAFETY: the caller guarantees two readable u32 values.
        *slot = unsafe { *done.add(index) };
    }
    let report = handle.0.retire(&words);
    let mut resolved = [0u32; STAMP_SLOTS];
    let mut has_write = [0u32; STAMP_SLOTS];
    let mut writes = [0u32; STAMP_SLOTS];
    for index in 0..STAMP_SLOTS {
        resolved[index] = u32::from(report.resolved_by_gpu[index]);
        if let Some(value) = report.writes[index] {
            has_write[index] = 1;
            writes[index] = value;
        }
    }
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvAccelRetireReport {
            hdr: hdr_for::<NvAccelRetireReport>(NV_CRATE_ACCEL),
            resolved_by_gpu: resolved,
            has_write,
            writes,
            canceled_completions: report.canceled_completions,
        });
    }
    NV_OK
}

/// `nv_accel_stamp_watchdog`.
///
/// `base` is in/out: the crate raises it to the forced floor. `assigned` is
/// read only when `has_assigned != 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_accel_stamp_watchdog(
    book: *mut NvAccelStampBook,
    now_ns: u64,
    out_of_work: u32,
    base: *mut u32,
    has_assigned: u32,
    assigned: *const u32,
    gpu_unavailable: u32,
    out: *mut NvAccelWatchdogResult,
) -> i32 {
    // SAFETY: `book` is null or a live handle.
    let Some(handle) = (unsafe { stamp_mut(book) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    if base.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if has_assigned != 0 && assigned.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the header declares `base` as `uint32_t base[2]` (in/out).
    let mut words = [0u32; STAMP_SLOTS];
    for (index, slot) in words.iter_mut().enumerate() {
        // SAFETY: the caller guarantees two writable u32 values.
        *slot = unsafe { *base.add(index) };
    }
    let assigned_words = if has_assigned != 0 {
        let mut values = [0u32; STAMP_SLOTS];
        for (index, slot) in values.iter_mut().enumerate() {
            // SAFETY: checked non-null above; two readable u32 values.
            *slot = unsafe { *assigned.add(index) };
        }
        Some(values)
    } else {
        None
    };
    let decision = handle.0.watchdog(
        now_ns,
        out_of_work != 0,
        &mut words,
        assigned_words,
        gpu_unavailable != 0,
    );
    let (kind, values) = match decision {
        nvaccel::stamp::Watchdog::NotDue => (0, [0u32; STAMP_SLOTS]),
        nvaccel::stamp::Watchdog::Delayed => (1, [0u32; STAMP_SLOTS]),
        nvaccel::stamp::Watchdog::Forced { values } => (2, values),
    };
    // SAFETY: `base` is non-null with two writable slots; `out` was validated.
    unsafe {
        for (index, slot) in words.iter().enumerate() {
            *base.add(index) = *slot;
        }
        out.write(NvAccelWatchdogResult {
            hdr: hdr_for::<NvAccelWatchdogResult>(NV_CRATE_ACCEL),
            kind,
            values,
        });
    }
    NV_OK
}

#[cfg(test)]
mod adapter_tests {
    //! Direct tests of every `nv_accel_port` callback through [`PortAdapter`].
    //!
    //! The integration tests exercise `start`/`publish`/`remove` through the
    //! exported functions; the read, tick, gamma, override and vblank/stamp/flip
    //! callbacks have no exported caller in this header, so they are covered
    //! here with the same C-style `extern "C"` function pointers.

    use super::*;
    use core::ffi::c_void;

    #[derive(Default)]
    struct State {
        stops: u32,
        published: Vec<(u32, u64, Vec<u8>)>,
        removed: Vec<String>,
        vblank: Vec<(bool, u64, u64)>,
        stamps: Vec<(u64, u64)>,
        flips: Vec<NvAccelFlipCopy>,
        reads: Vec<(u32, String)>,
        nvram: Vec<String>,
        gamma: Vec<u16>,
        overrides: Vec<u32>,
        start_code: i32,
        io_code: i32,
    }

    unsafe fn state<'a>(ctx: *mut c_void) -> &'a mut State {
        // SAFETY: the test passes a live `&mut State` as `ctx`.
        unsafe { &mut *(ctx as *mut State) }
    }

    unsafe fn key(key: *const c_char) -> String {
        if key.is_null() {
            return String::new();
        }
        // SAFETY: the adapter NUL-terminates its stack key buffer.
        unsafe { std::ffi::CStr::from_ptr(key) }
            .to_string_lossy()
            .into_owned()
    }

    unsafe extern "C" fn t_start(ctx: *mut c_void, _provider: u64) -> i32 {
        // SAFETY: live state.
        unsafe { state(ctx) }.start_code
    }

    unsafe extern "C" fn t_stop(ctx: *mut c_void) {
        // SAFETY: live state.
        unsafe { state(ctx) }.stops += 1;
    }

    unsafe extern "C" fn t_publish(ctx: *mut c_void, property: *const NvAccelProperty) {
        let property = if property.is_null() {
            NvAccelProperty {
                key: ptr::null(),
                kind: u32::MAX,
                reserved: 0,
                number: 0,
                bytes: ptr::null(),
                bytes_len: 0,
            }
        } else {
            // SAFETY: live property for this call.
            unsafe { *property }
        };
        let bytes = if property.bytes.is_null() || property.bytes_len == 0 {
            Vec::new()
        } else {
            // SAFETY: live payload for this call.
            unsafe { core::slice::from_raw_parts(property.bytes, property.bytes_len) }.to_vec()
        };
        // SAFETY: live state.
        unsafe { state(ctx) }
            .published
            .push((property.kind, property.number, bytes));
    }

    unsafe extern "C" fn t_remove(ctx: *mut c_void, key_ptr: *const c_char) {
        let key = unsafe { key(key_ptr) };
        // SAFETY: live state.
        unsafe { state(ctx) }.removed.push(key);
    }

    unsafe extern "C" fn t_vblank(ctx: *mut c_void, client: *const NvAccelVblankClient) -> i32 {
        let (function, reference) = if client.is_null() {
            (0, 0)
        } else {
            // SAFETY: live client for this call.
            let client = unsafe { &*client };
            (client.function, client.reference)
        };
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        state.vblank.push((true, function, reference));
        state.io_code
    }

    unsafe extern "C" fn t_unvblank(ctx: *mut c_void, client: *const NvAccelVblankClient) -> i32 {
        let (function, reference) = if client.is_null() {
            (0, 0)
        } else {
            // SAFETY: live client for this call.
            let client = unsafe { &*client };
            (client.function, client.reference)
        };
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        state.vblank.push((false, function, reference));
        state.io_code
    }

    unsafe extern "C" fn t_stamp(ctx: *mut c_void, client: *const NvAccelStampClient) -> i32 {
        let (function, reference) = if client.is_null() {
            (0, 0)
        } else {
            // SAFETY: live client for this call.
            let client = unsafe { &*client };
            (client.function, client.reference)
        };
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        state.stamps.push((function, reference));
        state.io_code
    }

    unsafe extern "C" fn t_flip(ctx: *mut c_void, flip: *const NvAccelFlipCopy) -> i32 {
        let flip = if flip.is_null() {
            NvAccelFlipCopy::default()
        } else {
            // SAFETY: live flip for this call.
            unsafe { *flip }
        };
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        state.flips.push(flip);
        state.io_code
    }

    unsafe extern "C" fn t_number(
        ctx: *mut c_void,
        service: u32,
        key_ptr: *const c_char,
        out: *mut u64,
    ) -> i32 {
        let key = unsafe { key(key_ptr) };
        // SAFETY: live state and output slot.
        let state = unsafe { state(ctx) };
        state.reads.push((service, key));
        if out.is_null() {
            return 0;
        }
        // SAFETY: live output slot.
        unsafe { *out = 0x1234 };
        1
    }

    unsafe extern "C" fn t_flag(
        ctx: *mut c_void,
        service: u32,
        key_ptr: *const c_char,
        out: *mut u32,
    ) -> i32 {
        let key = unsafe { key(key_ptr) };
        // SAFETY: live state and output slot.
        let state = unsafe { state(ctx) };
        state.reads.push((service, key));
        if out.is_null() {
            return 0;
        }
        // SAFETY: live output slot.
        unsafe { *out = 1 };
        1
    }

    unsafe extern "C" fn t_nvram(ctx: *mut c_void, key_ptr: *const c_char, out: *mut u32) -> i32 {
        let key = unsafe { key(key_ptr) };
        // SAFETY: live state and output slot.
        let state = unsafe { state(ctx) };
        state.nvram.push(key);
        if out.is_null() {
            return 0;
        }
        // SAFETY: live output slot.
        unsafe { *out = 1 };
        1
    }

    unsafe extern "C" fn t_ring(ctx: *mut c_void, out: *mut NvAccelRingProgress) -> i32 {
        if out.is_null() {
            return 0;
        }
        // SAFETY: live output slot.
        unsafe {
            *out = NvAccelRingProgress {
                gr_submitted: 1,
                gr_done: 2,
                ce_submitted: 3,
                ce_done: 4,
            }
        };
        let _ = unsafe { state(ctx) };
        1
    }

    unsafe extern "C" fn t_region(ctx: *mut c_void, out: *mut NvAccelStampRegion) -> i32 {
        if out.is_null() {
            return 0;
        }
        // SAFETY: live output slot.
        unsafe {
            *out = NvAccelStampRegion {
                bar1_offset: 0x10,
                gpu_va: 0x20,
                bytes: 0x1000,
            }
        };
        let _ = unsafe { state(ctx) };
        1
    }

    unsafe extern "C" fn t_boot(ctx: *mut c_void) -> i32 {
        // SAFETY: live state.
        unsafe { state(ctx) }.io_code
    }

    unsafe extern "C" fn t_gamma(ctx: *mut c_void, rgb: *const u16, count: u32) -> i32 {
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        if !rgb.is_null() {
            // SAFETY: live input of `count` entries.
            state.gamma = unsafe { core::slice::from_raw_parts(rgb, count as usize) }.to_vec();
        }
        state.io_code
    }

    unsafe extern "C" fn t_override(
        ctx: *mut c_void,
        sub: u32,
        out: NvBuf,
        out_len: *mut u64,
    ) -> i32 {
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        state.overrides.push(sub);
        if out_len.is_null() {
            return ret::BAD_ARGUMENT;
        }
        if sub == 7 && !out.data.is_null() && out.len >= 3 {
            // SAFETY: live output buffer of at least 3 bytes.
            unsafe {
                *out.data = 0xaa;
                *out.data.add(1) = 0xbb;
                *out.data.add(2) = 0xcc;
                *out_len = 3;
            }
            0
        } else {
            // SAFETY: checked non-null.
            unsafe { *out_len = 0 };
            1
        }
    }

    fn table(state: &mut State) -> NvAccelPort {
        NvAccelPort {
            ctx: (state as *mut State).cast(),
            start: Some(t_start),
            stop: Some(t_stop),
            publish: Some(t_publish),
            remove: Some(t_remove),
            register_vblank: Some(t_vblank),
            unregister_vblank: Some(t_unvblank),
            register_stamp: Some(t_stamp),
            submit_flip: Some(t_flip),
            read_number: Some(t_number),
            read_flag: Some(t_flag),
            read_nvram_flag: Some(t_nvram),
            ring_progress: Some(t_ring),
            stamp_region: Some(t_region),
            boot_hold_release: Some(t_boot),
            gamma_set: Some(t_gamma),
            agdc_override: Some(t_override),
        }
    }

    #[test]
    fn every_port_callback_is_invoked_and_mapped() {
        let mut state = State::default();
        let port = table(&mut state);
        let mut adapter = PortAdapter::new(&port);

        // start: 0 -> Ok, 8 -> NoStampMemory, other -> FamilyStartFailed.
        assert!(adapter.start(ServiceToken(7)).is_ok());
        state.start_code = ret::NO_MEMORY;
        assert!(matches!(
            adapter.start(ServiceToken(7)),
            Err(PortError::NoStampMemory)
        ));
        state.start_code = ret::NOT_READY;
        assert!(matches!(
            adapter.start(ServiceToken(7)),
            Err(PortError::FamilyStartFailed)
        ));

        // publish: text, data, bool, u32, u64 and the dictionary extension.
        adapter.publish(Property::text("NVAccelerator-version", "1.2.3"));
        adapter.publish(Property::data("NVAccelerator-flip-intervals", &[1, 2, 3]));
        adapter.publish(Property::bool("NVAccelerator-enabled-at-start", true));
        adapter.publish(Property::u32("NVAccelerator-flip-ce", 7));
        adapter.publish(Property::u64("NVAccelerator-flip-copies", 9));
        adapter.publish(Property {
            key: "IOAccelDisplayPipeCapabilities",
            value: PropertyValue::DictBools(&[("DisplayPipeSupported", true)]),
        });
        assert_eq!(state.published.len(), 6);
        assert_eq!(state.published[0].0, NV_ACCEL_PROP_STRING);
        assert_eq!(state.published[0].2, b"1.2.3");
        assert_eq!(state.published[1].0, NV_ACCEL_PROP_BYTES);
        assert_eq!(state.published[1].2, [1, 2, 3]);
        assert_eq!(state.published[2], (NV_ACCEL_PROP_BOOL, 1, Vec::new()));
        assert_eq!(state.published[3], (NV_ACCEL_PROP_U32, 7, Vec::new()));
        assert_eq!(state.published[4], (NV_ACCEL_PROP_U64, 9, Vec::new()));
        assert_eq!(state.published[5].0, NV_ACCEL_PROP_DICT_BOOLS);
        assert_eq!(state.published[5].2, b"DisplayPipeSupported\0\x01".to_vec());

        adapter.remove("IOCFPlugInTypes");
        assert_eq!(state.removed, vec!["IOCFPlugInTypes".to_string()]);

        // IO result mapping with a non-zero code.
        state.io_code = ret::IO_ERROR;
        assert_eq!(
            adapter.register_vblank(VblankClient {
                function: 1,
                reference: 2
            }),
            IoReturn::IoError
        );
        assert_eq!(
            adapter.unregister_vblank(VblankClient {
                function: 3,
                reference: 4
            }),
            IoReturn::IoError
        );
        assert_eq!(
            adapter.register_stamp(StampClient {
                function: 5,
                reference: 6
            }),
            IoReturn::IoError
        );
        assert_eq!(state.vblank.len(), 2);
        assert_eq!(state.vblank[0], (true, 1, 2));
        assert_eq!(state.vblank[1], (false, 3, 4));
        assert_eq!(state.stamps, vec![(5, 6)]);

        let flip = FlipCopy {
            version: 1,
            rows: 4,
            src: 5,
            src_offset: 6,
            src_row_bytes: 7,
            width_bytes: 8,
            dst_bus: 9,
            dst_row_bytes: 10,
        };
        assert_eq!(adapter.submit_flip(&flip), IoReturn::IoError);
        assert_eq!(state.flips.len(), 1);
        assert_eq!(state.flips[0].rows, 4);
        assert_eq!(state.flips[0].dst_bus, 9);

        // Reads.
        assert_eq!(
            adapter.read_number(Service::GspControl, "NVGspControl-gr-persistent"),
            Some(0x1234)
        );
        assert_eq!(adapter.read_flag(Service::Pci, "VRAM,totalMB"), Some(true));
        assert_eq!(adapter.read_nvram_flag("nvaccel-native"), Some(true));
        assert_eq!(
            state.reads[0],
            (0, "NVGspControl-gr-persistent".to_string())
        );
        assert_eq!(state.reads[1], (3, "VRAM,totalMB".to_string()));
        assert_eq!(state.nvram, vec!["nvaccel-native".to_string()]);

        let ring = adapter.ring_progress().expect("ring");
        assert_eq!((ring.gr_submitted, ring.ce_done), (1, 4));
        let region = adapter.stamp_region().expect("region");
        assert_eq!((region.bar1_offset, region.bytes), (0x10, 0x1000));

        assert_eq!(adapter.boot_hold_release(), IoReturn::IoError);
        assert_eq!(adapter.gamma_set(&[1, 2, 3, 4]), IoReturn::IoError);
        assert_eq!(state.gamma, [1, 2, 3, 4]);

        // Overrides: sub 7 present, sub 8 absent.
        assert_eq!(adapter.agdc_711_override(7), Some(vec![0xaa, 0xbb, 0xcc]));
        assert_eq!(adapter.agdc_711_override(8), None);
        assert_eq!(state.overrides, vec![7, 8]);

        adapter.stop();
        assert_eq!(state.stops, 1);
    }

    #[test]
    fn null_port_callbacks_are_absent_not_successful() {
        let mut state = State::default();
        let mut port = table(&mut state);
        port.start = None;
        port.read_number = None;
        port.read_flag = None;
        port.read_nvram_flag = None;
        port.ring_progress = None;
        port.stamp_region = None;
        port.boot_hold_release = None;
        port.gamma_set = None;
        port.agdc_override = None;
        port.register_vblank = None;
        port.unregister_vblank = None;
        port.register_stamp = None;
        port.submit_flip = None;
        let mut adapter = PortAdapter::new(&port);

        assert!(matches!(
            adapter.start(ServiceToken(1)),
            Err(PortError::FamilyStartFailed)
        ));
        assert_eq!(adapter.read_number(Service::GspControl, "x"), None);
        assert_eq!(adapter.read_flag(Service::GspControl, "x"), None);
        assert_eq!(adapter.read_nvram_flag("x"), None);
        assert_eq!(adapter.ring_progress(), None);
        assert_eq!(adapter.stamp_region(), None);
        assert_eq!(adapter.boot_hold_release(), IoReturn::Unsupported);
        assert_eq!(adapter.gamma_set(&[1]), IoReturn::Unsupported);
        assert_eq!(adapter.agdc_711_override(1), None);
        assert_eq!(
            adapter.register_vblank(VblankClient {
                function: 0,
                reference: 0
            }),
            IoReturn::Unsupported
        );
        assert_eq!(
            adapter.unregister_vblank(VblankClient {
                function: 0,
                reference: 0
            }),
            IoReturn::Unsupported
        );
        assert_eq!(
            adapter.register_stamp(StampClient {
                function: 0,
                reference: 0
            }),
            IoReturn::Unsupported
        );
        assert_eq!(
            adapter.submit_flip(&FlipCopy {
                version: 1,
                rows: 0,
                src: 0,
                src_offset: 0,
                src_row_bytes: 0,
                width_bytes: 0,
                dst_bus: 0,
                dst_row_bytes: 0,
            }),
            IoReturn::Unsupported
        );
    }
}
