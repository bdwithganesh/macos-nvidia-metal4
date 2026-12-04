//! msgq v2 framing: command/status queue geometry, slot planning and RPC
//! records.
//!
//! Ported from `NVGspCore/NVGspInitAbi.hpp:20-84` and
//! `NVGspCore/NVGspInit.hpp:41-75, 158-254, 294-326`, plus the linked-status
//! check in `NVGspControl/NVGspControl.cpp:7958-7989`.
//!
//! Wrap rules:
//!
//! * Producer and consumer indices are monotonic `u32` counters; the slot is
//!   `index % 63`. Since 63 does not divide `2^32`, a counter wrap changes the
//!   slot mapping. The C++ never lets the counter wrap in practice and neither
//!   should a caller: `enqueue` rejects `used >= 63`, which bounds the
//!   producer/consumer distance to less than one ring.
//! * One slot must stay free: `elements > 63 - used - 1` is refused.
//! * The hardware head/tail registers hold `index % 63`
//!   (`NVGspInit.hpp:187-189`); `publish_status_read` converts an absolute
//!   read pointer to the monotonic counter with a modulo-63 delta.

use alloc::vec;
use alloc::vec::Vec;

use crate::abi::{
    Error, GSP_ELEMENT_HDR_SIZE, GSP_QUEUE_BYTES, GspQueueElementHeader, MCTP_HEADER, MCTP_MAGIC,
    MSGQ_ENTRY_OFF, MSGQ_MAX_ELEMENTS, MSGQ_MSG_COUNT, MSGQ_MSG_SIZE, MSGQ_VERSION_MAJOR,
    MSGQ_VERSION_MINOR, NVDM_HEADER, QUEUE_ELEMENT_HEADER_BYTES, RPC_FUNCTION_CONTROL,
    RPC_HEADER_BYTES, RPC_HEADER_VERSION, RPC_SIGNATURE, RpcMessageHeader, read_u32, write_u32,
};

/// The 32-byte msgq v2 queue header (`MsgqTxHeaderV2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MsgqV2Header {
    /// Major version (2).
    pub version_major: u16,
    /// Minor version (0).
    pub version_minor: u16,
    /// Queue bytes (0x40000).
    pub size: u32,
    /// Slot size (4096).
    pub msg_size: u32,
    /// Slot count (63).
    pub msg_count: u32,
    /// First slot offset (4096).
    pub entry_off: u32,
    /// Reserved words, zero.
    pub reserved: [u32; 3],
}

impl MsgqV2Header {
    /// Size of the on-wire structure.
    pub const BYTES: usize = 32;

    /// The exact header the driver publishes (`NVGspInit.hpp:50-57`).
    #[must_use]
    pub const fn production() -> Self {
        Self {
            version_major: MSGQ_VERSION_MAJOR,
            version_minor: MSGQ_VERSION_MINOR,
            size: GSP_QUEUE_BYTES,
            msg_size: MSGQ_MSG_SIZE,
            msg_count: MSGQ_MSG_COUNT,
            entry_off: MSGQ_ENTRY_OFF,
            reserved: [0; 3],
        }
    }

    /// True when every field matches the pinned geometry. Used by
    /// `snapshotStatus` to decide whether the GSP published its status queue
    /// header yet (`NVGspInit.hpp:176-185`).
    #[must_use]
    pub const fn is_published(&self) -> bool {
        self.version_major == MSGQ_VERSION_MAJOR
            && self.version_minor == MSGQ_VERSION_MINOR
            && self.size == GSP_QUEUE_BYTES
            && self.msg_size == MSGQ_MSG_SIZE
            && self.msg_count == MSGQ_MSG_COUNT
            && self.entry_off == MSGQ_ENTRY_OFF
    }

    /// Writes the structure into `out`.
    pub fn write_into(&self, out: &mut [u8]) -> Result<(), Error> {
        if out.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: out.len(),
            });
        }
        // versionMajor/versionMinor are adjacent 16-bit fields.
        let version = (u32::from(self.version_minor) << 16) | u32::from(self.version_major);
        write_u32(out, 0, version)?;
        write_u32(out, 4, self.size)?;
        write_u32(out, 8, self.msg_size)?;
        write_u32(out, 12, self.msg_count)?;
        write_u32(out, 16, self.entry_off)?;
        for (i, word) in self.reserved.iter().enumerate() {
            write_u32(out, 20 + i * 4, *word)?;
        }
        Ok(())
    }

    /// Parses a 32-byte structure.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: bytes.len(),
            });
        }
        let version = read_u32(bytes, 0)?;
        Ok(Self {
            version_major: (version & 0xffff) as u16,
            version_minor: (version >> 16) as u16,
            size: read_u32(bytes, 4)?,
            msg_size: read_u32(bytes, 8)?,
            msg_count: read_u32(bytes, 12)?,
            entry_off: read_u32(bytes, 16)?,
            reserved: [
                read_u32(bytes, 20)?,
                read_u32(bytes, 24)?,
                read_u32(bytes, 28)?,
            ],
        })
    }
}

/// Driver-side compatibility view of the status queue
/// (`MsgqTxHeader`, `NVGspInitAbi.hpp:72`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StatusHeaderView {
    /// Always 0 in the 615 compatibility view.
    pub version: u32,
    /// Queue bytes.
    pub size: u32,
    /// Slot size.
    pub msg_size: u32,
    /// Slot count.
    pub msg_count: u32,
    /// Producer index (`rx head % msgCount`).
    pub write_ptr: u32,
    /// Always 0 in the 615 compatibility view.
    pub flags: u32,
    /// `sizeof(MsgqTxHeader)` = 32.
    pub rx_hdr_off: u32,
    /// First slot offset.
    pub entry_off: u32,
    /// Consumer index (`statusReadPtr % msgCount`).
    pub read_ptr: u32,
}

impl StatusHeaderView {
    /// `entryOff` value used by the 615 view.
    pub const RX_HDR_OFF: u32 = 32;

    /// Builds the view from the published v2 header and absolute indices
    /// (`NVGspInit.hpp:169-189`).
    #[must_use]
    pub fn from_v2(v2: &MsgqV2Header, rx_head: u32, status_read_ptr: u32) -> Self {
        Self {
            version: 0,
            size: v2.size,
            msg_size: MSGQ_MSG_SIZE,
            msg_count: MSGQ_MSG_COUNT,
            write_ptr: rx_head % MSGQ_MSG_COUNT,
            flags: 0,
            rx_hdr_off: Self::RX_HDR_OFF,
            entry_off: MSGQ_ENTRY_OFF,
            read_ptr: status_read_ptr % MSGQ_MSG_COUNT,
        }
    }

    /// The `linked` predicate from `pollStatusLocked`
    /// (`NVGspControl.cpp:7972-7976`).
    #[must_use]
    pub const fn is_linked(&self) -> bool {
        self.version == 0
            && self.size == GSP_QUEUE_BYTES
            && self.msg_size == MSGQ_MSG_SIZE
            && self.msg_count == MSGQ_MSG_COUNT
            && self.rx_hdr_off >= 32
            && self.entry_off == MSGQ_ENTRY_OFF
            && self.read_ptr < MSGQ_MSG_COUNT
            && self.write_ptr < MSGQ_MSG_COUNT
    }
}

/// Number of 4096-byte slots a `record_bytes` RPC needs.
///
/// `record_bytes` includes the 24-byte element header, the 32-byte RPC header
/// and the payload (`NVGspInit.hpp:225-229`).
pub fn elements_for(record_bytes: usize) -> Result<u32, Error> {
    if record_bytes == 0 {
        return Err(Error::Invalid("empty RPC record"));
    }
    let bytes = u32::try_from(record_bytes).map_err(|_| Error::Invalid("record too large"))?;
    let elements = bytes.div_ceil(MSGQ_MSG_SIZE);
    if elements == 0 || elements > MSGQ_MAX_ELEMENTS {
        return Err(Error::Invalid("RPC record spans more than 16 slots"));
    }
    Ok(elements)
}

/// A committed enqueue plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnqueuePlan {
    /// Monotonic producer index before the record.
    pub write_before: u32,
    /// First slot (`write_before % 63`).
    pub first_slot: u32,
    /// Slots used.
    pub elements: u32,
    /// Monotonic producer index after the record.
    pub write_after: u32,
}

impl EnqueuePlan {
    /// Slot of element `i`.
    #[must_use]
    pub fn slot(&self, i: u32) -> u32 {
        (self.first_slot + i) % MSGQ_MSG_COUNT
    }
}

/// Plans one enqueue against a consumer tail.
///
/// This is the admission rule of `enqueueRpc`
/// (`NVGspInit.hpp:230-233`):
///
/// ```text
/// used = writePtr - tail
/// if (used >= 63 || elements > 63 - used - 1) refuse
/// ```
pub fn plan_enqueue(write: u32, tail: u32, record_bytes: usize) -> Result<EnqueuePlan, Error> {
    let elements = elements_for(record_bytes)?;
    let used = write.wrapping_sub(tail);
    if used >= MSGQ_MSG_COUNT || elements > MSGQ_MSG_COUNT - used - 1 {
        return Err(Error::QueueFull { used, elements });
    }
    Ok(EnqueuePlan {
        write_before: write,
        first_slot: write % MSGQ_MSG_COUNT,
        elements,
        write_after: write.wrapping_add(elements),
    })
}

/// Ported `txWritePtr_` state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandQueue {
    write: u32,
    initial: u32,
}

impl CommandQueue {
    /// Creates a producer at `initial_elements` (the pre-queued init request).
    #[must_use]
    pub const fn new(initial_elements: u32) -> Self {
        Self {
            write: initial_elements,
            initial: initial_elements,
        }
    }

    /// Current monotonic producer index (`txSequence`).
    #[must_use]
    pub const fn write_ptr(&self) -> u32 {
        self.write
    }

    /// Producer index restored by `restoreQueues` (`NVGspInit.hpp:201-207`).
    #[must_use]
    pub const fn initial(&self) -> u32 {
        self.initial
    }

    /// Restores the post-stage pointer (`restoreQueues`).
    pub fn restore(&mut self) {
        self.write = self.initial;
    }

    /// Plans one record against the current hardware tail.
    pub fn plan(&self, tx_tail: u32, record_bytes: usize) -> Result<EnqueuePlan, Error> {
        plan_enqueue(self.write, tx_tail, record_bytes)
    }

    /// Advances the producer after the record was copied.
    pub fn commit(&mut self, plan: EnqueuePlan) {
        self.write = plan.write_after;
    }
}

/// Writes a record into the command queue area (page table excluded).
///
/// `queue` must be `GSP_QUEUE_BYTES` long and starts at the msgq v2 header;
/// slots are at `MSGQ_ENTRY_OFF + slot * MSGQ_MSG_SIZE`, exactly like
/// `NVGspInit.hpp:242-246`.
pub fn write_record(queue: &mut [u8], plan: EnqueuePlan, record: &[u8]) -> Result<(), Error> {
    let expected = plan.elements as usize * MSGQ_MSG_SIZE as usize;
    if record.len() != expected {
        return Err(Error::LengthMismatch {
            expected,
            got: record.len(),
        });
    }
    if queue.len() < GSP_QUEUE_BYTES as usize {
        return Err(Error::ShortBuffer {
            need: GSP_QUEUE_BYTES as usize,
            got: queue.len(),
        });
    }
    for i in 0..plan.elements {
        let slot = plan.slot(i) as usize;
        let src = i as usize * MSGQ_MSG_SIZE as usize;
        let dst = MSGQ_ENTRY_OFF as usize + slot * MSGQ_MSG_SIZE as usize;
        queue[dst..dst + MSGQ_MSG_SIZE as usize]
            .copy_from_slice(&record[src..src + MSGQ_MSG_SIZE as usize]);
    }
    Ok(())
}

/// Byte offset of a status slot inside the shared queue block.
#[must_use]
pub const fn status_entry_offset(slot: u32) -> usize {
    (crate::abi::GSP_QUEUE_PAGE_TABLE_BYTES + GSP_QUEUE_BYTES + MSGQ_ENTRY_OFF) as usize
        + slot as usize * MSGQ_MSG_SIZE as usize
}

/// Converts an absolute consumer index into the monotonic counter and
/// publishes it (`NVGspInit.hpp:209-217`).
///
/// Returns `(delta, new_counter)`; a zero delta is a no-op.
pub fn publish_status_read(current: u32, requested: u32) -> Result<(u32, u32), Error> {
    if requested >= MSGQ_MSG_COUNT {
        return Err(Error::Invalid("status read pointer outside the ring"));
    }
    let current_slot = current % MSGQ_MSG_COUNT;
    let delta = (requested + MSGQ_MSG_COUNT - current_slot) % MSGQ_MSG_COUNT;
    if delta == 0 {
        Ok((0, current))
    } else {
        Ok((delta, current.wrapping_add(delta)))
    }
}

/// RPC sequence generator (`NVGspControl.cpp:2742`):
/// `0x80000000 | (++counter & 0x7fffffff)`.
///
/// The generated sequence is never zero, which `rpcLateMatch615` requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RpcSequencer {
    counter: u32,
}

impl RpcSequencer {
    /// Creates a sequencer whose first value is `0x80000001`.
    #[must_use]
    pub const fn new() -> Self {
        Self { counter: 0 }
    }

    /// Returns the next sequence.
    pub fn next_sequence(&mut self) -> u32 {
        self.counter = self.counter.wrapping_add(1) & 0x7fff_ffff;
        0x8000_0000 | self.counter
    }

    /// Current counter (without the tag bit).
    #[must_use]
    pub const fn counter(&self) -> u32 {
        self.counter
    }

    /// Test/shim helper: resume from a counter value.
    pub fn set_counter(&mut self, counter: u32) {
        self.counter = counter & 0x7fff_ffff;
    }
}

/// Builds one multi-slot RPC record: element header, RPC header, payload, then
/// zero padding to the slot boundary.
///
/// Field values are those of `queueRpc` (`NVGspInit.hpp:294-326`).
pub fn build_rpc_record(function: u32, payload: &[u8], sequence: u32) -> Result<Vec<u8>, Error> {
    let payload_bytes =
        u32::try_from(payload.len()).map_err(|_| Error::Invalid("payload too large"))?;
    if payload_bytes > u32::MAX - RPC_HEADER_BYTES as u32 - QUEUE_ELEMENT_HEADER_BYTES as u32 {
        return Err(Error::ParamsTooLarge {
            max: (u32::MAX as usize) - RPC_HEADER_BYTES - QUEUE_ELEMENT_HEADER_BYTES,
            got: payload.len(),
        });
    }
    let rpc_bytes = RPC_HEADER_BYTES as u32 + payload_bytes;
    let element_bytes = QUEUE_ELEMENT_HEADER_BYTES as u32 + rpc_bytes;
    let elements = elements_for(element_bytes as usize)?;
    let mut out = vec![0u8; elements as usize * MSGQ_MSG_SIZE as usize];

    let element = GspQueueElementHeader {
        mctp_magic: MCTP_MAGIC,
        mctp_payload_size: element_bytes,
        mctp_header: MCTP_HEADER,
        nvdm_header: NVDM_HEADER,
        nvdm_payload_size: rpc_bytes,
        reserved: 0,
    };
    element.write_into(&mut out[..QUEUE_ELEMENT_HEADER_BYTES])?;

    let rpc = RpcMessageHeader {
        header_version: RPC_HEADER_VERSION,
        signature: RPC_SIGNATURE,
        length: rpc_bytes,
        function,
        result: 0xffff_ffff,
        private_result: 0xffff_ffff,
        sequence,
        spare: 0,
    };
    rpc.write_into(
        &mut out[QUEUE_ELEMENT_HEADER_BYTES..QUEUE_ELEMENT_HEADER_BYTES + RPC_HEADER_BYTES],
    )?;
    let payload_start = QUEUE_ELEMENT_HEADER_BYTES + RPC_HEADER_BYTES;
    out[payload_start..payload_start + payload.len()].copy_from_slice(payload);
    Ok(out)
}

/// Builds a control RPC record for `function = 76` from a control payload.
pub fn build_control_record(control: &[u8], sequence: u32) -> Result<Vec<u8>, Error> {
    build_rpc_record(RPC_FUNCTION_CONTROL, control, sequence)
}

/// Parses the element header of a status slot.
pub fn parse_element(bytes: &[u8]) -> Result<GspQueueElementHeader, Error> {
    let header = GspQueueElementHeader::parse(bytes)?;
    if header.mctp_magic != MCTP_MAGIC {
        return Err(Error::BadMagic {
            field: "element.mctpMagic",
            expected: MCTP_MAGIC,
            got: header.mctp_magic,
        });
    }
    if header.mctp_header != MCTP_HEADER {
        return Err(Error::BadMagic {
            field: "element.mctpHeader",
            expected: MCTP_HEADER,
            got: header.mctp_header,
        });
    }
    Ok(header)
}

/// Size of the element header as a `usize`.
pub const ELEMENT_HEADER_BYTES: usize = GSP_ELEMENT_HDR_SIZE as usize;
