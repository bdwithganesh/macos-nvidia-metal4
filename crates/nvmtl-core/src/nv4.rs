//! Metal 4 helper logic: argument-table capacity, address/index validation,
//! counter records, and the software binary-archive manifest.
//!
//! Source:
//!
//! * `NVMTLDriver/NVMTL4.m` — `nvM4DisabledError` / `nvM4UnsupportedError` /
//!   `nvM4BadDescriptorError` (4:121-138), `nvM4ResolveAddress` (4:144-157),
//!   argument table (4:233-298), `nvApplyTable` (4:382-405), indirect
//!   dispatch sizes (4:474-511, 799-834), counter copy (4:1284-1317)
//! * `NVMTLDriver/NVMTLDevice.m` — counter sample buffer and heap
//!   (D:1382-1443, 6305-6319), binary archive manifest (D:1132-1302)
//!
//! `MTL4ArgumentTable` limits are capacities, not ObjC object counts: 31
//! buffers, 128 textures, 16 samplers (4:234-236).

use core::fmt;

/// Buffer slots in an argument table (`_addr[31]`, 4:234).
pub const ARG_BUFFERS: usize = 31;
/// Texture slots (`_tex[128]`, 4:236).
pub const ARG_TEXTURES: usize = 128;
/// Sampler slots (`_samp[16]`, 4:236).
pub const ARG_SAMPLERS: usize = 16;
/// The apply loop also visits 31 resource IDs (4:389).
pub const ARG_RESOURCES: usize = 31;

/// `MTL4BufferRange.length == UINT64_MAX` means "to the end of the buffer"
/// (4:1297).
pub const BUFFER_RANGE_TO_END: u64 = u64::MAX;

/// `MTLDispatchThreadgroupsIndirectArguments`: three uint32 (4:477-478).
pub const INDIRECT_DISPATCH_BYTES: u64 = 3 * 4;
/// ICB execution range: two uint64-ish words (4:505).
pub const INDIRECT_COMMAND_RANGE_BYTES: u64 = 8;
/// Indexed indirect draw arguments: five uint32 (4:799-800).
pub const INDIRECT_INDEXED_DRAW_BYTES: u64 = 5 * 4;
/// Non-indexed indirect draw arguments: four uint32 (4:811).
pub const INDIRECT_DRAW_BYTES: u64 = 4 * 4;

/// Counter samples are 8-byte uptime stamps (D:1382-1385, 6313).
pub const COUNTER_RECORD_BYTES: u64 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArgTableError {
    BufferIndex(u64),
    TextureIndex(u64),
    SamplerIndex(u64),
}

impl fmt::Display for ArgTableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArgTableError::BufferIndex(i) => {
                write!(f, "MTL4 argument table buffer index {i} >= 31")
            }
            ArgTableError::TextureIndex(i) => {
                write!(f, "MTL4 argument table texture index {i} >= 128")
            }
            ArgTableError::SamplerIndex(i) => {
                write!(f, "MTL4 argument table sampler index {i} >= 16")
            }
        }
    }
}

impl std::error::Error for ArgTableError {}

/// Result of storing an address binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressOutcome {
    Stored,
    /// `length > 0xffffffff` was clamped to `0xffffffff` (4:249-253).
    LengthClamped {
        from: u64,
        to: u64,
    },
}

/// `NVMTL4ArgumentTable`'s storage (4:233-298), with no object graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArgumentTable {
    pub addr: [u64; ARG_BUFFERS],
    pub len: [u64; ARG_BUFFERS],
    pub stride: [u64; ARG_BUFFERS],
    pub resource: [u64; ARG_BUFFERS],
    pub texture: [u64; ARG_TEXTURES],
    pub sampler: [u64; ARG_SAMPLERS],
}

impl Default for ArgumentTable {
    fn default() -> Self {
        Self {
            addr: [0; ARG_BUFFERS],
            len: [0; ARG_BUFFERS],
            stride: [0; ARG_BUFFERS],
            resource: [0; ARG_BUFFERS],
            texture: [0; ARG_TEXTURES],
            sampler: [0; ARG_SAMPLERS],
        }
    }
}

impl ArgumentTable {
    /// `setAddress:length:atIndex:` (4:247-258). A plain binding clears the
    /// attribute stride.
    pub fn set_address(
        &mut self,
        index: u64,
        gpu_address: u64,
        length: u64,
    ) -> Result<AddressOutcome, ArgTableError> {
        if index >= ARG_BUFFERS as u64 {
            return Err(ArgTableError::BufferIndex(index));
        }
        let i = index as usize;
        let (len, outcome) = if length > u64::from(u32::MAX) {
            (
                u64::from(u32::MAX),
                AddressOutcome::LengthClamped {
                    from: length,
                    to: u64::from(u32::MAX),
                },
            )
        } else {
            (length, AddressOutcome::Stored)
        };
        self.addr[i] = gpu_address;
        self.len[i] = len;
        self.stride[i] = 0;
        Ok(outcome)
    }

    /// `setAddress:atIndex:` (4:259-261): length 0, stride 0.
    pub fn set_address_only(&mut self, index: u64, gpu_address: u64) -> Result<(), ArgTableError> {
        self.set_address(index, gpu_address, 0).map(|_| ())
    }

    /// `setAddress:attributeStride:atIndex:` (4:266-272): the attribute
    /// binding has no explicit length.
    pub fn set_address_stride(
        &mut self,
        index: u64,
        gpu_address: u64,
        stride: u64,
    ) -> Result<(), ArgTableError> {
        if index >= ARG_BUFFERS as u64 {
            return Err(ArgTableError::BufferIndex(index));
        }
        let i = index as usize;
        self.addr[i] = gpu_address;
        self.len[i] = 0;
        self.stride[i] = stride;
        Ok(())
    }

    /// `setResource:atBufferIndex:` (4:276-279).
    pub fn set_resource(&mut self, index: u64, resource_id: u64) -> Result<(), ArgTableError> {
        if index >= ARG_BUFFERS as u64 {
            return Err(ArgTableError::BufferIndex(index));
        }
        self.resource[index as usize] = resource_id;
        Ok(())
    }

    /// `setTexture:atIndex:` (4:280-283).
    pub fn set_texture(&mut self, index: u64, resource_id: u64) -> Result<(), ArgTableError> {
        if index >= ARG_TEXTURES as u64 {
            return Err(ArgTableError::TextureIndex(index));
        }
        self.texture[index as usize] = resource_id;
        Ok(())
    }

    /// `setSamplerState:atIndex:` (4:284-287).
    pub fn set_sampler(&mut self, index: u64, resource_id: u64) -> Result<(), ArgTableError> {
        if index >= ARG_SAMPLERS as u64 {
            return Err(ArgTableError::SamplerIndex(index));
        }
        self.sampler[index as usize] = resource_id;
        Ok(())
    }

    /// `nvAddressAtIndex:address:length:` (4:291-297): a zero address is
    /// "not bound".
    pub fn address(&self, index: u64) -> Option<(u64, u64)> {
        if index >= ARG_BUFFERS as u64 || self.addr[index as usize] == 0 {
            return None;
        }
        Some((self.addr[index as usize], self.len[index as usize]))
    }

    /// `nvAttributeStrideAtIndex:` (4:273-275).
    pub fn attribute_stride(&self, index: u64) -> u64 {
        if index < ARG_BUFFERS as u64 {
            self.stride[index as usize]
        } else {
            0
        }
    }

    /// `nvTextureAtIndex:` / `nvSamplerAtIndex:` / `nvResourceAtIndex:`
    /// (4:288-290).
    pub fn texture_id(&self, index: u64) -> u64 {
        if index < ARG_TEXTURES as u64 {
            self.texture[index as usize]
        } else {
            0
        }
    }
    pub fn sampler_id(&self, index: u64) -> u64 {
        if index < ARG_SAMPLERS as u64 {
            self.sampler[index as usize]
        } else {
            0
        }
    }
    pub fn resource_id(&self, index: u64) -> u64 {
        if index < ARG_RESOURCES as u64 {
            self.resource[index as usize]
        } else {
            0
        }
    }
}

/// `nvApplyTable`'s traversal (4:382-405): addresses first, then resource
/// IDs, then textures, then samplers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplyPlan {
    pub addresses: usize,
    pub resources: usize,
    pub textures: usize,
    pub samplers: usize,
}

pub const APPLY_PLAN: ApplyPlan = ApplyPlan {
    addresses: ARG_BUFFERS,
    resources: ARG_RESOURCES,
    textures: ARG_TEXTURES,
    samplers: ARG_SAMPLERS,
};

/// Fixed `NVMTL4ErrorDomain` errors (`NVMTL4.m:121-138`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mtl4Error {
    /// Code 1.
    Disabled,
    /// Code 2: `Metal 4 <what> is not implemented by NVMTLDriver`.
    Unsupported(&'static str),
    /// Code 4: `Metal 4 <what> descriptor is invalid or incomplete`.
    BadDescriptor(&'static str),
}

impl Mtl4Error {
    pub fn domain(&self) -> &'static str {
        crate::error::NVMTL4_ERROR_DOMAIN
    }

    pub fn code(&self) -> i32 {
        match self {
            Mtl4Error::Disabled => crate::error::MTL4_ERR_DISABLED,
            Mtl4Error::Unsupported(_) => crate::error::MTL4_ERR_UNSUPPORTED,
            Mtl4Error::BadDescriptor(_) => crate::error::MTL4_ERR_BAD_DESCRIPTOR,
        }
    }
}

impl fmt::Display for Mtl4Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Mtl4Error::Disabled => write!(
                f,
                "Metal 4 is disabled; set NVMTL_METAL4=1 for this process or \
                 nvram nvmtl-metal4=1 after mtl4_conformance.sh passes"
            ),
            Mtl4Error::Unsupported(what) => {
                write!(f, "Metal 4 {what} is not implemented by NVMTLDriver")
            }
            Mtl4Error::BadDescriptor(what) => {
                write!(f, "Metal 4 {what} descriptor is invalid or incomplete")
            }
        }
    }
}

impl std::error::Error for Mtl4Error {}

/// Fixed `MTLBinaryArchiveDomain` errors (`NVMTLDevice.m:1138-1141,
/// 1204-1298`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveError {
    /// Code 1.
    Unreadable,
    /// Code 1, when the property list is not a dictionary.
    Invalid,
    /// Code 1, when `magic`/`version` do not match.
    UnsupportedFormat,
    /// Code 3.
    Descriptor,
    /// Code 4.
    Encode,
}

impl ArchiveError {
    pub fn domain(&self) -> &'static str {
        crate::error::MTL_BINARY_ARCHIVE_DOMAIN
    }

    pub fn code(&self) -> i32 {
        match self {
            ArchiveError::Descriptor => crate::error::ARCHIVE_ERR_DESCRIPTOR,
            ArchiveError::Encode => crate::error::ARCHIVE_ERR_ENCODE,
            _ => crate::error::ARCHIVE_ERR_IO,
        }
    }
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ArchiveError::Unreadable => write!(f, "cannot read binary archive"),
            ArchiveError::Invalid => write!(f, "invalid binary archive"),
            ArchiveError::UnsupportedFormat => write!(f, "unsupported binary archive format"),
            ArchiveError::Descriptor => write!(f, "pipeline descriptor has no function"),
            ArchiveError::Encode => write!(f, "cannot encode binary archive"),
        }
    }
}

impl std::error::Error for ArchiveError {}

/// The archive container's identity (`NVMTLDevice.m:1215-1219, 1287`).
pub const ARCHIVE_MAGIC: &str = "NVMTLArchive";
pub const ARCHIVE_VERSION: i64 = 1;
/// The plist keys the driver writes (D:1287-1289).
pub const ARCHIVE_KEYS: [&str; 4] = ["magic", "version", "device", "records"];

/// `-[NVMTLBinaryArchive initWithDevice:url:error:]`'s format check: `magic`
/// equals `NVMTLArchive` and `version` integer value is 1.
pub fn archive_manifest_ok(magic: &str, version: i64) -> bool {
    magic == ARCHIVE_MAGIC && version == ARCHIVE_VERSION
}

/// The record key `nvArchiveDescriptorKey` builds (D:1149-1184): parts
/// joined with `|`, in this fixed order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArchiveDescriptor<'a> {
    pub compute: Option<&'a str>,
    pub vertex: Option<&'a str>,
    pub fragment: Option<&'a str>,
    pub tile: Option<&'a str>,
    pub object: Option<&'a str>,
    pub mesh: Option<&'a str>,
    pub raster_sample_count: Option<u64>,
    pub depth_format: Option<u64>,
    pub stencil_format: Option<u64>,
    /// Attachment index and pixel format; only present attachments are
    /// recorded, indices 0..8.
    pub color_formats: &'a [(usize, u64)],
}

/// Build the archive record key (`NVMTLDevice.m:1149-1184`). `kind` defaults
/// to `pipeline` when empty.
pub fn archive_descriptor_key(kind: &str, d: &ArchiveDescriptor<'_>) -> String {
    let mut parts: Vec<String> = vec![if kind.is_empty() {
        "pipeline".to_string()
    } else {
        kind.to_string()
    }];
    for (tag, name) in [
        ("c:", d.compute),
        ("v:", d.vertex),
        ("f:", d.fragment),
        ("t:", d.tile),
        ("o:", d.object),
        ("m:", d.mesh),
    ] {
        if let Some(name) = name {
            parts.push(format!("{tag}{name}"));
        }
    }
    if let Some(n) = d.raster_sample_count {
        parts.push(format!("rs:{n}"));
    }
    if let Some(n) = d.depth_format {
        parts.push(format!("d:{n}"));
    }
    if let Some(n) = d.stencil_format {
        parts.push(format!("st:{n}"));
    }
    for (i, fmt) in d.color_formats {
        if *i < 8 {
            parts.push(format!("c{i}:{fmt}"));
        }
    }
    parts.join("|")
}

/// The three archive record kinds (`D:1231, 1277`).
pub const ARCHIVE_KIND_FUNCTION: &str = "function";
pub const ARCHIVE_KIND_PIPELINE: &str = "pipeline";

/// `MTL4CounterHeap resolveCounterRange:` (D:1394-1400): a non-zero range
/// inside `count`, records of 8 bytes.
pub fn counter_heap_range_ok(location: u64, length: u64, count: u64) -> bool {
    length != 0 && location <= count && length <= count - location
}

/// `MTLCounterSampleBuffer resolveCounterRange:` (D:1436-1441): a zero
/// length is allowed.
pub fn counter_sample_range_ok(location: u64, length: u64, count: u64) -> bool {
    location <= count && length <= count - location
}

/// `nvWriteTimestamp:` index gate (D:1408-1412).
pub fn counter_index_ok(index: u64, count: u64) -> bool {
    index < count
}

/// Number of bytes the counter resolve copies: `min(data_len, room)`
/// (4:1296-1301).
pub fn counter_copy_len(data_len: u64, room: u64) -> u64 {
    data_len.min(room)
}

/// `resolveCounterHeap:...intoBuffer:`'s destination math (4:1290-1298).
///
/// Returns the byte offset and the number of bytes to copy, or `None` when
/// the address does not belong to the buffer or the room is zero. A
/// `buffer_range_len` of [`BUFFER_RANGE_TO_END`] means the rest of the
/// buffer.
pub fn counter_destination(
    buffer_base: u64,
    buffer_len: u64,
    buffer_address: u64,
    buffer_range_len: u64,
    data_len: u64,
) -> Option<(u64, u64)> {
    if buffer_address < buffer_base {
        return None;
    }
    let off = buffer_address - buffer_base;
    if off > buffer_len {
        return None;
    }
    let mut room = buffer_len - off;
    if buffer_range_len != BUFFER_RANGE_TO_END && buffer_range_len < room {
        room = buffer_range_len;
    }
    if data_len == 0 || room == 0 {
        return None;
    }
    Some((off, counter_copy_len(data_len, room)))
}

/// `nvM4ResolveAddress` (`NVMTL4.m:144-157`): the address may be interior;
/// `off == buffer_len` is rejected even when `length == 0`.
pub fn resolve_address(
    buffer_base: u64,
    buffer_len: u64,
    address: u64,
    length: u64,
) -> Option<u64> {
    if address == 0 || address < buffer_base {
        return None;
    }
    let off = address - buffer_base;
    if off >= buffer_len {
        return None;
    }
    if length != 0 && length > buffer_len - off {
        return None;
    }
    Some(off)
}

/// Indirect argument size a selector requires (`NVMTL4.m`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndirectKind {
    /// `dispatchThreadgroupsWithIndirectBuffer:` — 12 bytes (4:477-478).
    DispatchThreadgroups,
    /// `executeCommandsInBuffer:indirectBuffer:` — 8 bytes (4:501-505).
    CommandRange,
    /// `drawIndexedPrimitives:...indirectBuffer:` — 20 bytes (4:799-800).
    IndexedDraw,
    /// `drawPrimitives:...indirectBuffer:` — 16 bytes (4:811).
    Draw,
}

impl IndirectKind {
    pub fn bytes(self) -> u64 {
        match self {
            IndirectKind::DispatchThreadgroups => INDIRECT_DISPATCH_BYTES,
            IndirectKind::CommandRange => INDIRECT_COMMAND_RANGE_BYTES,
            IndirectKind::IndexedDraw => INDIRECT_INDEXED_DRAW_BYTES,
            IndirectKind::Draw => INDIRECT_DRAW_BYTES,
        }
    }
}

/// Convenience: the checked address resolution for an indirect argument
/// block of `kind`.
pub fn resolve_indirect(
    buffer_base: u64,
    buffer_len: u64,
    address: u64,
    kind: IndirectKind,
) -> Option<u64> {
    resolve_address(buffer_base, buffer_len, address, kind.bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_matches_the_c() {
        assert_eq!(ARG_BUFFERS, 31);
        assert_eq!(ARG_TEXTURES, 128);
        assert_eq!(ARG_SAMPLERS, 16);
        assert_eq!(APPLY_PLAN.addresses, 31);
        assert_eq!(APPLY_PLAN.textures, 128);
        assert_eq!(APPLY_PLAN.samplers, 16);
    }

    #[test]
    fn archive_key_order() {
        let d = ArchiveDescriptor {
            compute: Some("k"),
            vertex: None,
            fragment: Some("f"),
            tile: None,
            object: None,
            mesh: None,
            raster_sample_count: Some(4),
            depth_format: Some(252),
            stencil_format: None,
            color_formats: &[(0, 70), (1, 71)],
        };
        assert_eq!(
            archive_descriptor_key("compute", &d),
            "compute|c:k|f:f|rs:4|d:252|c0:70|c1:71"
        );
    }
}
