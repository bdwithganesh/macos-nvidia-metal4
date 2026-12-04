//! Wire constants and little-endian structures from the pinned 615.78.08 ABI.
//!
//! Every constant is copied from the C++ source of truth:
//!
//! * `NVGspCore/NVGspControlAbi615.hpp:25-36`
//! * `NVGspCore/NVGspInitAbi.hpp:5-37,65-84`
//! * `NVGspCore/NVGspLifecycle615.hpp:49-53`
//! * `NVGspCore/NVGspGmcInit.hpp:28-39`
//!
//! All multi-byte fields are little-endian on the wire; the C++ uses
//! `__builtin_memcpy` of native structures, and the pinned target is x86_64 /
//! arm64 (both little-endian).

pub use crate::error::Error;

// ---------------------------------------------------------------------------
// Handles (NVGspLifecycle615.hpp:49-53, NVGspControl.cpp:2085-2086)
// ---------------------------------------------------------------------------

/// Root client handle (`kLifecycleClient615`).
pub const LIFECYCLE_CLIENT_615: u32 = 0xc0d0_0001;
/// Device handle (`kLifecycleDevice615`).
pub const LIFECYCLE_DEVICE_615: u32 = 0xc0d0_0080;
/// Subdevice handle (`kLifecycleSubdevice615`).
pub const LIFECYCLE_SUBDEVICE_615: u32 = 0xc0d0_2080;
/// VAS handle (`kLifecycleVaspace615`).
pub const LIFECYCLE_VASPACE_615: u32 = 0xc0d0_90f1;
/// Memory object handle (`kLifecycleMemory615`).
pub const LIFECYCLE_MEMORY_615: u32 = 0xc0d0_0041;
/// Display common object (class 0x73), allocated at `NVGspIsolation615.inc:1670`.
pub const DISPLAY_COMMON_615: u32 = 0xc0d0_0073;
/// Default DP display id used when probing has not run (`NVGspControl.hpp:452`).
pub const DISPLAY_DP_DEFAULT_615: u32 = 0x200;
/// Display-common class used for allocation.
pub const DISPLAY_COMMON_CLASS_615: u32 = 0x73;
/// Diagnostically kickable handle (`NVGspDiagnostic615.hpp:12`).
pub const DIAGNOSTIC_KICK_HANDLE_615: u32 = 0xc0d0_0056;
/// Mask shared by every diagnostic handle (`NVGspDiagnostic615.hpp:11`).
pub const DIAGNOSTIC_HANDLE_MASK_615: u32 = 0xfff0_0000;
/// Prefix shared by every diagnostic handle.
pub const DIAGNOSTIC_HANDLE_PREFIX_615: u32 = 0xc0d0_0000;

// ---------------------------------------------------------------------------
// Control / RPC record geometry
// ---------------------------------------------------------------------------

/// `sizeof(ControlHeader615)` (`NVGspControlAbi615.hpp:30`).
pub const CONTROL_HEADER_BYTES: usize = 40;
/// `sizeof(RpcMessageHeader)` (`NVGspInitAbi.hpp:116`).
pub const RPC_HEADER_BYTES: usize = 32;
/// `sizeof(GspQueueElementHeader)` (`NVGspInitAbi.hpp:115`).
pub const QUEUE_ELEMENT_HEADER_BYTES: usize = 24;
/// Offset of the control header inside a status queue record
/// (`kControl615RecordOffset = 24 + 32`).
pub const RECORD_TO_CONTROL_OFFSET: usize = QUEUE_ELEMENT_HEADER_BYTES + RPC_HEADER_BYTES;
/// A control reply is `96 + params` bytes (`NVGspSmRate615.hpp:23-24`).
pub const CONTROL_REPLY_OVERHEAD: usize = RECORD_TO_CONTROL_OFFSET + CONTROL_HEADER_BYTES;
/// `headerVersion` of every RPC message (`NVGspInit.hpp:314`).
pub const RPC_HEADER_VERSION: u32 = 0x0300_0000;
/// `signature` of every RPC message (`NVGspInit.hpp:315`).
pub const RPC_SIGNATURE: u32 = 0x4350_5256;
/// RM control RPC function (`NVGspControl.cpp:2095`).
pub const RPC_FUNCTION_CONTROL: u32 = 76;
/// RM free RPC function (`NVGspDiagnostic615.hpp:49`).
pub const RPC_FUNCTION_FREE: u32 = 10;
/// RM allocate RPC function (`NVGspDiagnostic615.hpp:38`).
pub const RPC_FUNCTION_ALLOC: u32 = 103;
/// Largest control payload accepted by `userRpcImpl` (`NVGspControl.cpp:2703`).
pub const USER_RPC_MAX_PAYLOAD: usize = 3900;

// ---------------------------------------------------------------------------
// msgq v2 geometry (NVGspInitAbi.hpp:5-36, NVGspInit.hpp:46-57)
// ---------------------------------------------------------------------------

/// Command/status queue size (`kGspQueueBytes`).
pub const GSP_QUEUE_BYTES: u32 = 0x0004_0000;
/// Page table prepended to the shared queues (`kGspQueuePageTableBytes`).
pub const GSP_QUEUE_PAGE_TABLE_BYTES: u32 = 0x1000;
/// Page table entry count (`kGspQueuePages`).
pub const GSP_QUEUE_PAGES: u32 = 129;
/// Page table + command queue + status queue.
pub const GSP_SHARED_BYTES: u32 = GSP_QUEUE_PAGE_TABLE_BYTES + 2 * GSP_QUEUE_BYTES;
/// msgq v2 major version.
pub const MSGQ_VERSION_MAJOR: u16 = 2;
/// msgq v2 minor version.
pub const MSGQ_VERSION_MINOR: u16 = 0;
/// Message (slot) size.
pub const MSGQ_MSG_SIZE: u32 = 4096;
/// Offset of the first slot in each queue.
pub const MSGQ_ENTRY_OFF: u32 = 4096;
/// Slots per queue: `(0x40000 - 0x1000) / 4096 = 63`.
pub const MSGQ_MSG_COUNT: u32 = (GSP_QUEUE_BYTES - MSGQ_ENTRY_OFF) / MSGQ_MSG_SIZE;
/// Largest number of slots one RPC may span (`NVGspInit.hpp:228`).
pub const MSGQ_MAX_ELEMENTS: u32 = 16;
/// GSP message element header size (`kGspElementHdrSize`).
pub const GSP_ELEMENT_HDR_SIZE: u32 = 24;
/// MCTP magic `"MCTP"` as a little-endian word.
pub const MCTP_MAGIC: u32 = 0x4D43_5450;
/// Stale-element magic `"SEEN"`.
pub const MCTP_MAGIC_SEEN: u32 = 0x5345_454E;
/// MCTP header: SOM|EOM|version 1.
pub const MCTP_HEADER: u32 = 0xC000_0001;
/// NVDM type for RM RPC messages.
pub const NVDM_TYPE_RM_RPC: u32 = 0x25;
/// NVDM header used by every queued RM RPC.
pub const NVDM_HEADER: u32 = 0x7E | (0x10DE << 8) | (NVDM_TYPE_RM_RPC << 24);

// ---------------------------------------------------------------------------
// GMCAPI init constants (NVGspGmcInit.hpp:28-39)
// ---------------------------------------------------------------------------

/// GMCAPI init command word.
pub const GMC_INIT_COMMAND: u32 = 0x10001;
/// GMCAPI init sequence.
pub const GMC_INIT_SEQUENCE: u64 = 0x474d_4300_0000_0001;
/// Response bit ORed into the GMCAPI command.
pub const GMC_RESPONSE_FLAG: u32 = 0x0100_0000;
/// NVDM header of GMCAPI packets.
pub const GMC_NVDM_HEADER: u32 = 0x7E | (0x10de << 8) | (0x26u32 << 24);
/// Maximum GMCAPI response size.
pub const GMC_INIT_MAX_RESPONSE: u32 = 48 * 1024;

// ---------------------------------------------------------------------------
// Little-endian helpers
// ---------------------------------------------------------------------------

pub(crate) fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, Error> {
    let end = offset.checked_add(4).ok_or(Error::ShortBuffer {
        need: usize::MAX,
        got: bytes.len(),
    })?;
    let slice = bytes.get(offset..end).ok_or(Error::ShortBuffer {
        need: end,
        got: bytes.len(),
    })?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

pub(crate) fn read_u64(bytes: &[u8], offset: usize) -> Result<u64, Error> {
    let end = offset.checked_add(8).ok_or(Error::ShortBuffer {
        need: usize::MAX,
        got: bytes.len(),
    })?;
    let slice = bytes.get(offset..end).ok_or(Error::ShortBuffer {
        need: end,
        got: bytes.len(),
    })?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

pub(crate) fn write_u32(bytes: &mut [u8], offset: usize, value: u32) -> Result<(), Error> {
    let end = offset.checked_add(4).ok_or(Error::ShortBuffer {
        need: usize::MAX,
        got: bytes.len(),
    })?;
    let got = bytes.len();
    let slice = bytes
        .get_mut(offset..end)
        .ok_or(Error::ShortBuffer { need: end, got })?;
    slice.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

pub(crate) fn write_u64(bytes: &mut [u8], offset: usize, value: u64) -> Result<(), Error> {
    let end = offset.checked_add(8).ok_or(Error::ShortBuffer {
        need: usize::MAX,
        got: bytes.len(),
    })?;
    let got = bytes.len();
    let slice = bytes
        .get_mut(offset..end)
        .ok_or(Error::ShortBuffer { need: end, got })?;
    slice.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

// ---------------------------------------------------------------------------
// ControlHeader615 (NVGspControlAbi615.hpp:25-32)
// ---------------------------------------------------------------------------

/// The 40-byte 615 control header.
///
/// Field order and offsets are asserted by
/// `static_assert(sizeof(ControlHeader615) == 40)` and
/// `static_assert(offsetof(ControlHeader615, reserved) == 32)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ControlHeader615 {
    /// Client handle.
    pub client: u32,
    /// Object handle.
    pub object: u32,
    /// RM control command.
    pub command: u32,
    /// RM status (reply only).
    pub status: u32,
    /// Size of the params block that follows.
    pub params_bytes: u32,
    /// RPC flags (reply only).
    pub rpc_flags: u32,
    /// Control flags.
    pub control_flags: u32,
    /// Access rights.
    pub access_right: u32,
    /// Reserved; must be zero.
    pub reserved: u64,
}

impl ControlHeader615 {
    /// Size of the on-wire structure.
    pub const BYTES: usize = CONTROL_HEADER_BYTES;

    /// Builds a request header with every reply-only/reserved field zero.
    #[must_use]
    pub const fn request(client: u32, object: u32, command: u32, params_bytes: u32) -> Self {
        Self {
            client,
            object,
            command,
            status: 0,
            params_bytes,
            rpc_flags: 0,
            control_flags: 0,
            access_right: 0,
            reserved: 0,
        }
    }

    /// Writes the structure into `out` at offset 0.
    pub fn write_into(&self, out: &mut [u8]) -> Result<(), Error> {
        if out.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: out.len(),
            });
        }
        write_u32(out, 0, self.client)?;
        write_u32(out, 4, self.object)?;
        write_u32(out, 8, self.command)?;
        write_u32(out, 12, self.status)?;
        write_u32(out, 16, self.params_bytes)?;
        write_u32(out, 20, self.rpc_flags)?;
        write_u32(out, 24, self.control_flags)?;
        write_u32(out, 28, self.access_right)?;
        write_u64(out, 32, self.reserved)
    }

    /// Parses a 40-byte structure. Reserved bits are not rejected here; the
    /// reply decoder applies the ABI rule.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: bytes.len(),
            });
        }
        Ok(Self {
            client: read_u32(bytes, 0)?,
            object: read_u32(bytes, 4)?,
            command: read_u32(bytes, 8)?,
            status: read_u32(bytes, 12)?,
            params_bytes: read_u32(bytes, 16)?,
            rpc_flags: read_u32(bytes, 20)?,
            control_flags: read_u32(bytes, 24)?,
            access_right: read_u32(bytes, 28)?,
            reserved: read_u64(bytes, 32)?,
        })
    }
}

// ---------------------------------------------------------------------------
// RpcMessageHeader (NVGspInitAbi.hpp:81-84)
// ---------------------------------------------------------------------------

/// 32-byte RPC message header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RpcMessageHeader {
    /// `0x03000000`.
    pub header_version: u32,
    /// `0x43505256`.
    pub signature: u32,
    /// Total RPC bytes including this header.
    pub length: u32,
    /// RM RPC function.
    pub function: u32,
    /// RM result.
    pub result: u32,
    /// RM private result.
    pub private_result: u32,
    /// RPC sequence (0 = unspecified).
    pub sequence: u32,
    /// Spare, zero.
    pub spare: u32,
}

impl RpcMessageHeader {
    /// Size of the on-wire structure.
    pub const BYTES: usize = RPC_HEADER_BYTES;

    /// Writes the structure into `out` at offset 0.
    pub fn write_into(&self, out: &mut [u8]) -> Result<(), Error> {
        if out.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: out.len(),
            });
        }
        write_u32(out, 0, self.header_version)?;
        write_u32(out, 4, self.signature)?;
        write_u32(out, 8, self.length)?;
        write_u32(out, 12, self.function)?;
        write_u32(out, 16, self.result)?;
        write_u32(out, 20, self.private_result)?;
        write_u32(out, 24, self.sequence)?;
        write_u32(out, 28, self.spare)
    }

    /// Parses a 32-byte structure.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: bytes.len(),
            });
        }
        Ok(Self {
            header_version: read_u32(bytes, 0)?,
            signature: read_u32(bytes, 4)?,
            length: read_u32(bytes, 8)?,
            function: read_u32(bytes, 12)?,
            result: read_u32(bytes, 16)?,
            private_result: read_u32(bytes, 20)?,
            sequence: read_u32(bytes, 24)?,
            spare: read_u32(bytes, 28)?,
        })
    }
}

// ---------------------------------------------------------------------------
// GspQueueElementHeader (NVGspInitAbi.hpp:73-80)
// ---------------------------------------------------------------------------

/// 24-byte GSP message-queue element header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GspQueueElementHeader {
    /// `"MCTP"`.
    pub mctp_magic: u32,
    /// MCTP payload bytes (element header + RPC).
    pub mctp_payload_size: u32,
    /// `SOM|EOM|version 1`.
    pub mctp_header: u32,
    /// NVDM header.
    pub nvdm_header: u32,
    /// NVDM payload bytes (the RPC message).
    pub nvdm_payload_size: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

impl GspQueueElementHeader {
    /// Size of the on-wire structure.
    pub const BYTES: usize = QUEUE_ELEMENT_HEADER_BYTES;

    /// Writes the structure into `out` at offset 0.
    pub fn write_into(&self, out: &mut [u8]) -> Result<(), Error> {
        if out.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: out.len(),
            });
        }
        write_u32(out, 0, self.mctp_magic)?;
        write_u32(out, 4, self.mctp_payload_size)?;
        write_u32(out, 8, self.mctp_header)?;
        write_u32(out, 12, self.nvdm_header)?;
        write_u32(out, 16, self.nvdm_payload_size)?;
        write_u32(out, 20, self.reserved)
    }

    /// Parses a 24-byte structure.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: bytes.len(),
            });
        }
        Ok(Self {
            mctp_magic: read_u32(bytes, 0)?,
            mctp_payload_size: read_u32(bytes, 4)?,
            mctp_header: read_u32(bytes, 8)?,
            nvdm_header: read_u32(bytes, 12)?,
            nvdm_payload_size: read_u32(bytes, 16)?,
            reserved: read_u32(bytes, 20)?,
        })
    }
}

// ---------------------------------------------------------------------------
// Diagnostic handle predicates (NVGspDiagnostic615.hpp:11-22)
// ---------------------------------------------------------------------------

/// `diagnosticHandle615`: handle space `0xc0d0xxxx`.
#[must_use]
pub const fn diagnostic_handle_615(handle: u32) -> bool {
    (handle & DIAGNOSTIC_HANDLE_MASK_615) == DIAGNOSTIC_HANDLE_PREFIX_615
}

/// `diagnosticKickHandle615`.
#[must_use]
pub const fn diagnostic_kick_handle_615(handle: u32) -> bool {
    handle == DIAGNOSTIC_KICK_HANDLE_615
}

/// `diagnosticBaseline615`: the five lifecycle handles are not diagnostic
/// free/alloc targets.
#[must_use]
pub const fn diagnostic_baseline_615(handle: u32) -> bool {
    handle == LIFECYCLE_CLIENT_615
        || handle == LIFECYCLE_DEVICE_615
        || handle == LIFECYCLE_SUBDEVICE_615
        || handle == LIFECYCLE_VASPACE_615
        || handle == LIFECYCLE_MEMORY_615
}

/// `rpcReplyCompleted615` (`NVGspDiagnostic615.hpp:5-7`).
#[must_use]
pub const fn rpc_reply_completed_615(
    outstanding: bool,
    reply_bytes: u32,
    sent_generation: u32,
    current_generation: u32,
) -> bool {
    !outstanding && reply_bytes >= 56 && sent_generation == current_generation
}

/// `rpcLateMatch615` (`NVGspDiagnostic615.hpp:13-18`).
#[must_use]
pub const fn rpc_late_match_615(
    pending: bool,
    function: u32,
    sequence: u32,
    expected_function: u32,
    expected_sequence: u32,
    generation: u32,
    current_generation: u32,
) -> bool {
    pending
        && sequence != 0
        && expected_sequence != 0
        && function == expected_function
        && sequence == expected_sequence
        && generation == current_generation
}
