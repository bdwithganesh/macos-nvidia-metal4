//! GMCAPI init request encoder / response and MMU-notice decoders (615 ABI).
//!
//! Source: `NVGspCore/NVGspGmcInit.hpp` (whole file, 188 lines) plus the
//! queue-element and MCTP constants from `NVGspCore/NVGspInitAbi.hpp:29-36,
//! 73-80`. The pure encoder/decoders are ported; register programming and the
//! 16 KiB scratch allocation in `GspInitStaging::stage`
//! (`NVGspInit.hpp:62-72`) stay at the driver boundary.

use core::mem::{offset_of, size_of};

use crate::util::{put_u32, put_u64, u32_at, u64_at};

/// `kGmcInitCommand` (`NVGspGmcInit.hpp:28`).
pub const GMC_INIT_COMMAND: u32 = 0x0001_0001;
/// `kGmcInitSequence` (`NVGspGmcInit.hpp:29`).
pub const GMC_INIT_SEQUENCE: u64 = 0x474d_4300_0000_0001;
/// `kGmcResponseFlag` (`NVGspGmcInit.hpp:30`).
pub const GMC_RESPONSE_FLAG: u32 = 0x0100_0000;
/// `kGmcNvdmHeader` (`NVGspGmcInit.hpp:31`).
pub const GMC_NVDM_HEADER: u32 = 0x7e | (0x10de << 8) | (0x26 << 24);
/// `kGmcInitMaxResponse` = 48 KiB (`NVGspGmcInit.hpp:32`).
pub const GMC_INIT_MAX_RESPONSE: u32 = 48 * 1024;
/// `sizeof(GmcHeader)` (`NVGspGmcInit.hpp:39`).
pub const GMC_HEADER_BYTES: usize = 40;
/// `offsetof(GmcHeader, sequence)` (`NVGspGmcInit.hpp:40`).
pub const GMC_HEADER_SEQUENCE_OFFSET: usize = 8;
/// `CADENCE`/MEMORY_MGMT `MMU_FAULT_QUEUED` command (`NVGspGmcInit.hpp:50`).
pub const GMC_MMU_FAULT_QUEUED_COMMAND: u32 = 0x0004_0001;
/// Maximum init message the phase machine accepts: 16 queue elements of
/// 4 KiB (`NVGspInit.hpp:62,68-72`).
pub const GMC_INIT_MAX_MESSAGE: usize = 16 * 4096;
/// `kGspElementHdrSize` (`NVGspInitAbi.hpp:31`).
pub const GSP_ELEMENT_HEADER_BYTES: usize = 24;
/// `kMctpMagic` (`NVGspInitAbi.hpp:32`).
pub const MCTP_MAGIC: u32 = 0x4D43_5450;
/// `kMctpHeader` (`NVGspInitAbi.hpp:34`).
pub const MCTP_HEADER: u32 = 0xC000_0001;

/// `struct GspQueueElementHeader` (`NVGspInitAbi.hpp:73-80`), 24 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GspQueueElementHeader {
    pub mctp_magic: u32,
    pub mctp_payload_size: u32,
    pub mctp_header: u32,
    pub nvdm_header: u32,
    pub nvdm_payload_size: u32,
    pub reserved: u32,
}

const _: () = assert!(size_of::<GspQueueElementHeader>() == GSP_ELEMENT_HEADER_BYTES);

impl GspQueueElementHeader {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..GSP_ELEMENT_HEADER_BYTES)?;
        Some(Self {
            mctp_magic: u32_at(b, 0)?,
            mctp_payload_size: u32_at(b, 4)?,
            mctp_header: u32_at(b, 8)?,
            nvdm_header: u32_at(b, 12)?,
            nvdm_payload_size: u32_at(b, 16)?,
            reserved: u32_at(b, 20)?,
        })
    }

    pub fn encode(&self, out: &mut [u8]) -> bool {
        put_u32(out, 0, self.mctp_magic)
            && put_u32(out, 4, self.mctp_payload_size)
            && put_u32(out, 8, self.mctp_header)
            && put_u32(out, 12, self.nvdm_header)
            && put_u32(out, 16, self.nvdm_payload_size)
            && put_u32(out, 20, self.reserved)
    }
}

/// `struct GmcHeader` (`NVGspGmcInit.hpp:33-38`), 40 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GmcHeader {
    pub command: u32,
    pub size: u32,
    pub sequence: u64,
    pub status_or_max_response: u32,
    pub reserved: [u32; 5],
}

const _: () = assert!(size_of::<GmcHeader>() == GMC_HEADER_BYTES);
const _: () = assert!(offset_of!(GmcHeader, sequence) == GMC_HEADER_SEQUENCE_OFFSET);

impl GmcHeader {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..GMC_HEADER_BYTES)?;
        let mut reserved = [0u32; 5];
        for (index, slot) in reserved.iter_mut().enumerate() {
            *slot = u32_at(b, 20 + index * 4)?;
        }
        Some(Self {
            command: u32_at(b, 0)?,
            size: u32_at(b, 4)?,
            sequence: u64_at(b, 8)?,
            status_or_max_response: u32_at(b, 16)?,
            reserved,
        })
    }

    pub fn encode(&self, out: &mut [u8]) -> bool {
        let mut ok = put_u32(out, 0, self.command)
            && put_u32(out, 4, self.size)
            && put_u64(out, 8, self.sequence)
            && put_u32(out, 16, self.status_or_max_response);
        for (index, value) in self.reserved.iter().enumerate() {
            ok = ok && put_u32(out, 20 + index * 4, *value);
        }
        ok
    }
}

/// `struct GspSystemInfoParameters` (`NVGspInitAbi.hpp:85-94`) with the same
/// default member initializers (`hypervisorType = 4`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GspSystemInfoParameters {
    pub bar0: u64,
    pub bar1: u64,
    pub bar2: u64,
    pub domain_bus_device: u64,
    pub console_mem_size: u64,
    pub max_user_va: u64,
    pub pci_device_id: u32,
    pub pci_sub_device_id: u32,
    pub pci_revision_id: u32,
    pub pcie_link_cap: u32,
    pub gpu_behind_bridge: u8,
    pub flr_supported: u8,
    pub bar0_is_64_bit: u8,
    pub mnoc_available: u8,
    pub is_primary: u8,
    pub route_display_interrupts_to_cpu: u8,
    /// `= 4` — NVIDIA `OS_HYPERVISOR_UNKNOWN` (`NVGspInitAbi.hpp:91`).
    pub hypervisor_type: u32,
    pub virtual_config_bits: u32,
    pub is_passthru: u8,
}

impl Default for GspSystemInfoParameters {
    fn default() -> Self {
        Self {
            bar0: 0,
            bar1: 0,
            bar2: 0,
            domain_bus_device: 0,
            console_mem_size: 0,
            max_user_va: 0,
            pci_device_id: 0,
            pci_sub_device_id: 0,
            pci_revision_id: 0,
            pcie_link_cap: 0,
            gpu_behind_bridge: 0,
            flr_supported: 0,
            bar0_is_64_bit: 0,
            mnoc_available: 0,
            is_primary: 0,
            route_display_interrupts_to_cpu: 0,
            hypervisor_type: 4,
            virtual_config_bits: 0,
            is_passthru: 0,
        }
    }
}

/// Bounded NVKV writer (`class NvkvWriter`, `NVGspGmcInit.hpp:68-95`).
///
/// Writes 8-byte words into the caller's buffer; every method returns `false`
/// instead of writing out of bounds, exactly like the C++.
pub struct NvkvWriter<'a> {
    data: &'a mut [u8],
    used: usize,
}

impl<'a> NvkvWriter<'a> {
    /// `NvkvWriter(uint8_t *data, size_t capacity)`.
    pub fn new(data: &'a mut [u8]) -> Self {
        Self { data, used: 0 }
    }

    /// `word` (`NVGspGmcInit.hpp:71-74`).
    pub fn word(&mut self, value: u64) -> bool {
        let capacity = self.data.len();
        if self.used > capacity || capacity - self.used < 8 {
            return false;
        }
        let target = &mut self.data[self.used..self.used + 8];
        target.copy_from_slice(&value.to_le_bytes());
        self.used += 8;
        true
    }

    /// `u32` (`NVGspGmcInit.hpp:75-77`).
    pub fn u32(&mut self, key: u16, value: u32) -> bool {
        self.word((u64::from(value) << 32) | u64::from(key))
    }

    /// `u64` (`NVGspGmcInit.hpp:78-80`).
    pub fn u64(&mut self, key: u16, value: u64) -> bool {
        self.word((1u64 << 32) | (2u64 << 28) | u64::from(key)) && self.word(value)
    }

    /// `bytes` (`NVGspGmcInit.hpp:81-91`).
    pub fn bytes(&mut self, key: u16, data: &[u8]) -> bool {
        let count = data.len();
        if count > u32::MAX as usize {
            return false;
        }
        let padded = match count.checked_add(7) {
            Some(value) => value & !7,
            None => return false,
        };
        let capacity = self.data.len();
        if self.used > capacity || capacity - self.used < 8 || padded > capacity - self.used - 8 {
            return false;
        }
        let header = (count as u64) << 32 | (3u64 << 28) | u64::from(key);
        if !self.word(header) {
            return false;
        }
        let start = self.used;
        self.data[start..start + padded].fill(0);
        self.data[start..start + count].copy_from_slice(data);
        self.used += padded;
        true
    }

    /// `size` (`NVGspGmcInit.hpp:92`).
    pub fn size(&self) -> usize {
        self.used
    }
}

/// Failure kinds of [`build_gmc_init`] and [`encode_registry`], one per
/// `return false` in `NVGspGmcInit.hpp:100-169`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GmcBuildError {
    /// `capacity < sizeof(GspQueueElementHeader) + sizeof(GmcHeader)`.
    CapacityTooSmall { capacity: usize, need: usize },
    /// `capacity > 65536`.
    CapacityTooLarge { capacity: usize },
    /// `!system.bar0 || !system.bar1 || !system.bar2`.
    MissingBar { bar: u8 },
    /// A field did not fit in `capacity`.
    OutOfSpace,
    /// `!registry` with a non-zero byte count is not expressible here; an
    /// empty slice is the C++ `registry != null && bytes == 0` case.
    RegistryTooSmall { bytes: usize },
    /// `size < 8 || size > bytes`.
    RegistrySizeInvalid { size: u32, bytes: usize },
    /// `count > (size - 8) / 16 || count > 32`.
    RegistryCountInvalid { count: u32, size: u32 },
    /// `name < strings || name >= size || !length`.
    RegistryEntryInvalid {
        index: u32,
        name: u32,
        value: u32,
        length: u32,
        size: u32,
    },
    /// Name scan produced 0 or >= 256 bytes, or consumed the whole table.
    RegistryNameInvalid { index: u32, name: u32, scanned: u32 },
    /// `entry[4]` is not 1, 2 or 3.
    RegistryEntryTypeInvalid { index: u32, entry_type: u8 },
    /// Type 1 requires `length == 4`.
    RegistryScalarLengthInvalid { index: u32, length: u32 },
    /// Type 2/3 data range checks (`value < strings || value > size ||
    /// length > size - value || length > 4096`, or a type-3 blob not
    /// NUL-terminated).
    RegistryDataInvalid {
        index: u32,
        value: u32,
        length: u32,
        size: u32,
    },
}

impl core::fmt::Display for GmcBuildError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for GmcBuildError {}

/// `struct PackedRegistryTable` header (`NVGspInitAbi.hpp:95`): `size`, `count`.
pub const REGISTRY_HEADER_BYTES: usize = 8;
/// Registry entry stride (`NVGspGmcInit.hpp:105`).
pub const REGISTRY_ENTRY_BYTES: usize = 16;
/// Maximum registry entries (`NVGspGmcInit.hpp:104`).
pub const REGISTRY_MAX_ENTRIES: u32 = 32;
/// NVKV key of a registry name string (`NVGspGmcInit.hpp:113`).
pub const NVKV_KEY_REGISTRY_NAME: u16 = 0x3070;
/// NVKV key of a registry u32 value (`NVGspGmcInit.hpp:115`).
pub const NVKV_KEY_REGISTRY_U32: u16 = 0x3071;
/// NVKV key of a registry string value (`NVGspGmcInit.hpp:119`).
pub const NVKV_KEY_REGISTRY_STRING: u16 = 0x3072;
/// NVKV key of a registry binary value (`NVGspGmcInit.hpp:119`).
pub const NVKV_KEY_REGISTRY_BINARY: u16 = 0x3073;

/// `gmcEncodeRegistry` (`NVGspGmcInit.hpp:100-123`).
pub fn encode_registry(
    kv: &mut NvkvWriter<'_>,
    registry: Option<&[u8]>,
) -> Result<(), GmcBuildError> {
    let registry = match registry {
        None => return Ok(()),
        Some(bytes) => bytes,
    };
    let bytes_len = registry.len();
    if bytes_len < REGISTRY_HEADER_BYTES {
        return Err(GmcBuildError::RegistryTooSmall { bytes: bytes_len });
    }
    let size = u32_at(registry, 0).ok_or(GmcBuildError::RegistryTooSmall { bytes: bytes_len })?;
    let count = u32_at(registry, 4).ok_or(GmcBuildError::RegistryTooSmall { bytes: bytes_len })?;
    if size < REGISTRY_HEADER_BYTES as u32
        || u64::from(size) > bytes_len as u64
        || count > (size - REGISTRY_HEADER_BYTES as u32) / REGISTRY_ENTRY_BYTES as u32
        || count > REGISTRY_MAX_ENTRIES
    {
        return Err(GmcBuildError::RegistryCountInvalid { count, size });
    }
    let strings = REGISTRY_HEADER_BYTES + count as usize * REGISTRY_ENTRY_BYTES;
    for index in 0..count {
        let entry = REGISTRY_HEADER_BYTES + index as usize * REGISTRY_ENTRY_BYTES;
        let name = u32_at(registry, entry).ok_or(GmcBuildError::RegistryEntryInvalid {
            index,
            name: 0,
            value: 0,
            length: 0,
            size,
        })?;
        let value = u32_at(registry, entry + 8).ok_or(GmcBuildError::RegistryEntryInvalid {
            index,
            name,
            value: 0,
            length: 0,
            size,
        })?;
        let length = u32_at(registry, entry + 12).ok_or(GmcBuildError::RegistryEntryInvalid {
            index,
            name,
            value,
            length: 0,
            size,
        })?;
        if (name as usize) < strings || name >= size || length == 0 {
            return Err(GmcBuildError::RegistryEntryInvalid {
                index,
                name,
                value,
                length,
                size,
            });
        }
        let mut name_bytes = 0u32;
        while name_bytes < size - name
            && registry
                .get((name + name_bytes) as usize)
                .copied()
                .unwrap_or(0)
                != 0
            && name_bytes < 256
        {
            name_bytes += 1;
        }
        if name_bytes == 0 || name_bytes >= 256 || name_bytes >= size - name {
            return Err(GmcBuildError::RegistryNameInvalid {
                index,
                name,
                scanned: name_bytes,
            });
        }
        let name_start = name as usize;
        let name_end = name_start + name_bytes as usize + 1;
        if !kv.bytes(
            NVKV_KEY_REGISTRY_NAME,
            registry
                .get(name_start..name_end)
                .ok_or(GmcBuildError::RegistryNameInvalid {
                    index,
                    name,
                    scanned: name_bytes,
                })?,
        ) {
            return Err(GmcBuildError::OutOfSpace);
        }
        let entry_type = *registry.get(entry + 4).unwrap_or(&0);
        match entry_type {
            1 => {
                if length != 4 || !kv.u32(NVKV_KEY_REGISTRY_U32, value) {
                    return Err(GmcBuildError::RegistryScalarLengthInvalid { index, length });
                }
            }
            2 | 3 => {
                if (value as usize) < strings
                    || value > size
                    || length > size - value
                    || length > 4096
                    || (entry_type == 3
                        && registry
                            .get((value + length - 1) as usize)
                            .copied()
                            .unwrap_or(1)
                            != 0)
                {
                    return Err(GmcBuildError::RegistryDataInvalid {
                        index,
                        value,
                        length,
                        size,
                    });
                }
                let start = value as usize;
                let end = start + length as usize;
                let key = if entry_type == 3 {
                    NVKV_KEY_REGISTRY_STRING
                } else {
                    NVKV_KEY_REGISTRY_BINARY
                };
                if !kv.bytes(
                    key,
                    registry
                        .get(start..end)
                        .ok_or(GmcBuildError::RegistryDataInvalid {
                            index,
                            value,
                            length,
                            size,
                        })?,
                ) {
                    return Err(GmcBuildError::OutOfSpace);
                }
            }
            other => {
                return Err(GmcBuildError::RegistryEntryTypeInvalid {
                    index,
                    entry_type: other,
                });
            }
        }
    }
    Ok(())
}

/// `buildGmcInit` (`NVGspGmcInit.hpp:125-170`).
///
/// `record` is the caller's zeroed/bounded scratch buffer (capacity must be
/// `>= 64` and `<= 65536`). Returns the MCTP payload size, i.e. the number of
/// message bytes the phase machine must copy into the command queue
/// (`NVGspInit.hpp:67-70`).
pub fn build_gmc_init(
    record: &mut [u8],
    system: &GspSystemInfoParameters,
    registry: Option<&[u8]>,
) -> Result<u32, GmcBuildError> {
    let prefix = GSP_ELEMENT_HEADER_BYTES + GMC_HEADER_BYTES;
    let capacity = record.len();
    if capacity < prefix {
        return Err(GmcBuildError::CapacityTooSmall {
            capacity,
            need: prefix,
        });
    }
    if capacity > 65536 {
        return Err(GmcBuildError::CapacityTooLarge { capacity });
    }
    if system.bar0 == 0 {
        return Err(GmcBuildError::MissingBar { bar: 0 });
    }
    if system.bar1 == 0 {
        return Err(GmcBuildError::MissingBar { bar: 1 });
    }
    if system.bar2 == 0 {
        return Err(GmcBuildError::MissingBar { bar: 2 });
    }
    record.fill(0);
    // `NVGspGmcInit.hpp:140-141`.
    const DRIVER_NAME: &[u8] = b"NVGspControl\0";
    const DRIVER_VERSION: &[u8] = b"0.180.27\0";
    let pcie_flags = u64::from(system.gpu_behind_bridge != 0)
        | (u64::from(system.flr_supported != 0) << 1)
        | (u64::from(system.bar0_is_64_bit != 0) << 2)
        | (u64::from(system.mnoc_available != 0) << 3);
    let platform_flags =
        (u64::from(system.is_passthru != 0) << 1) | (u64::from(system.is_primary != 0) << 2);

    let message_bytes: u32;
    {
        let mut kv = NvkvWriter::new(&mut record[prefix..]);
        let ok = kv.u32(0x0001, system.pci_device_id)
            && kv.u32(0x0002, system.pci_sub_device_id)
            && kv.u32(0x0003, system.pci_revision_id)
            && kv.u32(0x0010, 0x88000)
            && kv.u32(0x0011, 0x1000)
            && kv.u32(0x0040, system.hypervisor_type)
            && kv.u32(0x0041, system.virtual_config_bits)
            && kv.u32(0x0052, system.pcie_link_cap)
            && kv.u32(0x0070, 1)
            && kv.u32(0x0071, 1)
            && kv.u32(0x0078, 4096)
            && kv.u64(0x1000, pcie_flags)
            && kv.u64(0x1001, platform_flags)
            && kv.u64(0x1002, 0)
            && kv.u64(0x1003, 0)
            && kv.u64(0x1010, system.bar0)
            && kv.u64(0x1011, system.bar1)
            && kv.u64(0x1012, system.bar2)
            && kv.u64(0x1013, 0)
            && kv.u64(0x1020, system.domain_bus_device)
            && kv.u64(0x1030, 0)
            && kv.u64(0x1031, system.console_mem_size)
            && kv.u64(0x1032, system.max_user_va)
            && kv.bytes(0x1100, DRIVER_NAME)
            && kv.bytes(0x1101, DRIVER_VERSION)
            && kv.u32(0x1102, 0)
            && kv.u32(0x1110, 3);
        if !ok {
            return Err(GmcBuildError::OutOfSpace);
        }
        encode_registry(&mut kv, registry)?;
        message_bytes = (prefix + kv.size()) as u32;
        let gmc = GmcHeader {
            command: GMC_INIT_COMMAND,
            size: kv.size() as u32,
            sequence: GMC_INIT_SEQUENCE,
            status_or_max_response: GMC_INIT_MAX_RESPONSE,
            reserved: [0; 5],
        };
        let envelope = GspQueueElementHeader {
            mctp_magic: MCTP_MAGIC,
            mctp_payload_size: message_bytes,
            mctp_header: MCTP_HEADER,
            nvdm_header: GMC_NVDM_HEADER,
            nvdm_payload_size: (GMC_HEADER_BYTES + kv.size()) as u32,
            reserved: 0,
        };
        if !envelope.encode(&mut record[..GSP_ELEMENT_HEADER_BYTES]) {
            return Err(GmcBuildError::OutOfSpace);
        }
        if !gmc.encode(&mut record[GSP_ELEMENT_HEADER_BYTES..prefix]) {
            return Err(GmcBuildError::OutOfSpace);
        }
    }
    Ok(message_bytes)
}

/// Failure kinds of [`parse_gmc_init_response`] and
/// [`parse_gmc_mmu_notice615`] (`NVGspGmcInit.hpp:43-53,172-187`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GmcParseError {
    /// Record shorter than `sizeof(GspQueueElementHeader) + sizeof(GmcHeader)`.
    TooShort { bytes: usize },
    /// `bytes > 65536`.
    TooLarge { bytes: usize },
    /// `q.mctpMagic != kMctpMagic`.
    BadMctpMagic { value: u32 },
    /// `q.mctpHeader != kMctpHeader`.
    BadMctpHeader { value: u32 },
    /// `q.nvdmHeader != kGmcNvdmHeader`.
    BadNvdmHeader { value: u32 },
    /// `q.reserved != 0`.
    EnvelopeReservedNotZero { value: u32 },
    /// `q.mctpPayloadSize > bytes || q.mctpPayloadSize < 64`.
    PayloadSizeOutOfRange { size: u32, bytes: u64 },
    /// `q.nvdmPayloadSize != q.mctpPayloadSize - sizeof(q)`.
    NvdmSizeMismatch { declared: u32, expected: u32 },
    /// `g.size != q.nvdmPayloadSize - sizeof(g)`.
    MessageSizeMismatch { declared: u32, expected: u32 },
    /// `g.size > kGmcInitMaxResponse`.
    ResponseTooLarge { size: u32 },
    /// `g.command != (kGmcInitCommand | kGmcResponseFlag)`.
    BadCommand { value: u32 },
    /// `g.sequence != kGmcInitSequence`.
    BadSequence { value: u64 },
    /// A reserved word of `GmcHeader` is non-zero.
    HeaderReservedNotZero { index: usize, value: u32 },
    /// `parseGmcMmuNotice615`: the notice command must be `0x40001`.
    BadNoticeCommand { value: u32 },
    /// `parseGmcMmuNotice615`: `h.size` must be 0.
    NoticeSizeNotZero { size: u32 },
    /// `parseGmcMmuNotice615`: `!h.sequence`.
    NoticeSequenceZero,
    /// `parseGmcMmuNotice615`: `h.statusOrMaxResponse` must be 0.
    NoticeStatusNotZero { value: u32 },
    /// `parseGmcMmuNotice615` requires `bytes == 64` exactly.
    NoticeLengthMismatch { bytes: usize },
}

impl core::fmt::Display for GmcParseError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for GmcParseError {}

/// `parseGmcInitResponse` (`NVGspGmcInit.hpp:172-187`).
pub fn parse_gmc_init_response(record: &[u8]) -> Result<GmcHeader, GmcParseError> {
    let prefix = GSP_ELEMENT_HEADER_BYTES + GMC_HEADER_BYTES;
    if record.len() < prefix {
        return Err(GmcParseError::TooShort {
            bytes: record.len(),
        });
    }
    if record.len() > 65536 {
        return Err(GmcParseError::TooLarge {
            bytes: record.len(),
        });
    }
    let q = GspQueueElementHeader::decode(record).ok_or(GmcParseError::TooShort {
        bytes: record.len(),
    })?;
    let g =
        GmcHeader::decode(&record[GSP_ELEMENT_HEADER_BYTES..]).ok_or(GmcParseError::TooShort {
            bytes: record.len(),
        })?;
    if q.mctp_magic != MCTP_MAGIC {
        return Err(GmcParseError::BadMctpMagic {
            value: q.mctp_magic,
        });
    }
    if q.mctp_header != MCTP_HEADER {
        return Err(GmcParseError::BadMctpHeader {
            value: q.mctp_header,
        });
    }
    if q.nvdm_header != GMC_NVDM_HEADER {
        return Err(GmcParseError::BadNvdmHeader {
            value: q.nvdm_header,
        });
    }
    if q.reserved != 0 {
        return Err(GmcParseError::EnvelopeReservedNotZero { value: q.reserved });
    }
    let bytes = record.len() as u64;
    if u64::from(q.mctp_payload_size) > bytes || q.mctp_payload_size < prefix as u32 {
        return Err(GmcParseError::PayloadSizeOutOfRange {
            size: q.mctp_payload_size,
            bytes,
        });
    }
    let expected_nvdm = q.mctp_payload_size - GSP_ELEMENT_HEADER_BYTES as u32;
    if q.nvdm_payload_size != expected_nvdm {
        return Err(GmcParseError::NvdmSizeMismatch {
            declared: q.nvdm_payload_size,
            expected: expected_nvdm,
        });
    }
    let expected_size = q.nvdm_payload_size - GMC_HEADER_BYTES as u32;
    if g.size != expected_size {
        return Err(GmcParseError::MessageSizeMismatch {
            declared: g.size,
            expected: expected_size,
        });
    }
    if g.size > GMC_INIT_MAX_RESPONSE {
        return Err(GmcParseError::ResponseTooLarge { size: g.size });
    }
    if g.command != (GMC_INIT_COMMAND | GMC_RESPONSE_FLAG) {
        return Err(GmcParseError::BadCommand { value: g.command });
    }
    if g.sequence != GMC_INIT_SEQUENCE {
        return Err(GmcParseError::BadSequence { value: g.sequence });
    }
    for (index, value) in g.reserved.iter().enumerate() {
        if *value != 0 {
            return Err(GmcParseError::HeaderReservedNotZero {
                index,
                value: *value,
            });
        }
    }
    Ok(g)
}

/// `parseGmcMmuNotice615` (`NVGspGmcInit.hpp:43-53`): a fire-and-forget
/// MEMORY_MGMT/1 `MMU_FAULT_QUEUED` notice. Recognising it does not mean the
/// fault was serviced.
pub fn parse_gmc_mmu_notice615(packet: &[u8]) -> Result<GmcHeader, GmcParseError> {
    let prefix = GSP_ELEMENT_HEADER_BYTES + GMC_HEADER_BYTES;
    if packet.len() != prefix {
        return Err(GmcParseError::NoticeLengthMismatch {
            bytes: packet.len(),
        });
    }
    let q = GspQueueElementHeader::decode(packet).ok_or(GmcParseError::TooShort {
        bytes: packet.len(),
    })?;
    let h =
        GmcHeader::decode(&packet[GSP_ELEMENT_HEADER_BYTES..]).ok_or(GmcParseError::TooShort {
            bytes: packet.len(),
        })?;
    if q.mctp_magic != MCTP_MAGIC {
        return Err(GmcParseError::BadMctpMagic {
            value: q.mctp_magic,
        });
    }
    if q.mctp_header != MCTP_HEADER {
        return Err(GmcParseError::BadMctpHeader {
            value: q.mctp_header,
        });
    }
    if q.mctp_payload_size as usize != packet.len() {
        return Err(GmcParseError::PayloadSizeOutOfRange {
            size: q.mctp_payload_size,
            bytes: packet.len() as u64,
        });
    }
    if q.nvdm_payload_size as usize != GMC_HEADER_BYTES {
        return Err(GmcParseError::NvdmSizeMismatch {
            declared: q.nvdm_payload_size,
            expected: GMC_HEADER_BYTES as u32,
        });
    }
    if q.nvdm_header != GMC_NVDM_HEADER {
        return Err(GmcParseError::BadNvdmHeader {
            value: q.nvdm_header,
        });
    }
    if h.command != GMC_MMU_FAULT_QUEUED_COMMAND {
        return Err(GmcParseError::BadNoticeCommand { value: h.command });
    }
    if h.size != 0 {
        return Err(GmcParseError::NoticeSizeNotZero { size: h.size });
    }
    if h.sequence == 0 {
        return Err(GmcParseError::NoticeSequenceZero);
    }
    if h.status_or_max_response != 0 {
        return Err(GmcParseError::NoticeStatusNotZero {
            value: h.status_or_max_response,
        });
    }
    for (index, value) in h.reserved.iter().enumerate() {
        if *value != 0 {
            return Err(GmcParseError::HeaderReservedNotZero {
                index,
                value: *value,
            });
        }
    }
    Ok(h)
}

/// `gmcRead32` (`NVGspGmcInit.hpp:97-99`) — unconditional load.
#[inline]
pub fn gmc_read32(bytes: &[u8]) -> Option<u32> {
    u32_at(bytes, 0)
}

/// `gmcHypervisorType` (`NVGspGmcInit.hpp:54-65`): maps CPUID vendor leaves to
/// `0 = Xen`, `1 = VMware`, `2 = Microsoft`, `3 = KVM`, `4 = unknown`.
pub fn hypervisor_type(ebx: u32, ecx: u32, edx: u32) -> u32 {
    let mut vendor = [0u8; 12];
    vendor[0..4].copy_from_slice(&ebx.to_le_bytes());
    vendor[4..8].copy_from_slice(&ecx.to_le_bytes());
    vendor[8..12].copy_from_slice(&edx.to_le_bytes());
    const NAMES: [&[u8; 12]; 4] = [
        b"XenVMMXenVMM",
        b"VMwareVMware",
        b"Microsoft Hv",
        b"KVMKVMKVM\0\0\0",
    ];
    for (index, name) in NAMES.iter().enumerate() {
        if &vendor == *name {
            return index as u32;
        }
    }
    4
}
