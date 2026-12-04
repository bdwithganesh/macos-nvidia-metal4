//! GSP init arguments, shared log regions and the init-queue reset window.
//!
//! Ported from `NVGspCore/NVGspInitAbi.hpp` and `NVGspCore/NVGspInit.hpp`
//! (staging only; the DMA allocation and doorbell callbacks stay a shim), plus
//! `NVGspCore/NVGspInitQueueReset.hpp`.

use crate::abi::{
    Error, GSP_ELEMENT_HDR_SIZE, GSP_QUEUE_BYTES, GSP_QUEUE_PAGE_TABLE_BYTES, GSP_QUEUE_PAGES,
    GSP_SHARED_BYTES, MSGQ_ENTRY_OFF, MSGQ_MSG_COUNT, MSGQ_MSG_SIZE, write_u32, write_u64,
};
use alloc::vec;
use alloc::vec::Vec;

/// `kGspRmStateMonitorBytes`.
pub const RM_STATE_MONITOR_BYTES: u32 = 4096;
/// `kGspLogCount`.
pub const GSP_LOG_COUNT: usize = 8;
/// A GSP log region (`GspLogSpec`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GspLogSpec {
    /// Region id, packed by [`init_arg_id`].
    pub id: &'static str,
    /// Region bytes.
    pub bytes: u32,
}

/// The eight kept log regions (`NVGspInitAbi.hpp:12-18`). LOGINIT stays first.
pub const GSP_LOGS: [GspLogSpec; GSP_LOG_COUNT] = [
    GspLogSpec {
        id: "LOGINIT",
        bytes: 0x10000,
    },
    GspLogSpec {
        id: "LOGINTR",
        bytes: 0x10000,
    },
    GspLogSpec {
        id: "LOGRM",
        bytes: 0x10000,
    },
    GspLogSpec {
        id: "LOGMNOC",
        bytes: 0x10000,
    },
    GspLogSpec {
        id: "LOGKRNL",
        bytes: 0x10000,
    },
    GspLogSpec {
        id: "LOGDBG",
        bytes: 0x10000,
    },
    GspLogSpec {
        id: "LOGROOT",
        bytes: 0x1000,
    },
    GspLogSpec {
        id: "LOGRMON",
        bytes: 0x1000,
    },
];

/// `initArgId`: up to eight name bytes, big-endian into a `u64`
/// (`NVGspInitAbi.hpp:144`).
#[must_use]
pub fn init_arg_id(name: &str) -> u64 {
    let mut id = 0u64;
    for &byte in name.as_bytes().iter().take(8) {
        if byte == 0 {
            break;
        }
        id = (id << 8) | u64::from(byte);
    }
    id
}

/// `MessageQueueInitArguments` (64 bytes, `NVGspInitAbi.hpp:38-47`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MessageQueueInitArguments {
    /// Flags.
    pub flags: u64,
    /// Physical address of the shared block.
    pub shared_mem_phys_addr: u64,
    /// Command queue offset.
    pub cmd_queue_offset: u64,
    /// Status queue offset.
    pub stat_queue_offset: u64,
    /// Element header size.
    pub queue_element_hdr_size: u32,
    /// Minimum element size.
    pub queue_element_size_min: u32,
    /// Maximum element size.
    pub queue_element_size_max: u32,
    /// Queue header alignment.
    pub queue_header_align: u32,
    /// Element alignment.
    pub queue_element_align: u32,
    /// Page table entry count.
    pub page_table_entry_count: u32,
    /// Reserved, zero.
    pub reserved: [u8; 8],
}

impl MessageQueueInitArguments {
    /// Structure size.
    pub const BYTES: usize = 64;

    fn write_into(&self, out: &mut [u8]) -> Result<(), Error> {
        if out.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: out.len(),
            });
        }
        write_u64(out, 0, self.flags)?;
        write_u64(out, 8, self.shared_mem_phys_addr)?;
        write_u64(out, 16, self.cmd_queue_offset)?;
        write_u64(out, 24, self.stat_queue_offset)?;
        write_u32(out, 32, self.queue_element_hdr_size)?;
        write_u32(out, 36, self.queue_element_size_min)?;
        write_u32(out, 40, self.queue_element_size_max)?;
        write_u32(out, 44, self.queue_header_align)?;
        write_u32(out, 48, self.queue_element_align)?;
        write_u32(out, 52, self.page_table_entry_count)?;
        out[56..64].copy_from_slice(&self.reserved);
        Ok(())
    }
}

/// `GspSrInitArguments` (16 bytes, `NVGspInitAbi.hpp:48`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GspSrInitArguments {
    /// Old power level.
    pub old_level: u32,
    /// Flags.
    pub flags: u32,
    /// Reserved, zero.
    pub reserved: [u8; 8],
}

/// A `{pa, size}` pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PaSize {
    /// Physical address.
    pub pa: u64,
    /// Bytes.
    pub size: u64,
}

/// A `{radix3, size}` pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RadixSize {
    /// Radix-3 tree root.
    pub radix3: u64,
    /// Bytes.
    pub size: u64,
}

/// `GspArgumentsCached` (184 bytes, `NVGspInitAbi.hpp:49-63`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GspArguments {
    /// `"GSP "` magic word.
    pub magic: u32,
    /// Structure size (184).
    pub size: u16,
    /// Reserved.
    pub reserved: [u8; 2],
    /// Arguments flags.
    pub flags: u64,
    /// Message queue arguments.
    pub message_queue: MessageQueueInitArguments,
    /// SR arguments.
    pub sr: GspSrInitArguments,
    /// Reserved.
    pub reserved2: [u8; 4],
    /// GPU instance.
    pub gpu_instance: u32,
    /// Profiler buffer.
    pub profiler: PaSize,
    /// Sysmem heap.
    pub sysmem_heap: PaSize,
    /// RM state monitor buffer.
    pub rm_state_monitor: PaSize,
    /// Bindata radix tree.
    pub bindata: RadixSize,
    /// VBIOS override.
    pub vbios_override: PaSize,
}

impl GspArguments {
    /// Structure size.
    pub const BYTES: usize = 184;
    /// `GSP_ARGUMENTS_MAGIC_VALUE` (`' ' << 24 | 'P' << 16 | 'S' << 8 | 'G'`),
    /// i.e. bytes `"GSP "` in memory.
    pub const MAGIC: u32 = 0x2050_5347;
    /// `GSP_ARGUMENTS_FLAG_STACK_IN_DMEM`.
    pub const FLAG_STACK_IN_DMEM: u64 = 0x02;

    /// Writes the 184-byte structure.
    pub fn to_bytes(&self) -> Result<[u8; Self::BYTES], Error> {
        let mut out = [0u8; Self::BYTES];
        write_u32(&mut out, 0, self.magic)?;
        out[4..6].copy_from_slice(&self.size.to_le_bytes());
        out[6..8].copy_from_slice(&self.reserved);
        write_u64(&mut out, 8, self.flags)?;
        self.message_queue.write_into(&mut out[16..80])?;
        write_u32(&mut out, 80, self.sr.old_level)?;
        write_u32(&mut out, 84, self.sr.flags)?;
        out[88..96].copy_from_slice(&self.sr.reserved);
        out[96..100].copy_from_slice(&self.reserved2);
        write_u32(&mut out, 100, self.gpu_instance)?;
        write_u64(&mut out, 104, self.profiler.pa)?;
        write_u64(&mut out, 112, self.profiler.size)?;
        write_u64(&mut out, 120, self.sysmem_heap.pa)?;
        write_u64(&mut out, 128, self.sysmem_heap.size)?;
        write_u64(&mut out, 136, self.rm_state_monitor.pa)?;
        write_u64(&mut out, 144, self.rm_state_monitor.size)?;
        write_u64(&mut out, 152, self.bindata.radix3)?;
        write_u64(&mut out, 160, self.bindata.size)?;
        write_u64(&mut out, 168, self.vbios_override.pa)?;
        write_u64(&mut out, 176, self.vbios_override.size)?;
        Ok(out)
    }
}

/// `buildGspArguments` (`NVGspInitAbi.hpp:119-143`).
#[must_use]
pub fn build_gsp_arguments(
    queue_root_bus: u64,
    bindata_radix: u64,
    bindata_bytes: u64,
    state_monitor_bus: u64,
) -> GspArguments {
    GspArguments {
        magic: GspArguments::MAGIC,
        size: GspArguments::BYTES as u16,
        reserved: [0; 2],
        flags: GspArguments::FLAG_STACK_IN_DMEM,
        message_queue: MessageQueueInitArguments {
            flags: 0,
            shared_mem_phys_addr: queue_root_bus,
            cmd_queue_offset: u64::from(GSP_QUEUE_PAGE_TABLE_BYTES),
            stat_queue_offset: u64::from(GSP_QUEUE_PAGE_TABLE_BYTES + GSP_QUEUE_BYTES),
            queue_element_hdr_size: GSP_ELEMENT_HDR_SIZE,
            queue_element_size_min: MSGQ_MSG_SIZE,
            queue_element_size_max: MSGQ_MSG_SIZE * 16,
            queue_header_align: 4,
            queue_element_align: 12,
            page_table_entry_count: GSP_QUEUE_PAGES,
            reserved: [0; 8],
        },
        sr: GspSrInitArguments::default(),
        reserved2: [0; 4],
        gpu_instance: 0,
        profiler: PaSize::default(),
        sysmem_heap: PaSize::default(),
        rm_state_monitor: PaSize {
            pa: state_monitor_bus,
            size: if state_monitor_bus == 0 {
                0
            } else {
                u64::from(RM_STATE_MONITOR_BYTES)
            },
        },
        bindata: RadixSize {
            radix3: bindata_radix,
            size: bindata_bytes,
        },
        vbios_override: PaSize::default(),
    }
}

/// One `LibosMemoryRegionInitArgument` (32 bytes,
/// `NVGspInitAbi.hpp:64,112`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LibosMemoryRegion {
    /// Region id from [`init_arg_id`].
    pub id8: u64,
    /// Physical address.
    pub pa: u64,
    /// Bytes.
    pub size: u64,
    /// `LIBOS_MEMORY_REGION_CONTIGUOUS` = 1.
    pub kind: u8,
    /// `LIBOS_MEMORY_REGION_LOC_SYSMEM` = 1.
    pub loc: u8,
    /// Padding.
    pub padding: [u8; 6],
}

impl LibosMemoryRegion {
    /// Structure size.
    pub const BYTES: usize = 32;
    /// Contiguous kind.
    pub const KIND_CONTIGUOUS: u8 = 1;
    /// Sysmem location.
    pub const LOC_SYSMEM: u8 = 1;

    /// Builds a contiguous sysmem log region (`NVGspInit.hpp:97-104`).
    #[must_use]
    pub fn log(id: &str, pa: u64, size: u64) -> Self {
        Self {
            id8: init_arg_id(id),
            pa,
            size,
            kind: Self::KIND_CONTIGUOUS,
            loc: Self::LOC_SYSMEM,
            padding: [0; 6],
        }
    }

    /// Writes the 32-byte structure.
    pub fn to_bytes(&self) -> [u8; Self::BYTES] {
        let mut out = [0u8; Self::BYTES];
        out[0..8].copy_from_slice(&self.id8.to_le_bytes());
        out[8..16].copy_from_slice(&self.pa.to_le_bytes());
        out[16..24].copy_from_slice(&self.size.to_le_bytes());
        out[24] = self.kind;
        out[25] = self.loc;
        out[26..32].copy_from_slice(&self.padding);
        out
    }
}

/// Number of log regions plus the RMARGS region
/// (`kGspLogCount + 1`, `NVGspInit.hpp:97-109`).
pub const LIBOS_REGION_COUNT: usize = GSP_LOG_COUNT + 1;

/// Builds the complete 9-region LibOS argument block.
///
/// `bus_addresses` must contain one address per entry of [`GSP_LOGS`].
pub fn build_libos_regions(bus_addresses: &[u64; GSP_LOG_COUNT], rm_args_bus: u64) -> Vec<u8> {
    let mut out = vec![0u8; LIBOS_REGION_COUNT * LibosMemoryRegion::BYTES];
    for (i, spec) in GSP_LOGS.iter().enumerate() {
        let region = LibosMemoryRegion::log(spec.id, bus_addresses[i], u64::from(spec.bytes));
        out[i * 32..(i + 1) * 32].copy_from_slice(&region.to_bytes());
    }
    let rmargs = LibosMemoryRegion::log("RMARGS", rm_args_bus, 4096);
    out[GSP_LOG_COUNT * 32..LIBOS_REGION_COUNT * 32].copy_from_slice(&rmargs.to_bytes());
    out
}

/// Init queue reset window state (`NVGspInitQueueReset.hpp:4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitQueueResetState {
    /// Normal parsing; the window is not active.
    Parse,
    /// Waiting for the producer inside the grace window.
    AwaitProducer,
    /// The grace window expired.
    TimedOut,
}

/// `initQueueResetState` (`NVGspInitQueueReset.hpp:9-13`).
///
/// The window only opens when the host already consumed slot 0
/// (`read == 1, write == 0`) after a successful initial HS handoff.
#[must_use]
pub const fn init_queue_reset_state(
    deadline: u64,
    now: u64,
    read: u32,
    write: u32,
) -> InitQueueResetState {
    if deadline == 0 || read != 1 || write != 0 {
        return InitQueueResetState::Parse;
    }
    if now < deadline {
        InitQueueResetState::AwaitProducer
    } else {
        InitQueueResetState::TimedOut
    }
}

/// Shared queue bytes (`kGspSharedBytes`).
pub const SHARED_QUEUE_BYTES: u32 = GSP_SHARED_BYTES;
/// Slots per queue.
pub const QUEUE_SLOTS: u32 = MSGQ_MSG_COUNT;
/// First slot offset.
pub const QUEUE_ENTRY_OFF: u32 = MSGQ_ENTRY_OFF;
