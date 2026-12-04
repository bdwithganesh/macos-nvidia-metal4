//! `shims/include/nv_gsp_control.h` — the `nvgsp-gsp` C ABI.
//!
//! Three declarations carry a documented caveat (they are still exported and
//! tested, but the header and the C source disagree): see
//! [`crate::inventory`] entries with [`crate::inventory::EntryStatus::ImplementedWithCaveat`]
//! and `docs/PORT-nv-ffi.md` §5.
//!
//! Convention used by every buffer-writing entry point here: when the caller's
//! `nv_buf` is too small, `*out_written` is set to the required byte count and
//! the call returns `NV_ERR_NO_SPACE` (`nv_gsp_control.h` preamble).

use core::mem::size_of;

use nvgsp_gsp::commands::{AuxCommand, DpAuxParams, decode_dp_aux_reply};
use nvgsp_gsp::control::{self, ExpectedControl};
use nvgsp_gsp::diagnostic;
use nvgsp_gsp::init_args::{InitQueueResetState, init_queue_reset_state};
use nvgsp_gsp::msgq::{
    self, CommandQueue, EnqueuePlan, MsgqV2Header, RpcSequencer, StatusHeaderView,
};
use nvgsp_gsp::registry;
use nvgsp_gsp::{Error, GspQueueElementHeader};

use crate::common::{
    NV_CRATE_GSP_CONTROL, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_CHECKSUM, NV_ERR_FULL,
    NV_ERR_NO_SPACE, NV_ERR_RANGE, NV_ERR_STATE, NV_ERR_TRUNCATED, NV_ERR_UNSUPPORTED, NV_OK,
    NvAbi, NvBuf, NvCbuf, NvRange, abi_info, buf, cbuf, hdr_for, input_covers, output_fits,
};

/// `NV_GSP_CONTROL_HEADER_BYTES`.
pub const NV_GSP_CONTROL_HEADER_BYTES: usize = 40;
/// `NV_GSP_CONTROL_RECORD_TO_CONTROL`.
pub const NV_GSP_CONTROL_RECORD_TO_CONTROL: usize = 56;
/// `NV_GSP_CONTROL_MAX_PARAMS` (3860).
pub const NV_GSP_CONTROL_MAX_PARAMS: usize = control::MAX_CONTROL_PARAMS;
/// `NV_GSP_CONTROL_MAX_RPC_RECORD` (3900).
pub const NV_GSP_CONTROL_MAX_RPC_RECORD: usize = 3900;
/// `NV_GSP_CONTROL_ELEMENT_HEADER_BYTES`.
pub const NV_GSP_CONTROL_ELEMENT_HEADER_BYTES: usize = 24;
/// `NV_GSP_CONTROL_MAX_ELEMENTS` (16).
pub const NV_GSP_CONTROL_MAX_ELEMENTS: u32 = 16;

/// Offset of the echoed params inside a status-queue record.
const PARAMS_OFFSET: usize = NV_GSP_CONTROL_RECORD_TO_CONTROL + NV_GSP_CONTROL_HEADER_BYTES;

// ---------------------------------------------------------------------------
// ABI images
// ---------------------------------------------------------------------------

/// `nv_gsp_control_header` (40 bytes) = `abi::ControlHeader615`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlHeader {
    /// Client handle.
    pub client: u32,
    /// Object handle.
    pub object: u32,
    /// RM control command.
    pub command: u32,
    /// RM status (reply only).
    pub status: u32,
    /// Params bytes that follow.
    pub params_bytes: u32,
    /// RPC flags (reply only).
    pub rpc_flags: u32,
    /// Control flags.
    pub control_flags: u32,
    /// Access rights.
    pub access_right: u32,
    /// Must be zero.
    pub reserved: u64,
}

/// `nv_gsp_control_status` (16 bytes) = `error::Status`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlStatus {
    /// RPC result word.
    pub rpc: u32,
    /// RPC private result.
    pub private_result: u32,
    /// Control header status.
    pub control: u32,
    /// `rpcFlags`.
    pub rpc_flags: u32,
}

/// `nv_gsp_control_expected` (40 bytes): echo identity for a reply.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlExpected {
    /// Const input header; validated, not written back.
    pub hdr: NvAbi,
    /// Client the request used.
    pub client: u32,
    /// Object the request used.
    pub object: u32,
    /// Command the request used.
    pub command: u32,
    /// Params size the request used.
    pub params_bytes: u32,
    /// Reserved, unused.
    pub reserved0: [u8; 8],
}

/// `nv_gsp_control_reply` (104 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlReply {
    /// ABI header.
    pub hdr: NvAbi,
    /// Echoed control header.
    pub header: NvGspControlHeader,
    /// RPC result (`record + 40`).
    pub rpc_result: u32,
    /// RPC private result (`record + 44`).
    pub private_result: u32,
    /// Echoed params, relative to the record buffer.
    pub params: NvRange,
    /// Four-word status with C++ precedence.
    pub status: NvGspControlStatus,
    /// 1 when every result word and `rpcFlags` is zero.
    pub successful: u8,
    /// Reserved, zero.
    pub reserved0: [u8; 7],
}

/// `nv_gsp_control_msgq_v2` (48 bytes): parsed v2 header plus the ABI header.
///
/// The wire header is 32 bytes and has no producer/consumer pointers; those
/// fields are reported as zero by `nv_gsp_control_msgq_parse` and are supplied
/// as call arguments by `nv_gsp_control_status_view`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlMsgqV2 {
    /// ABI header.
    pub hdr: NvAbi,
    /// Raw version word (`minor << 16 | major`).
    pub version: u32,
    /// Queue bytes (0x40000).
    pub size: u32,
    /// Slot size (4096).
    pub msg_size: u32,
    /// Slot count (63).
    pub msg_count: u32,
    /// Not part of the v2 wire header; reported as 0.
    pub write_ptr: u32,
    /// Not part of the v2 wire header; reported as 0.
    pub rx_head: u32,
    /// First slot offset (4096).
    pub entry_off: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

/// `nv_gsp_control_enqueue` (32 bytes) = `msgq::EnqueuePlan`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlEnqueue {
    /// ABI header.
    pub hdr: NvAbi,
    /// First slot of the record.
    pub first_slot: u32,
    /// Slots spanned.
    pub elements: u32,
    /// Monotonic index before the record.
    pub write_before: u32,
    /// Monotonic index the queue should publish.
    pub write_after: u32,
}

/// `nv_gsp_control_link_state` (32 bytes) = `msgq::StatusHeaderView`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlLinkState {
    /// ABI header.
    pub hdr: NvAbi,
    /// Producer slot (`rx_head % 63`).
    pub rx_head: u32,
    /// Consumer slot (`status_read_ptr % 63`).
    pub status_read_ptr: u32,
    /// 1 when every pinned geometry field matches.
    pub linked: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

/// `nv_gsp_control_element` (40 bytes).
///
/// The names are the header's; the C++/crate `GspQueueElementHeader` calls the
/// same six words `mctp_magic`, `mctp_payload_size`, `mctp_header`,
/// `nvdm_header`, `nvdm_payload_size`, `reserved`. Same layout, positional
/// copy; see the inventory caveat.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlElement {
    /// ABI header.
    pub hdr: NvAbi,
    /// Header name: `owner`; C++: `mctp_magic`.
    pub owner: u32,
    /// Header name: `type`; C++: `mctp_payload_size`.
    pub type_: u32,
    /// Header name: `size`; C++: `mctp_header`.
    pub size: u32,
    /// Header name: `flags`; C++: `nvdm_header`.
    pub flags: u32,
    /// Header name: `status`; C++: `nvdm_payload_size`.
    pub status: u32,
    /// Reserved, zero in both.
    pub reserved: u32,
}

/// `nv_gsp_control_aux_params` (56 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlAuxParams {
    /// ABI header.
    pub hdr: NvAbi,
    /// Display id.
    pub display_id: u32,
    /// AUX command word (`0x9`, `0x5` or `0x1`).
    pub command: u32,
    /// DPCD / I2C address.
    pub address: u32,
    /// Read length minus one.
    pub size: u32,
    /// 16-byte data buffer (zeros on a read request).
    pub data: [u8; 16],
    /// Reserved, zero.
    pub reserved0: [u8; 8],
}

/// `nv_gsp_control_aux_reply` (48 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspControlAuxReply {
    /// ABI header.
    pub hdr: NvAbi,
    /// RM status word (0 on success, first non-zero status otherwise).
    pub status: u32,
    /// Reply bytes done.
    pub bytes_done: u32,
    /// AUX reply code.
    pub reply: u32,
    /// 16-byte data buffer.
    pub data: [u8; 16],
    /// Reserved, zero.
    pub reserved0: [u8; 4],
}

// ---------------------------------------------------------------------------
// nv_status mapping
// ---------------------------------------------------------------------------

/// Maps a crate error to `nv_status`.
///
/// `decoding` selects the status for a short *input* (`NV_ERR_TRUNCATED`)
/// instead of a short *output* (`NV_ERR_NO_SPACE`); both use
/// `Error::ShortBuffer` in the crate.
fn error_status(error: &Error, decoding: bool) -> i32 {
    match error {
        Error::ShortBuffer { .. } if decoding => NV_ERR_TRUNCATED,
        Error::ShortBuffer { .. } => NV_ERR_NO_SPACE,
        Error::BadMagic { .. } => NV_ERR_CHECKSUM,
        Error::BadLength { .. } => NV_ERR_TRUNCATED,
        Error::LengthMismatch { .. } if decoding => NV_ERR_TRUNCATED,
        Error::LengthMismatch { .. } => NV_ERR_BAD_ARGUMENT,
        Error::Mismatch { .. } => NV_ERR_STATE,
        Error::NonZeroReserved => NV_ERR_CHECKSUM,
        Error::ParamsTooLarge { .. } => NV_ERR_RANGE,
        Error::QueueFull { .. } => NV_ERR_FULL,
        Error::Invalid(_) => NV_ERR_BAD_ARGUMENT,
        Error::Status(_) => NV_ERR_STATE,
        Error::Unsupported(_) => NV_ERR_UNSUPPORTED,
    }
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

/// Fills `out` with `NV_CRATE_GSP_CONTROL` and this build's version.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_abi_info(out: *mut NvAbi) -> i32 {
    abi_info(out, NV_CRATE_GSP_CONTROL)
}

/// Number of functions declared in `nv_gsp_control.h` (22).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_function_count() -> i32 {
    22
}

/// `build_control_into()` plus the `userRpcImpl` 3900-byte transport limit.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_build(
    client: u32,
    object: u32,
    command: u32,
    params: NvCbuf,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only params and writable output for this call.
    let (params, out) = match unsafe { (cbuf(params), buf(out)) } {
        (Ok(params), Ok(out)) => (params, out),
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    if params.len() > NV_GSP_CONTROL_MAX_PARAMS {
        return NV_ERR_RANGE;
    }
    match control::build_control_into(out, client, object, command, params) {
        Ok(written) => {
            // SAFETY: `out_written` was checked non-null.
            unsafe { *out_written = written as u64 };
            NV_OK
        }
        Err(Error::ShortBuffer { need, .. }) => {
            // SAFETY: `out_written` was checked non-null.
            unsafe { *out_written = need as u64 };
            NV_ERR_NO_SPACE
        }
        Err(error) => error_status(&error, false),
    }
}

/// `decode_control_reply()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_decode_reply(
    record: NvCbuf,
    expected: *const NvGspControlExpected,
    out: *mut NvGspControlReply,
) -> i32 {
    if expected.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only record for this call (`nv_cbuf` contract).
    let record = match unsafe { cbuf(record) } {
        Ok(record) => record,
        Err(status) => return status,
    };
    // SAFETY: both pointers are non-null; `expected` is a const input whose
    // header is checked before its fields are read, `out` is writable.
    let (expected, out) = unsafe { (&*expected, &mut *out) };
    if !input_covers::<NvGspControlExpected>(&expected.hdr) {
        return NV_ERR_ABI;
    }
    if !output_fits(&out.hdr, size_of::<NvGspControlReply>()) {
        return NV_ERR_ABI;
    }
    let expectation = ExpectedControl {
        client: expected.client,
        object: expected.object,
        command: expected.command,
        params_bytes: expected.params_bytes,
    };
    let reply = match control::decode_control_reply(record, expectation) {
        Ok(reply) => reply,
        Err(error) => return error_status(&error, true),
    };
    let status = reply.status();
    *out = NvGspControlReply {
        hdr: hdr_for::<NvGspControlReply>(NV_CRATE_GSP_CONTROL),
        header: NvGspControlHeader {
            client: reply.header.client,
            object: reply.header.object,
            command: reply.header.command,
            status: reply.header.status,
            params_bytes: reply.header.params_bytes,
            rpc_flags: reply.header.rpc_flags,
            control_flags: reply.header.control_flags,
            access_right: reply.header.access_right,
            reserved: reply.header.reserved,
        },
        rpc_result: reply.rpc_result,
        private_result: reply.private_result,
        params: NvRange {
            offset: PARAMS_OFFSET as u64,
            bytes: reply.params.len() as u64,
        },
        status: NvGspControlStatus {
            rpc: status.rpc,
            private_result: status.private,
            control: status.control,
            rpc_flags: status.rpc_flags,
        },
        successful: reply.successful() as u8,
        reserved0: [0; 7],
    };
    NV_OK
}

/// `MsgqV2Header::production()` / `write_into()`.
///
/// CAVEAT: the v2 wire header has no `writePtr`/`rxHead` fields. The wrapper
/// writes the production header and accepts the two arguments only when they
/// are zero; a non-zero value cannot be represented and is refused instead of
/// being dropped. Use [`nv_gsp_control_status_view`] for the compatibility
/// view that does carry those slots.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_msgq_write(
    write_ptr: u32,
    rx_head: u32,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if write_ptr != 0 || rx_head != 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's writable output for this call (`nv_buf` contract).
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    if out.len() < MsgqV2Header::BYTES {
        // SAFETY: `out_written` was checked non-null.
        unsafe { *out_written = MsgqV2Header::BYTES as u64 };
        return NV_ERR_NO_SPACE;
    }
    match MsgqV2Header::production().write_into(out) {
        Ok(()) => {
            // SAFETY: `out_written` was checked non-null.
            unsafe { *out_written = MsgqV2Header::BYTES as u64 };
            NV_OK
        }
        Err(error) => error_status(&error, false),
    }
}

/// `MsgqV2Header::parse()`.
///
/// CAVEAT: `write_ptr`/`rx_head` are not fields of the v2 wire header and are
/// reported as 0.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_msgq_parse(bytes: NvCbuf, out: *mut NvGspControlMsgqV2) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only header image for this call.
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_control_msgq_v2`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspControlMsgqV2>()) {
        return NV_ERR_ABI;
    }
    let header = match MsgqV2Header::parse(bytes) {
        Ok(header) => header,
        Err(error) => return error_status(&error, true),
    };
    *out = NvGspControlMsgqV2 {
        hdr: hdr_for::<NvGspControlMsgqV2>(NV_CRATE_GSP_CONTROL),
        version: (u32::from(header.version_minor) << 16) | u32::from(header.version_major),
        size: header.size,
        msg_size: header.msg_size,
        msg_count: header.msg_count,
        write_ptr: 0,
        rx_head: 0,
        entry_off: header.entry_off,
        reserved: 0,
    };
    NV_OK
}

/// `StatusHeaderView::from_v2()` + `is_linked()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_status_view(
    v2: *const NvGspControlMsgqV2,
    rx_head: u32,
    status_read_ptr: u32,
    out: *mut NvGspControlLinkState,
) -> i32 {
    if v2.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers are non-null; `v2` is a const input whose header
    // is checked before its fields are read, `out` is writable.
    let (v2, out) = unsafe { (&*v2, &mut *out) };
    if !input_covers::<NvGspControlMsgqV2>(&v2.hdr) {
        return NV_ERR_ABI;
    }
    if !output_fits(&out.hdr, size_of::<NvGspControlLinkState>()) {
        return NV_ERR_ABI;
    }
    let header = MsgqV2Header {
        version_major: (v2.version & 0xffff) as u16,
        version_minor: (v2.version >> 16) as u16,
        size: v2.size,
        msg_size: v2.msg_size,
        msg_count: v2.msg_count,
        entry_off: v2.entry_off,
        reserved: [0; 3],
    };
    let view = StatusHeaderView::from_v2(&header, rx_head, status_read_ptr);
    *out = NvGspControlLinkState {
        hdr: hdr_for::<NvGspControlLinkState>(NV_CRATE_GSP_CONTROL),
        rx_head: view.write_ptr,
        status_read_ptr: view.read_ptr,
        linked: view.is_linked() as u32,
        reserved: 0,
    };
    NV_OK
}

/// `plan_enqueue()`: admission and slot math for one record.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_enqueue_plan(
    write: u32,
    tail: u32,
    record_bytes: u64,
    out: *mut NvGspControlEnqueue,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null writable `nv_gsp_control_enqueue`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspControlEnqueue>()) {
        return NV_ERR_ABI;
    }
    let Ok(record_bytes) = usize::try_from(record_bytes) else {
        return NV_ERR_RANGE;
    };
    match msgq::plan_enqueue(write, tail, record_bytes) {
        Ok(plan) => {
            *out = NvGspControlEnqueue {
                hdr: hdr_for::<NvGspControlEnqueue>(NV_CRATE_GSP_CONTROL),
                first_slot: plan.first_slot,
                elements: plan.elements,
                write_before: plan.write_before,
                write_after: plan.write_after,
            };
            NV_OK
        }
        Err(error) => error_status(&error, false),
    }
}

/// `CommandQueue::plan()`: the same admission rule over a caller-held index.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_queue_plan(
    write: u32,
    tx_tail: u32,
    record_bytes: u64,
    out: *mut NvGspControlEnqueue,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null writable `nv_gsp_control_enqueue`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspControlEnqueue>()) {
        return NV_ERR_ABI;
    }
    let Ok(record_bytes) = usize::try_from(record_bytes) else {
        return NV_ERR_RANGE;
    };
    match CommandQueue::new(write).plan(tx_tail, record_bytes) {
        Ok(plan) => {
            *out = NvGspControlEnqueue {
                hdr: hdr_for::<NvGspControlEnqueue>(NV_CRATE_GSP_CONTROL),
                first_slot: plan.first_slot,
                elements: plan.elements,
                write_before: plan.write_before,
                write_after: plan.write_after,
            };
            NV_OK
        }
        Err(error) => error_status(&error, false),
    }
}

/// `write_record()`: copies `record` into `queue` at `plan.first_slot`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_queue_write(
    plan: *const NvGspControlEnqueue,
    record: NvCbuf,
    queue: NvBuf,
) -> i32 {
    if plan.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `plan` is non-null and points to a const enqueue plan whose
    // header is checked before use; the buffers follow their nv_cbuf/nv_buf
    // contracts for this call.
    let (plan, record, queue) = match unsafe { (&*plan, cbuf(record), buf(queue)) } {
        (plan, Ok(record), Ok(queue)) => (plan, record, queue),
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    if !input_covers::<NvGspControlEnqueue>(&plan.hdr) {
        return NV_ERR_ABI;
    }
    let enqueue = EnqueuePlan {
        write_before: plan.write_before,
        first_slot: plan.first_slot,
        elements: plan.elements,
        write_after: plan.write_after,
    };
    match msgq::write_record(queue, enqueue, record) {
        Ok(()) => NV_OK,
        Err(error) => error_status(&error, false),
    }
}

/// `status_entry_offset(slot)`.
///
/// The C++ does not bound `slot`; the shim must pass `0..63`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_status_entry(slot: u32, out_offset: *mut u64) -> i32 {
    if out_offset.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let offset = msgq::status_entry_offset(slot);
    // SAFETY: `out_offset` was checked non-null.
    unsafe { *out_offset = offset as u64 };
    NV_OK
}

/// `publish_status_read()`: the new monotonic counter plus the echoed request.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_publish_status_read(
    current: u32,
    requested: u32,
    out_current: *mut u32,
    out_requested: *mut u32,
) -> i32 {
    if out_current.is_null() || out_requested.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let (_, new_current) = match msgq::publish_status_read(current, requested) {
        Ok(pair) => pair,
        Err(error) => return error_status(&error, false),
    };
    // SAFETY: both output pointers were checked non-null.
    unsafe {
        *out_current = new_current;
        *out_requested = requested;
    }
    NV_OK
}

/// `build_rpc_record()`: 24-byte element header + 32-byte RPC header + payload.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_record_build_rpc(
    function: u32,
    sequence: u32,
    payload: NvCbuf,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only payload and writable output for this call.
    let (payload, out) = match unsafe { (cbuf(payload), buf(out)) } {
        (Ok(payload), Ok(out)) => (payload, out),
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    match msgq::build_rpc_record(function, payload, sequence) {
        Ok(record) => {
            if out.len() < record.len() {
                // SAFETY: `out_written` was checked non-null.
                unsafe { *out_written = record.len() as u64 };
                return NV_ERR_NO_SPACE;
            }
            out[..record.len()].copy_from_slice(&record);
            // SAFETY: `out_written` was checked non-null.
            unsafe { *out_written = record.len() as u64 };
            NV_OK
        }
        Err(error) => error_status(&error, false),
    }
}

/// `build_control_record()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_record_build_control(
    sequence: u32,
    control: NvCbuf,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only control payload and writable output.
    let (control, out) = match unsafe { (cbuf(control), buf(out)) } {
        (Ok(control), Ok(out)) => (control, out),
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    match msgq::build_control_record(control, sequence) {
        Ok(record) => {
            if out.len() < record.len() {
                // SAFETY: `out_written` was checked non-null.
                unsafe { *out_written = record.len() as u64 };
                return NV_ERR_NO_SPACE;
            }
            out[..record.len()].copy_from_slice(&record);
            // SAFETY: `out_written` was checked non-null.
            unsafe { *out_written = record.len() as u64 };
            NV_OK
        }
        Err(error) => error_status(&error, false),
    }
}

/// `parse_element()`.
///
/// CAVEAT: the six words are copied positionally into the header's
/// `owner`/`type`/`size`/`flags`/`status` names; see the struct doc.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_element_parse(
    bytes: NvCbuf,
    out: *mut NvGspControlElement,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only element image for this call.
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_control_element`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspControlElement>()) {
        return NV_ERR_ABI;
    }
    match msgq::parse_element(bytes) {
        Ok(element) => {
            *out = element_into(element);
            NV_OK
        }
        Err(error) => error_status(&error, true),
    }
}

/// Positional copy of `GspQueueElementHeader` into the header's word names.
fn element_into(element: GspQueueElementHeader) -> NvGspControlElement {
    NvGspControlElement {
        hdr: hdr_for::<NvGspControlElement>(NV_CRATE_GSP_CONTROL),
        owner: element.mctp_magic,
        type_: element.mctp_payload_size,
        size: element.mctp_header,
        flags: element.nvdm_header,
        status: element.nvdm_payload_size,
        reserved: element.reserved,
    }
}

/// `build_registry()`: parses the `key=value;` spec into the packed table.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_registry_build(
    spec: NvCbuf,
    capacity: u32,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only spec and writable output.
    let (spec, out) = match unsafe { (cbuf(spec), buf(out)) } {
        (Ok(spec), Ok(out)) => (spec, out),
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    match registry::build_registry(spec, capacity as usize) {
        Ok(table) => {
            if out.len() < table.bytes.len() {
                // SAFETY: `out_written` was checked non-null.
                unsafe { *out_written = table.bytes.len() as u64 };
                return NV_ERR_NO_SPACE;
            }
            out[..table.bytes.len()].copy_from_slice(&table.bytes);
            // SAFETY: `out_written` was checked non-null.
            unsafe { *out_written = table.bytes.len() as u64 };
            NV_OK
        }
        Err(error) => error_status(&error, false),
    }
}

/// `encode_nvkv()`: registry table to NVKV byte stream.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_registry_nvkv(
    table: NvCbuf,
    capacity: u32,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only table and writable output.
    let (table, out) = match unsafe { (cbuf(table), buf(out)) } {
        (Ok(table), Ok(out)) => (table, out),
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    match registry::encode_nvkv(table, capacity as usize) {
        Ok(encoded) => {
            if out.len() < encoded.len() {
                // SAFETY: `out_written` was checked non-null.
                unsafe { *out_written = encoded.len() as u64 };
                return NV_ERR_NO_SPACE;
            }
            out[..encoded.len()].copy_from_slice(&encoded);
            // SAFETY: `out_written` was checked non-null.
            unsafe { *out_written = encoded.len() as u64 };
            NV_OK
        }
        Err(error) => error_status(&error, false),
    }
}

/// `RpcSequencer::next_sequence()` over a caller-owned counter.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_sequence_next(counter: *mut u32, out_seq: *mut u32) -> i32 {
    if counter.is_null() || out_seq.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers were checked non-null; `counter` is the
    // caller-owned monotonic counter and `out_seq` is writable.
    let (counter, out_seq) = unsafe { (&mut *counter, &mut *out_seq) };
    let mut sequencer = RpcSequencer::new();
    sequencer.set_counter(*counter);
    *out_seq = sequencer.next_sequence();
    *counter = sequencer.counter();
    NV_OK
}

/// `init_queue_reset_state()`.
///
/// `out_state` codes: 0 = `Parse`, 1 = `AwaitProducer`, 2 = `TimedOut`
/// (declaration order of `nvgsp_gsp::init_args::InitQueueResetState`).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_init_queue_reset(
    deadline: u64,
    now: u64,
    read: u32,
    write: u32,
    out_state: *mut u32,
) -> i32 {
    if out_state.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let state = match init_queue_reset_state(deadline, now, read, write) {
        InitQueueResetState::Parse => 0,
        InitQueueResetState::AwaitProducer => 1,
        InitQueueResetState::TimedOut => 2,
    };
    // SAFETY: `out_state` was checked non-null.
    unsafe { *out_state = state };
    NV_OK
}

/// `DpAuxParams::read()/i2c_read()/i2c_write_mot()`, then `to_bytes()`.
///
/// `command` is the raw AUX command word: `0x9` = AUX read, `0x5` =
/// I2C-over-AUX read with MOT, `0x1` = I2C-over-AUX read.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_aux_read(
    display_id: u32,
    address: u32,
    len: u8,
    command: u32,
    out: NvBuf,
    out_written: *mut u64,
    out_params: *mut NvGspControlAuxParams,
) -> i32 {
    if out_written.is_null() || out_params.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's writable output for this call (`nv_buf` contract).
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    // SAFETY: `out_params` is non-null and writable; its header is checked
    // before the struct is overwritten.
    let out_params = unsafe { &mut *out_params };
    if !output_fits(&out_params.hdr, size_of::<NvGspControlAuxParams>()) {
        return NV_ERR_ABI;
    }
    let command = match command {
        0x9 => AuxCommand::AuxRead,
        0x5 => AuxCommand::I2cReadMot,
        0x1 => AuxCommand::I2cRead,
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    let params = match DpAuxParams::read_with(command, display_id, address, len) {
        Ok(params) => params,
        Err(error) => return error_status(&error, false),
    };
    let bytes = params.to_bytes();
    if out.len() < bytes.len() {
        // SAFETY: `out_written` was checked non-null.
        unsafe { *out_written = bytes.len() as u64 };
        return NV_ERR_NO_SPACE;
    }
    out[..bytes.len()].copy_from_slice(&bytes);
    // SAFETY: `out_written` was checked non-null.
    unsafe { *out_written = bytes.len() as u64 };
    *out_params = NvGspControlAuxParams {
        hdr: hdr_for::<NvGspControlAuxParams>(NV_CRATE_GSP_CONTROL),
        display_id: params.display_id,
        command: params.command.raw(),
        address: params.address,
        size: params.size,
        data: params.data,
        reserved0: [0; 8],
    };
    NV_OK
}

/// `decode_dp_aux_reply()`: a 96 + 48 byte status-queue record.
///
/// A refused RPC (`Error::Status`) is *decoded*, not reported as a failure:
/// `out->status` carries the first non-zero RM status word and the call
/// returns `NV_OK`, matching the header's `status` field.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_aux_reply_decode(
    record: NvCbuf,
    out: *mut NvGspControlAuxReply,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only record for this call.
    let record = match unsafe { cbuf(record) } {
        Ok(record) => record,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_control_aux_reply`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspControlAuxReply>()) {
        return NV_ERR_ABI;
    }
    match decode_dp_aux_reply(record) {
        Ok(reply) => {
            *out = NvGspControlAuxReply {
                hdr: hdr_for::<NvGspControlAuxReply>(NV_CRATE_GSP_CONTROL),
                status: 0,
                bytes_done: reply.bytes_done().unwrap_or(0),
                reply: reply.reply_code().unwrap_or(0),
                data: reply.data(),
                reserved0: [0; 4],
            };
            NV_OK
        }
        Err(Error::Status(status)) => {
            *out = NvGspControlAuxReply {
                hdr: hdr_for::<NvGspControlAuxReply>(NV_CRATE_GSP_CONTROL),
                status: status.first(),
                bytes_done: 0,
                reply: 0,
                data: [0; 16],
                reserved0: [0; 4],
            };
            NV_OK
        }
        Err(error) => error_status(&error, true),
    }
}

/// `diagnostic_request_615()`: 1 admitted, 0 refused.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_control_diagnostic_request(
    function: u32,
    payload: NvCbuf,
    classes: NvCbuf,
) -> i32 {
    // SAFETY: both buffers are the caller's read-only inputs for this call.
    let (payload, classes) = match unsafe { (cbuf(payload), cbuf(classes)) } {
        (Ok(payload), Ok(classes)) => (payload, classes),
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    if diagnostic::diagnostic_request_615(function, payload, classes) {
        1
    } else {
        0
    }
}
