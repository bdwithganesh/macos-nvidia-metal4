//! GSP-RM LibOS boot arguments and message-queue ABI.
//!
//! Source: `NVGspCore/NVGspInitAbi.hpp` (whole file, 145 lines). The DMA
//! staging that consumes these values (`GspInitStaging::stage`,
//! `NVGspInit.hpp:16-118`) stays at the driver boundary; this module is the
//! pure struct/constant builder.

use core::mem::{offset_of, size_of};

use crate::util::{put_u16, put_u32, put_u64, u16_at, u32_at, u64_at};

/// `kGspQueueBytes` (`NVGspInitAbi.hpp:5`).
pub const GSP_QUEUE_BYTES: u32 = 0x40000;
/// `kGspQueuePageTableBytes` (`NVGspInitAbi.hpp:6`).
pub const GSP_QUEUE_PAGE_TABLE_BYTES: u32 = 0x1000;
/// `kGspQueuePages` (`NVGspInitAbi.hpp:7`).
pub const GSP_QUEUE_PAGES: u32 = 129;
/// `kGspSharedBytes` (`NVGspInitAbi.hpp:8`).
pub const GSP_SHARED_BYTES: u32 = GSP_QUEUE_PAGE_TABLE_BYTES + 2 * GSP_QUEUE_BYTES;
/// `kGspLogCount` (`NVGspInitAbi.hpp:12`).
pub const GSP_LOG_COUNT: usize = 8;
/// `kGspRmStateMonitorBytes` (`NVGspInitAbi.hpp:13`).
pub const GSP_RM_STATE_MONITOR_BYTES: u32 = 4096;
/// `kMsgqVersionMajor` (`NVGspInitAbi.hpp:23`).
pub const MSGQ_VERSION_MAJOR: u16 = 2;
/// `kMsgqVersionMinor` (`NVGspInitAbi.hpp:24`).
pub const MSGQ_VERSION_MINOR: u16 = 0;
/// `kMsgqMsgSize` (`NVGspInitAbi.hpp:25`).
pub const MSGQ_MSG_SIZE: u32 = 4096;
/// `kMsgqEntryOff` (`NVGspInitAbi.hpp:26`).
pub const MSGQ_ENTRY_OFF: u32 = 4096;
/// `kMsgqMsgCount` (`NVGspInitAbi.hpp:27`).
pub const MSGQ_MSG_COUNT: u32 = (GSP_QUEUE_BYTES - MSGQ_ENTRY_OFF) / MSGQ_MSG_SIZE;
/// `kGspElementHdrSize` (`NVGspInitAbi.hpp:31`).
pub const GSP_ELEMENT_HDR_SIZE: u32 = 24;
/// `kNvdmTypeRmRpc` (`NVGspInitAbi.hpp:35`).
pub const NVDM_TYPE_RM_RPC: u32 = 0x25;
/// `kNvdmHeader` (`NVGspInitAbi.hpp:36`).
pub const NVDM_HEADER: u32 = 0x7E | (0x10DE << 8) | (NVDM_TYPE_RM_RPC << 24);
/// `kGspSystemInfoBytes` (`NVGspInitAbi.hpp:96`).
pub const GSP_SYSTEM_INFO_BYTES: u32 = 928;
/// `GSP_ARGUMENTS_MAGIC_VALUE`, bytes `"GSP "`
/// (`NVGspInitAbi.hpp:124-126`).
pub const GSP_ARGUMENTS_MAGIC: u32 =
    (b' ' as u32) << 24 | (b'P' as u32) << 16 | (b'S' as u32) << 8 | (b'G' as u32);
/// `GSP_ARGUMENTS_FLAG_STACK_IN_DMEM` (`NVGspInitAbi.hpp:128`).
pub const GSP_ARGUMENTS_FLAG_STACK_IN_DMEM: u64 = 0x02;
/// `sizeof(GspArgumentsCached)` (`NVGspInitAbi.hpp:104`).
pub const GSP_ARGUMENTS_BYTES: usize = 184;

/// `struct GspLogSpec` (`NVGspInitAbi.hpp:11`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GspLogSpec {
    pub id: &'static str,
    pub bytes: u32,
}

/// `kGspLogs` (`NVGspInitAbi.hpp:14-18`); LOGINIT must stay first.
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

/// `struct MessageQueueInitArguments` (`NVGspInitAbi.hpp:38-47`), 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MessageQueueInitArguments {
    pub flags: u64,
    pub shared_mem_phys_addr: u64,
    pub cmd_queue_offset: u64,
    pub stat_queue_offset: u64,
    pub queue_element_hdr_size: u32,
    pub queue_element_size_min: u32,
    pub queue_element_size_max: u32,
    pub queue_header_align: u32,
    pub queue_element_align: u32,
    pub page_table_entry_count: u32,
    pub reserved: [u8; 8],
}

const _: () = assert!(size_of::<MessageQueueInitArguments>() == 64);

/// `struct GspSrInitArguments` (`NVGspInitAbi.hpp:48`), 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GspSrInitArguments {
    pub old_level: u32,
    pub flags: u32,
    pub reserved: [u8; 8],
}

const _: () = assert!(size_of::<GspSrInitArguments>() == 16);

/// `struct GspArgumentsCached` (`NVGspInitAbi.hpp:49-63`), 184 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GspArgumentsCached {
    pub magic: u32,
    pub size: u16,
    pub reserved: [u8; 2],
    pub flags: u64,
    pub message_queue: MessageQueueInitArguments,
    pub sr: GspSrInitArguments,
    pub reserved2: [u8; 4],
    pub gpu_instance: u32,
    pub profiler_args: (u64, u64),
    pub sysmem_heap_args: (u64, u64),
    pub rm_state_monitor_buffer_args: (u64, u64),
    pub bindata_args: (u64, u64),
    pub vbios_override_args: (u64, u64),
}

const _: () = assert!(size_of::<GspArgumentsCached>() == GSP_ARGUMENTS_BYTES);
const _: () = assert!(size_of::<GspArgumentsCached>() == 184);
const _: () = assert!(offset_of!(GspArgumentsCached, message_queue) == 16);
const _: () = assert!(offset_of!(GspArgumentsCached, sr) == 80);
const _: () = assert!(offset_of!(GspArgumentsCached, gpu_instance) == 100);
const _: () = assert!(offset_of!(GspArgumentsCached, profiler_args) == 104);
const _: () = assert!(offset_of!(GspArgumentsCached, rm_state_monitor_buffer_args) == 136);
const _: () = assert!(offset_of!(GspArgumentsCached, bindata_args) == 152);
const _: () = assert!(offset_of!(GspArgumentsCached, vbios_override_args) == 168);

impl GspArgumentsCached {
    /// Raw 184-byte ABI image, little-endian, natural padding.
    pub fn write_to(&self, out: &mut [u8]) -> bool {
        if out.len() < GSP_ARGUMENTS_BYTES {
            return false;
        }
        put_u32(out, 0, self.magic)
            && put_u16(out, 4, self.size)
            && out
                .get_mut(6..8)
                .map(|slot| slot.copy_from_slice(&self.reserved))
                .is_some()
            && put_u64(out, 8, self.flags)
            && GspArgumentsCached::write_queue(&self.message_queue, &mut out[16..80])
            && put_u32(out, 80, self.sr.old_level)
            && put_u32(out, 84, self.sr.flags)
            && out
                .get_mut(88..96)
                .map(|slot| slot.copy_from_slice(&self.sr.reserved))
                .is_some()
            && out
                .get_mut(96..100)
                .map(|slot| slot.copy_from_slice(&self.reserved2))
                .is_some()
            && put_u32(out, 100, self.gpu_instance)
            && put_u64(out, 104, self.profiler_args.0)
            && put_u64(out, 112, self.profiler_args.1)
            && put_u64(out, 120, self.sysmem_heap_args.0)
            && put_u64(out, 128, self.sysmem_heap_args.1)
            && put_u64(out, 136, self.rm_state_monitor_buffer_args.0)
            && put_u64(out, 144, self.rm_state_monitor_buffer_args.1)
            && put_u64(out, 152, self.bindata_args.0)
            && put_u64(out, 160, self.bindata_args.1)
            && put_u64(out, 168, self.vbios_override_args.0)
            && put_u64(out, 176, self.vbios_override_args.1)
    }

    fn write_queue(queue: &MessageQueueInitArguments, out: &mut [u8]) -> bool {
        put_u64(out, 0, queue.flags)
            && put_u64(out, 8, queue.shared_mem_phys_addr)
            && put_u64(out, 16, queue.cmd_queue_offset)
            && put_u64(out, 24, queue.stat_queue_offset)
            && put_u32(out, 32, queue.queue_element_hdr_size)
            && put_u32(out, 36, queue.queue_element_size_min)
            && put_u32(out, 40, queue.queue_element_size_max)
            && put_u32(out, 44, queue.queue_header_align)
            && put_u32(out, 48, queue.queue_element_align)
            && put_u32(out, 52, queue.page_table_entry_count)
            && out
                .get_mut(56..64)
                .map(|slot| slot.copy_from_slice(&queue.reserved))
                .is_some()
    }

    /// Decode the 184-byte ABI image.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..GSP_ARGUMENTS_BYTES)?;
        let mut reserved = [0u8; 2];
        reserved.copy_from_slice(b.get(6..8)?);
        let mut queue_reserved = [0u8; 8];
        queue_reserved.copy_from_slice(b.get(72..80)?);
        let mut sr_reserved = [0u8; 8];
        sr_reserved.copy_from_slice(b.get(88..96)?);
        let mut reserved2 = [0u8; 4];
        reserved2.copy_from_slice(b.get(96..100)?);
        Some(Self {
            magic: u32_at(b, 0)?,
            size: u16_at(b, 4)?,
            reserved,
            flags: u64_at(b, 8)?,
            message_queue: MessageQueueInitArguments {
                flags: u64_at(b, 16)?,
                shared_mem_phys_addr: u64_at(b, 24)?,
                cmd_queue_offset: u64_at(b, 32)?,
                stat_queue_offset: u64_at(b, 40)?,
                queue_element_hdr_size: u32_at(b, 48)?,
                queue_element_size_min: u32_at(b, 52)?,
                queue_element_size_max: u32_at(b, 56)?,
                queue_header_align: u32_at(b, 60)?,
                queue_element_align: u32_at(b, 64)?,
                page_table_entry_count: u32_at(b, 68)?,
                reserved: queue_reserved,
            },
            sr: GspSrInitArguments {
                old_level: u32_at(b, 80)?,
                flags: u32_at(b, 84)?,
                reserved: sr_reserved,
            },
            reserved2,
            gpu_instance: u32_at(b, 100)?,
            profiler_args: (u64_at(b, 104)?, u64_at(b, 112)?),
            sysmem_heap_args: (u64_at(b, 120)?, u64_at(b, 128)?),
            rm_state_monitor_buffer_args: (u64_at(b, 136)?, u64_at(b, 144)?),
            bindata_args: (u64_at(b, 152)?, u64_at(b, 160)?),
            vbios_override_args: (u64_at(b, 168)?, u64_at(b, 176)?),
        })
    }
}

/// `struct LibosMemoryRegionInitArgument` (`NVGspInitAbi.hpp:64`), 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LibosMemoryRegionInitArgument {
    pub id8: u64,
    pub pa: u64,
    pub size: u64,
    pub kind: u8,
    pub loc: u8,
    pub padding: [u8; 6],
}

const _: () = assert!(size_of::<LibosMemoryRegionInitArgument>() == 32);

/// `struct MsgqTxHeaderV2` (`NVGspInitAbi.hpp:65-69`), 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MsgqTxHeaderV2 {
    pub version_major: u16,
    pub version_minor: u16,
    pub size: u32,
    pub msg_size: u32,
    pub msg_count: u32,
    pub entry_off: u32,
    pub reserved: [u32; 3],
}

const _: () = assert!(size_of::<MsgqTxHeaderV2>() == 32);

/// `struct MsgqTxHeader` (`NVGspInitAbi.hpp:72`), 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MsgqTxHeader {
    pub version: u32,
    pub size: u32,
    pub msg_size: u32,
    pub msg_count: u32,
    pub write_ptr: u32,
    pub flags: u32,
    pub rx_hdr_off: u32,
    pub entry_off: u32,
}

const _: () = assert!(size_of::<MsgqTxHeader>() == 32);

/// `struct RpcMessageHeader` (`NVGspInitAbi.hpp:81-84`), 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RpcMessageHeader {
    pub header_version: u32,
    pub signature: u32,
    pub length: u32,
    pub function: u32,
    pub result: u32,
    pub private_result: u32,
    pub sequence: u32,
    pub spare: u32,
}

const _: () = assert!(size_of::<RpcMessageHeader>() == 32);

/// `struct PackedRegistryTable` (`NVGspInitAbi.hpp:95`), 8 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PackedRegistryTable {
    pub size: u32,
    pub num_entries: u32,
}

const _: () = assert!(size_of::<PackedRegistryTable>() == 8);

/// `struct GspStatusRecordSummary` (`NVGspInitAbi.hpp:97-101`), 44 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GspStatusRecordSummary {
    pub ring_index: u32,
    pub queue_sequence: u32,
    pub element_count: u32,
    pub checksum: u32,
    pub header_version: u32,
    pub signature: u32,
    pub length: u32,
    pub function: u32,
    pub result: u32,
    pub private_result: u32,
    pub rpc_sequence: u32,
}

const _: () = assert!(size_of::<GspStatusRecordSummary>() == 44);

/// `buildGspArguments` (`NVGspInitAbi.hpp:119-143`).
pub fn build_gsp_arguments(
    queue_root_bus: u64,
    bindata_radix: u64,
    bindata_bytes: u64,
    state_monitor_bus: u64,
) -> GspArgumentsCached {
    let mut args = GspArgumentsCached {
        magic: GSP_ARGUMENTS_MAGIC,
        size: GSP_ARGUMENTS_BYTES as u16,
        flags: GSP_ARGUMENTS_FLAG_STACK_IN_DMEM,
        ..GspArgumentsCached::default()
    };
    args.message_queue.shared_mem_phys_addr = queue_root_bus;
    args.message_queue.cmd_queue_offset = u64::from(GSP_QUEUE_PAGE_TABLE_BYTES);
    args.message_queue.stat_queue_offset = u64::from(GSP_QUEUE_PAGE_TABLE_BYTES + GSP_QUEUE_BYTES);
    args.message_queue.queue_element_hdr_size = GSP_ELEMENT_HDR_SIZE;
    args.message_queue.queue_element_size_min = MSGQ_MSG_SIZE;
    args.message_queue.queue_element_size_max = MSGQ_MSG_SIZE * 16;
    args.message_queue.queue_header_align = 4;
    args.message_queue.queue_element_align = 12;
    args.message_queue.page_table_entry_count = GSP_QUEUE_PAGES;
    args.bindata_args.0 = bindata_radix;
    args.bindata_args.1 = bindata_bytes;
    args.rm_state_monitor_buffer_args.0 = state_monitor_bus;
    args.rm_state_monitor_buffer_args.1 = if state_monitor_bus != 0 {
        u64::from(GSP_RM_STATE_MONITOR_BYTES)
    } else {
        0
    };
    args
}

/// `initArgId` (`NVGspInitAbi.hpp:144`): first eight name bytes big-endian.
pub fn init_arg_id(name: &str) -> u64 {
    let mut id = 0u64;
    for byte in name.as_bytes().iter().take(8) {
        id = (id << 8) | u64::from(*byte);
    }
    id
}
