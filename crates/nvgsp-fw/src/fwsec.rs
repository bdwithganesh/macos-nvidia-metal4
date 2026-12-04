//! FWSEC v3 descriptor parsing and FRTS/SB command patching.
//!
//! Source: `NVGspCore/NVGspFwsec.hpp` (whole file, 175 lines) and
//! `NVGspCore/NVGspFwsecStaging.hpp:10-49`.
//!
//! The C++ `FwsecView` holds raw pointers into the caller's VBIOS image. The
//! Rust view holds slices with the same origin and length, so all range checks
//! below are the C++ checks verbatim.

use core::mem::{offset_of, size_of};

use crate::util::{put_u8, put_u16, put_u32, u16_at, u32_at};

/// `sizeof(FwsecDescV3)` (`NVGspFwsec.hpp:54`).
pub const FWSEC_DESC_V3_BYTES: usize = 44;
/// Bytes per RSA-3K signature (`NVGspFwsec.hpp:73`, literal `384`).
pub const FWSEC_SIGNATURE_BYTES: u32 = 384;
/// `(desc.vdesc >> 8) & 0xff` must be 3 (`NVGspFwsec.hpp:69,71`).
pub const FWSEC_VERSION: u32 = 3;
/// `sizeof(FalconAppInterfaceHeaderV1)` (`NVGspFwsec.hpp:55`).
pub const APP_INTERFACE_HEADER_BYTES: usize = 4;
/// `sizeof(FalconAppInterfaceEntryV1)` (`NVGspFwsec.hpp:56`).
pub const APP_INTERFACE_ENTRY_BYTES: usize = 8;
/// `sizeof(FalconDmemMapperV3)` (`NVGspFwsec.hpp:57`).
pub const DMEM_MAPPER_V3_BYTES: usize = 64;
/// `mapper.signature` (`NVGspFwsec.hpp:142`).
pub const DMEM_MAPPER_SIGNATURE: u32 = 0x5041_4d44;
/// `mapper.version` (`NVGspFwsec.hpp:142`).
pub const DMEM_MAPPER_VERSION: u16 = 3;
/// App-interface entry id of the DMEM mapper (`NVGspFwsec.hpp:134`).
pub const APP_INTERFACE_DMEM_MAPPER_ID: u32 = 4;
/// `sizeof(FwsecReadVbiosDesc)` (`NVGspFwsec.hpp:58`).
pub const FRTS_READ_VBIOS_BYTES: usize = 24;
/// `sizeof(FwsecFrtsRegionDesc)` (`NVGspFwsec.hpp:59`).
pub const FRTS_REGION_BYTES: usize = 20;
/// `sizeof(FwsecFrtsCommand)` (`NVGspFwsec.hpp:60`).
pub const FRTS_COMMAND_BYTES: usize = 48;
/// FRTS (boot) init command (`NVGspFwsec.hpp:157`, `NVGspControl.cpp:1486` default).
pub const INIT_COMMAND_FRTS: u32 = 0x15;
/// FWSEC-SB (unload) init command (`NVGspFwsec.hpp:157`, `NVGspControl.cpp:16758`).
pub const INIT_COMMAND_SB: u32 = 0x19;
/// `command.region.size4K` (`NVGspFwsec.hpp:155`).
pub const FRTS_REGION_SIZE_4K: u32 = 0x100;
/// `command.region.mediaType` (`NVGspFwsec.hpp:156`).
pub const FRTS_REGION_MEDIA_TYPE: u32 = 2;
/// `command.readVbios.flags` (`NVGspFwsec.hpp:151`).
pub const FRTS_READ_VBIOS_FLAGS: u32 = 2;

/// `struct FwsecDescV3` (`NVGspFwsec.hpp:8-15`), 44 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FwsecDescV3 {
    pub vdesc: u32,
    pub stored_size: u32,
    pub pkc_data_offset: u32,
    pub interface_offset: u32,
    pub imem_phys_base: u32,
    pub imem_load_size: u32,
    pub imem_virt_base: u32,
    pub dmem_phys_base: u32,
    pub dmem_load_size: u32,
    pub engine_id_mask: u16,
    pub ucode_id: u8,
    pub signature_count: u8,
    pub signature_versions: u16,
    pub reserved: u16,
}

const _: () = assert!(size_of::<FwsecDescV3>() == FWSEC_DESC_V3_BYTES);
const _: () = assert!(offset_of!(FwsecDescV3, engine_id_mask) == 36);
const _: () = assert!(offset_of!(FwsecDescV3, signature_versions) == 40);

impl FwsecDescV3 {
    /// Decode from little-endian bytes. `None` if fewer than 44 bytes.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..FWSEC_DESC_V3_BYTES)?;
        Some(Self {
            vdesc: u32_at(b, 0)?,
            stored_size: u32_at(b, 4)?,
            pkc_data_offset: u32_at(b, 8)?,
            interface_offset: u32_at(b, 12)?,
            imem_phys_base: u32_at(b, 16)?,
            imem_load_size: u32_at(b, 20)?,
            imem_virt_base: u32_at(b, 24)?,
            dmem_phys_base: u32_at(b, 28)?,
            dmem_load_size: u32_at(b, 32)?,
            engine_id_mask: u16_at(b, 36)?,
            ucode_id: *b.get(38)?,
            signature_count: *b.get(39)?,
            signature_versions: u16_at(b, 40)?,
            reserved: u16_at(b, 42)?,
        })
    }

    /// Encode into little-endian bytes. `false` if `out` is shorter than 44.
    pub fn encode(&self, out: &mut [u8]) -> bool {
        put_u32(out, 0, self.vdesc)
            && put_u32(out, 4, self.stored_size)
            && put_u32(out, 8, self.pkc_data_offset)
            && put_u32(out, 12, self.interface_offset)
            && put_u32(out, 16, self.imem_phys_base)
            && put_u32(out, 20, self.imem_load_size)
            && put_u32(out, 24, self.imem_virt_base)
            && put_u32(out, 28, self.dmem_phys_base)
            && put_u32(out, 32, self.dmem_load_size)
            && put_u16(out, 36, self.engine_id_mask)
            && put_u8(out, 38, self.ucode_id)
            && put_u8(out, 39, self.signature_count)
            && put_u16(out, 40, self.signature_versions)
            && put_u16(out, 42, self.reserved)
    }

    /// `(vdesc >> 8) & 0xff` (`NVGspFwsec.hpp:69`).
    pub fn version(&self) -> u32 {
        (self.vdesc >> 8) & 0xff
    }

    /// `vdesc >> 16` (`NVGspFwsec.hpp:70`), the declared descriptor length.
    pub fn declared_bytes(&self) -> u32 {
        self.vdesc >> 16
    }
}

/// `struct FwsecView` (`NVGspFwsec.hpp:16-21`) with borrows instead of pointers.
#[derive(Clone, Copy, Debug)]
pub struct FwsecView<'a> {
    pub desc: FwsecDescV3,
    /// `image` — `desc.stored_size` bytes.
    pub image: &'a [u8],
    /// `signatures` — starts right after the 44-byte descriptor
    /// (`NVGspFwsec.hpp:80`).
    pub signatures: &'a [u8],
    /// `signatureSize`, always `FWSEC_SIGNATURE_BYTES` (`NVGspFwsec.hpp:80`).
    pub signature_size: u32,
}

/// Failure kinds of [`parse_fwsec_v3`], one per `return false` in
/// `NVGspFwsec.hpp:65-77`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FwsecParseError {
    /// `!descriptor || !image || !out || descriptorBytes < sizeof(FwsecDescV3)`
    DescriptorTooShort { bytes: usize },
    /// `version != 3`
    BadVersion { version: u32 },
    /// `declaredBytes != descriptorBytes`
    DeclaredBytesMismatch { declared: u32, actual: u64 },
    /// `desc.storedSize != imageBytes`
    StoredSizeMismatch { declared: u32, actual: u64 },
    /// `!desc.signatureCount`
    NoSignatures,
    /// `descriptorBytes != sizeof(desc) + signatureCount * 384`
    SignatureTableSizeMismatch { expected: u64, actual: u64 },
    /// `desc.imemLoadSize > imageBytes`
    ImemExceedsImage { imem: u32, image: u64 },
    /// `desc.dmemLoadSize > imageBytes - desc.imemLoadSize`
    DmemExceedsImage { dmem: u32, remaining: u64 },
    /// `desc.pkcDataOffset > desc.dmemLoadSize`
    PkcOffsetBeyondDmem { pkc: u32, dmem: u32 },
    /// `384 > desc.dmemLoadSize - desc.pkcDataOffset`
    PkcSignatureBeyondDmem { pkc: u32, dmem: u32 },
    /// `desc.interfaceOffset >= desc.dmemLoadSize`
    InterfaceOffsetBeyondDmem { interface: u32, dmem: u32 },
    /// `desc.ucodeId == 0`
    UcodeIdZero,
}

impl core::fmt::Display for FwsecParseError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for FwsecParseError {}

/// `parseFwsecV3` (`NVGspFwsec.hpp:62-82`).
///
/// `descriptor` is the whole descriptor block (its length is the C++
/// `descriptorBytes`); `image` is the firmware payload that follows it.
pub fn parse_fwsec_v3<'a>(
    descriptor: &'a [u8],
    image: &'a [u8],
) -> Result<FwsecView<'a>, FwsecParseError> {
    if descriptor.len() < FWSEC_DESC_V3_BYTES {
        return Err(FwsecParseError::DescriptorTooShort {
            bytes: descriptor.len(),
        });
    }
    let desc = FwsecDescV3::decode(descriptor).ok_or(FwsecParseError::DescriptorTooShort {
        bytes: descriptor.len(),
    })?;
    if desc.version() != FWSEC_VERSION {
        return Err(FwsecParseError::BadVersion {
            version: desc.version(),
        });
    }
    if u64::from(desc.declared_bytes()) != descriptor.len() as u64 {
        return Err(FwsecParseError::DeclaredBytesMismatch {
            declared: desc.declared_bytes(),
            actual: descriptor.len() as u64,
        });
    }
    if u64::from(desc.stored_size) != image.len() as u64 {
        return Err(FwsecParseError::StoredSizeMismatch {
            declared: desc.stored_size,
            actual: image.len() as u64,
        });
    }
    if desc.signature_count == 0 {
        return Err(FwsecParseError::NoSignatures);
    }
    let expected = FWSEC_DESC_V3_BYTES as u64
        + u64::from(desc.signature_count) * u64::from(FWSEC_SIGNATURE_BYTES);
    if descriptor.len() as u64 != expected {
        return Err(FwsecParseError::SignatureTableSizeMismatch {
            expected,
            actual: descriptor.len() as u64,
        });
    }
    let image_bytes = image.len() as u64;
    if u64::from(desc.imem_load_size) > image_bytes {
        return Err(FwsecParseError::ImemExceedsImage {
            imem: desc.imem_load_size,
            image: image_bytes,
        });
    }
    let remaining = image_bytes - u64::from(desc.imem_load_size);
    if u64::from(desc.dmem_load_size) > remaining {
        return Err(FwsecParseError::DmemExceedsImage {
            dmem: desc.dmem_load_size,
            remaining,
        });
    }
    if desc.pkc_data_offset > desc.dmem_load_size {
        return Err(FwsecParseError::PkcOffsetBeyondDmem {
            pkc: desc.pkc_data_offset,
            dmem: desc.dmem_load_size,
        });
    }
    if u64::from(FWSEC_SIGNATURE_BYTES) > u64::from(desc.dmem_load_size - desc.pkc_data_offset) {
        return Err(FwsecParseError::PkcSignatureBeyondDmem {
            pkc: desc.pkc_data_offset,
            dmem: desc.dmem_load_size,
        });
    }
    if desc.interface_offset >= desc.dmem_load_size {
        return Err(FwsecParseError::InterfaceOffsetBeyondDmem {
            interface: desc.interface_offset,
            dmem: desc.dmem_load_size,
        });
    }
    if desc.ucode_id == 0 {
        return Err(FwsecParseError::UcodeIdZero);
    }
    Ok(FwsecView {
        desc,
        image,
        signatures: &descriptor[FWSEC_DESC_V3_BYTES..],
        signature_size: FWSEC_SIGNATURE_BYTES,
    })
}

/// Index of the fuse-selected signature plus its bytes.
///
/// `fwsecSignatureForFuse` (`NVGspFwsec.hpp:84-93`). Returns `None` when
/// `fuseVersion >= 16`, the fuse bit is not set, or the computed index is out
/// of range.
pub fn fwsec_signature_for_fuse_index<'a>(
    view: &FwsecView<'a>,
    fuse_version: u32,
) -> Option<(u32, &'a [u8])> {
    if fuse_version >= 16 || (view.desc.signature_versions & (1u16 << fuse_version)) == 0 {
        return None;
    }
    let mut index = 0u32;
    for bit in 0..fuse_version {
        if (view.desc.signature_versions & (1u16 << bit)) != 0 {
            index += 1;
        }
    }
    if index >= u32::from(view.desc.signature_count) {
        return None;
    }
    let start = index as usize * view.signature_size as usize;
    let end = start.checked_add(view.signature_size as usize)?;
    Some((index, view.signatures.get(start..end)?))
}

/// `fwsecSignatureForFuse` pointer form (`NVGspFwsec.hpp:84-93`).
pub fn fwsec_signature_for_fuse<'a>(view: &FwsecView<'a>, fuse_version: u32) -> Option<&'a [u8]> {
    fwsec_signature_for_fuse_index(view, fuse_version).map(|(_, bytes)| bytes)
}

/// `struct FwsecPatchInfo` (`NVGspFwsec.hpp:50-53`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FwsecPatchInfo {
    pub selected_signature: u32,
    pub signature_offset: u32,
    pub interface_offset: u32,
    pub mapper_offset: u32,
    pub command_offset: u32,
}

/// Failure kinds of [`patch_fwsec_frts`], one per `return false` in
/// `NVGspFwsec.hpp:102-146`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FwsecPatchError {
    /// `!output`
    NoOutput,
    /// `outputBytes < view.desc.storedSize`
    OutputTooSmall { output: u64, need: u32 },
    /// `view.image` is shorter than `desc.storedSize` (a view built by hand
    /// rather than by [`parse_fwsec_v3`]); the C++ would read out of bounds.
    ImageTooShort { image: u64, stored: u32 },
    /// `(frtsOffset & 4095)`
    FrtsNotPageAligned { frts_offset: u64 },
    /// `(frtsOffset >> 12) > UINT32_MAX`
    FrtsPageIndexOverflow { frts_offset: u64 },
    /// `imemLoadSize > storedSize`
    ImemExceedsStored { imem: u32, stored: u32 },
    /// `dmemLoadSize > storedSize - imemLoadSize`
    DmemExceedsStored { dmem: u32, remaining: u32 },
    /// No signature for this fuse (`!signature`).
    NoSignatureForFuse { fuse_version: u32 },
    /// `pkcDataOffset > dmemBytes`
    PkcOffsetBeyondDmem { pkc: u32, dmem: u32 },
    /// `signatureSize > dmemBytes - pkcDataOffset`
    SignatureBeyondDmem { size: u32, remaining: u32 },
    /// `interfaceOffset > dmemBytes`
    InterfaceOffsetBeyondDmem { interface: u32, dmem: u32 },
    /// `sizeof(FalconAppInterfaceHeaderV1) > dmemBytes - interfaceOffset`
    AppHeaderBeyondDmem { interface: u32, dmem: u32 },
    /// `header.version != 1 || headerSize != 4 || entrySize != 8 || entryCount < 2`
    BadAppInterfaceHeader {
        version: u8,
        header_size: u8,
        entry_size: u8,
        entry_count: u8,
    },
    /// `entriesOffset > dmemBytes || entriesBytes > dmemBytes - entriesOffset`
    AppEntriesBeyondDmem { offset: u64, bytes: u64, dmem: u32 },
    /// `mapperOffset == UINT32_MAX` — no entry with id 4.
    MissingDmemMapper,
    /// `mapperOffset > dmemBytes || sizeof(FalconDmemMapperV3) > dmemBytes - mapperOffset`
    MapperBeyondDmem { offset: u32, dmem: u32 },
    /// `signature != 0x50414d44 || version != 3 || size < 64`
    BadDmemMapper {
        signature: u32,
        version: u16,
        size: u16,
    },
    /// `cmdInBufferSize < sizeof(FwsecFrtsCommand)`
    CmdInBufferTooSmall { size: u32 },
    /// `cmdInBufferOffset > dmemBytes || sizeof(FwsecFrtsCommand) > dmemBytes - offset`
    CmdInBufferBeyondDmem { offset: u32, dmem: u32 },
}

impl core::fmt::Display for FwsecPatchError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for FwsecPatchError {}

/// `struct FalconDmemMapperV3` (`NVGspFwsec.hpp:28-37`), 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FalconDmemMapperV3 {
    pub signature: u32,
    pub version: u16,
    pub size: u16,
    pub cmd_in_buffer_offset: u32,
    pub cmd_in_buffer_size: u32,
    pub cmd_out_buffer_offset: u32,
    pub cmd_out_buffer_size: u32,
    pub nvf_image_data_buffer_offset: u32,
    pub nvf_image_data_buffer_size: u32,
    pub printf_buffer_header: u32,
    pub ucode_build_timestamp: u32,
    pub ucode_signature: u32,
    pub init_command: u32,
    pub ucode_feature: u32,
    pub ucode_command_mask0: u32,
    pub ucode_command_mask1: u32,
    pub multi_target_table: u32,
}

const _: () = assert!(size_of::<FalconDmemMapperV3>() == DMEM_MAPPER_V3_BYTES);

impl FalconDmemMapperV3 {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..DMEM_MAPPER_V3_BYTES)?;
        Some(Self {
            signature: u32_at(b, 0)?,
            version: u16_at(b, 4)?,
            size: u16_at(b, 6)?,
            cmd_in_buffer_offset: u32_at(b, 8)?,
            cmd_in_buffer_size: u32_at(b, 12)?,
            cmd_out_buffer_offset: u32_at(b, 16)?,
            cmd_out_buffer_size: u32_at(b, 20)?,
            nvf_image_data_buffer_offset: u32_at(b, 24)?,
            nvf_image_data_buffer_size: u32_at(b, 28)?,
            printf_buffer_header: u32_at(b, 32)?,
            ucode_build_timestamp: u32_at(b, 36)?,
            ucode_signature: u32_at(b, 40)?,
            init_command: u32_at(b, 44)?,
            ucode_feature: u32_at(b, 48)?,
            ucode_command_mask0: u32_at(b, 52)?,
            ucode_command_mask1: u32_at(b, 56)?,
            multi_target_table: u32_at(b, 60)?,
        })
    }

    pub fn encode(&self, out: &mut [u8]) -> bool {
        put_u32(out, 0, self.signature)
            && put_u16(out, 4, self.version)
            && put_u16(out, 6, self.size)
            && put_u32(out, 8, self.cmd_in_buffer_offset)
            && put_u32(out, 12, self.cmd_in_buffer_size)
            && put_u32(out, 16, self.cmd_out_buffer_offset)
            && put_u32(out, 20, self.cmd_out_buffer_size)
            && put_u32(out, 24, self.nvf_image_data_buffer_offset)
            && put_u32(out, 28, self.nvf_image_data_buffer_size)
            && put_u32(out, 32, self.printf_buffer_header)
            && put_u32(out, 36, self.ucode_build_timestamp)
            && put_u32(out, 40, self.ucode_signature)
            && put_u32(out, 44, self.init_command)
            && put_u32(out, 48, self.ucode_feature)
            && put_u32(out, 52, self.ucode_command_mask0)
            && put_u32(out, 56, self.ucode_command_mask1)
            && put_u32(out, 60, self.multi_target_table)
    }
}

/// `struct FwsecReadVbiosDesc` (`NVGspFwsec.hpp:38-42`), 24 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FwsecReadVbiosDesc {
    pub version: u32,
    pub size: u32,
    pub gfw_image_offset: u64,
    pub gfw_image_size: u32,
    pub flags: u32,
}

const _: () = assert!(size_of::<FwsecReadVbiosDesc>() == FRTS_READ_VBIOS_BYTES);
const _: () = assert!(offset_of!(FwsecReadVbiosDesc, gfw_image_offset) == 8);

impl FwsecReadVbiosDesc {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..FRTS_READ_VBIOS_BYTES)?;
        Some(Self {
            version: u32_at(b, 0)?,
            size: u32_at(b, 4)?,
            gfw_image_offset: crate::util::u64_at(b, 8)?,
            gfw_image_size: u32_at(b, 16)?,
            flags: u32_at(b, 20)?,
        })
    }

    pub fn encode(&self, out: &mut [u8]) -> bool {
        put_u32(out, 0, self.version)
            && put_u32(out, 4, self.size)
            && crate::util::put_u64(out, 8, self.gfw_image_offset)
            && put_u32(out, 16, self.gfw_image_size)
            && put_u32(out, 20, self.flags)
    }
}

/// `struct FwsecFrtsRegionDesc` (`NVGspFwsec.hpp:43-45`), 20 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FwsecFrtsRegionDesc {
    pub version: u32,
    pub size: u32,
    pub offset4_k: u32,
    pub size4_k: u32,
    pub media_type: u32,
}

const _: () = assert!(size_of::<FwsecFrtsRegionDesc>() == FRTS_REGION_BYTES);

/// `struct FwsecFrtsCommand` (`NVGspFwsec.hpp:46-49`), 48 bytes including the
/// 4-byte tail padding implied by the 8-byte `gfwImageOffset` alignment.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FwsecFrtsCommand {
    pub read_vbios: FwsecReadVbiosDesc,
    pub region: FwsecFrtsRegionDesc,
}

const _: () = assert!(size_of::<FwsecFrtsCommand>() == FRTS_COMMAND_BYTES);
const _: () = assert!(offset_of!(FwsecFrtsCommand, region) == 24);

impl FwsecFrtsCommand {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..FRTS_COMMAND_BYTES)?;
        Some(Self {
            read_vbios: FwsecReadVbiosDesc::decode(b)?,
            region: FwsecFrtsRegionDesc {
                version: u32_at(b, 24)?,
                size: u32_at(b, 28)?,
                offset4_k: u32_at(b, 32)?,
                size4_k: u32_at(b, 36)?,
                media_type: u32_at(b, 40)?,
            },
        })
    }

    pub fn encode(&self, out: &mut [u8]) -> bool {
        self.read_vbios.encode(out)
            && put_u32(out, 24, self.region.version)
            && put_u32(out, 28, self.region.size)
            && put_u32(out, 32, self.region.offset4_k)
            && put_u32(out, 36, self.region.size4_k)
            && put_u32(out, 40, self.region.media_type)
            && put_u32(out, 44, 0)
    }
}

/// `patchFwsecFrts` (`NVGspFwsec.hpp:98-173`).
///
/// Copies `view.image` into `output`, patches the fuse-selected RSA-3K
/// signature into DMEM, selects `init_command` in the DMEM mapper and (only for
/// `INIT_COMMAND_FRTS`) writes the 48-byte FRTS command into `cmd_in_buffer`.
//
// The parameter list mirrors the C++ signature; grouping them would hide the
// one-for-one correspondence this port is about.
#[allow(clippy::too_many_arguments)]
pub fn patch_fwsec_frts(
    view: &FwsecView<'_>,
    fuse_version: u32,
    frts_offset: u64,
    output: &mut [u8],
    init_command: u32,
) -> Result<FwsecPatchInfo, FwsecPatchError> {
    if (output.len() as u64) < u64::from(view.desc.stored_size) {
        return Err(FwsecPatchError::OutputTooSmall {
            output: output.len() as u64,
            need: view.desc.stored_size,
        });
    }
    if (view.image.len() as u64) < u64::from(view.desc.stored_size) {
        return Err(FwsecPatchError::ImageTooShort {
            image: view.image.len() as u64,
            stored: view.desc.stored_size,
        });
    }
    if frts_offset & 4095 != 0 {
        return Err(FwsecPatchError::FrtsNotPageAligned { frts_offset });
    }
    if (frts_offset >> 12) > u64::from(u32::MAX) {
        return Err(FwsecPatchError::FrtsPageIndexOverflow { frts_offset });
    }
    if view.desc.imem_load_size > view.desc.stored_size {
        return Err(FwsecPatchError::ImemExceedsStored {
            imem: view.desc.imem_load_size,
            stored: view.desc.stored_size,
        });
    }
    if view.desc.dmem_load_size > view.desc.stored_size - view.desc.imem_load_size {
        return Err(FwsecPatchError::DmemExceedsStored {
            dmem: view.desc.dmem_load_size,
            remaining: view.desc.stored_size - view.desc.imem_load_size,
        });
    }
    let (selected, signature) = fwsec_signature_for_fuse_index(view, fuse_version)
        .ok_or(FwsecPatchError::NoSignatureForFuse { fuse_version })?;

    output[..view.desc.stored_size as usize].copy_from_slice(view.image);
    let imem = view.desc.imem_load_size as usize;
    let dmem_bytes = view.desc.dmem_load_size;
    let dmem = &mut output[imem..imem + dmem_bytes as usize];

    if view.desc.pkc_data_offset > dmem_bytes {
        return Err(FwsecPatchError::PkcOffsetBeyondDmem {
            pkc: view.desc.pkc_data_offset,
            dmem: dmem_bytes,
        });
    }
    if view.signature_size > dmem_bytes - view.desc.pkc_data_offset {
        return Err(FwsecPatchError::SignatureBeyondDmem {
            size: view.signature_size,
            remaining: dmem_bytes - view.desc.pkc_data_offset,
        });
    }
    if view.desc.interface_offset > dmem_bytes {
        return Err(FwsecPatchError::InterfaceOffsetBeyondDmem {
            interface: view.desc.interface_offset,
            dmem: dmem_bytes,
        });
    }
    if APP_INTERFACE_HEADER_BYTES as u32 > dmem_bytes - view.desc.interface_offset {
        return Err(FwsecPatchError::AppHeaderBeyondDmem {
            interface: view.desc.interface_offset,
            dmem: dmem_bytes,
        });
    }

    let interface = view.desc.interface_offset as usize;
    let header = &dmem[interface..interface + APP_INTERFACE_HEADER_BYTES];
    let (header_version, header_size, entry_size, entry_count) =
        (header[0], header[1], header[2], header[3]);
    if header_version != 1
        || u32::from(header_size) != APP_INTERFACE_HEADER_BYTES as u32
        || u32::from(entry_size) != APP_INTERFACE_ENTRY_BYTES as u32
        || entry_count < 2
    {
        return Err(FwsecPatchError::BadAppInterfaceHeader {
            version: header_version,
            header_size,
            entry_size,
            entry_count,
        });
    }
    let entries_offset = u64::from(view.desc.interface_offset) + u64::from(header_size);
    let entries_bytes = u64::from(entry_count) * u64::from(entry_size);
    if entries_offset > u64::from(dmem_bytes)
        || entries_bytes > u64::from(dmem_bytes) - entries_offset
    {
        return Err(FwsecPatchError::AppEntriesBeyondDmem {
            offset: entries_offset,
            bytes: entries_bytes,
            dmem: dmem_bytes,
        });
    }

    let mut mapper_offset = u32::MAX;
    for index in 0..u32::from(entry_count) {
        let entry = (entries_offset + u64::from(index) * u64::from(entry_size)) as usize;
        let id = u32_at(dmem, entry).ok_or(FwsecPatchError::AppEntriesBeyondDmem {
            offset: entries_offset,
            bytes: entries_bytes,
            dmem: dmem_bytes,
        })?;
        if id == APP_INTERFACE_DMEM_MAPPER_ID {
            mapper_offset =
                u32_at(dmem, entry + 4).ok_or(FwsecPatchError::AppEntriesBeyondDmem {
                    offset: entries_offset,
                    bytes: entries_bytes,
                    dmem: dmem_bytes,
                })?;
        }
    }
    if mapper_offset == u32::MAX {
        return Err(FwsecPatchError::MissingDmemMapper);
    }
    if mapper_offset > dmem_bytes || DMEM_MAPPER_V3_BYTES as u32 > dmem_bytes - mapper_offset {
        return Err(FwsecPatchError::MapperBeyondDmem {
            offset: mapper_offset,
            dmem: dmem_bytes,
        });
    }

    let mapper_start = mapper_offset as usize;
    let mut mapper = FalconDmemMapperV3::decode(&dmem[mapper_start..]).ok_or(
        FwsecPatchError::MapperBeyondDmem {
            offset: mapper_offset,
            dmem: dmem_bytes,
        },
    )?;
    if mapper.signature != DMEM_MAPPER_SIGNATURE
        || mapper.version != DMEM_MAPPER_VERSION
        || u32::from(mapper.size) < DMEM_MAPPER_V3_BYTES as u32
    {
        return Err(FwsecPatchError::BadDmemMapper {
            signature: mapper.signature,
            version: mapper.version,
            size: mapper.size,
        });
    }
    if mapper.cmd_in_buffer_size < FRTS_COMMAND_BYTES as u32 {
        return Err(FwsecPatchError::CmdInBufferTooSmall {
            size: mapper.cmd_in_buffer_size,
        });
    }
    if mapper.cmd_in_buffer_offset > dmem_bytes
        || FRTS_COMMAND_BYTES as u32 > dmem_bytes - mapper.cmd_in_buffer_offset
    {
        return Err(FwsecPatchError::CmdInBufferBeyondDmem {
            offset: mapper.cmd_in_buffer_offset,
            dmem: dmem_bytes,
        });
    }

    let mut command = FwsecFrtsCommand::default();
    command.read_vbios.version = 1;
    command.read_vbios.size = FRTS_READ_VBIOS_BYTES as u32;
    command.read_vbios.flags = FRTS_READ_VBIOS_FLAGS;
    command.region.version = 1;
    command.region.size = FRTS_REGION_BYTES as u32;
    command.region.offset4_k = (frts_offset >> 12) as u32;
    command.region.size4_k = FRTS_REGION_SIZE_4K;
    command.region.media_type = FRTS_REGION_MEDIA_TYPE;
    // `NVGspFwsec.hpp:157-159`: 0x15 = FRTS (boot), 0x19 = SB (unload);
    // the SB command has no body, so only 0x15 writes the command block.
    mapper.init_command = init_command;

    let pkc = view.desc.pkc_data_offset as usize;
    dmem[pkc..pkc + view.signature_size as usize].copy_from_slice(signature);
    mapper.encode(&mut dmem[mapper_start..]);
    if init_command == INIT_COMMAND_FRTS {
        let mut body = [0u8; FRTS_COMMAND_BYTES];
        command.encode(&mut body);
        let cmd = mapper.cmd_in_buffer_offset as usize;
        dmem[cmd..cmd + FRTS_COMMAND_BYTES].copy_from_slice(&body);
    }
    Ok(FwsecPatchInfo {
        selected_signature: selected,
        signature_offset: view.desc.pkc_data_offset,
        interface_offset: view.desc.interface_offset,
        mapper_offset,
        command_offset: mapper.cmd_in_buffer_offset,
    })
}

/// `FwsecStaging::stage` failure codes (`NVGspFwsecStaging.hpp:13-41`).
///
/// Codes 1 and 2 are pure validation and are reproduced by
/// [`stage_checks`]. 3 (`allocate`), 4 (patch rejected) and 5 (`syncToDevice`)
/// are hardware/DMA results and stay at the driver boundary; [`stage_checks`]
/// never returns them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum FwsecStageFailure {
    /// `failure_ = 1`: already ready or `!view.desc.storedSize`.
    NoStoredSize = 1,
    /// `failure_ = 2`: misaligned or too small DMA image.
    DmaImageInvalid = 2,
    /// `failure_ = 3`: DMA allocation failed (deferred).
    Allocate = 3,
    /// `failure_ = 4`: `patchFwsecFrts` failed (surfaced as [`FwsecPatchError`]).
    Patch = 4,
    /// `failure_ = 5`: `syncToDevice` failed (deferred).
    Sync = 5,
}

/// Pure part of `FwsecStaging::stage` (`NVGspFwsecStaging.hpp:14-18`):
/// validate the view and the DMA image size, returning the effective
/// `dmaImageBytes` exactly as the C++ computes it (`storedSize` when zero,
/// `< storedSize` and `(dmaImageBytes & 255)` rejected). The rounding to
/// 4096 (`NVGspFwsecStaging.hpp:19`) is returned as `allocation` because the
/// caller owns the allocation.
pub fn stage_checks(
    view: &FwsecView<'_>,
    dma_image_bytes: u32,
    ready: bool,
) -> Result<FwsecStagingPlan, FwsecStageFailure> {
    if ready || view.desc.stored_size == 0 {
        return Err(FwsecStageFailure::NoStoredSize);
    }
    let dma = if dma_image_bytes == 0 {
        view.desc.stored_size
    } else {
        dma_image_bytes
    };
    if dma < view.desc.stored_size || dma & 255 != 0 {
        return Err(FwsecStageFailure::DmaImageInvalid);
    }
    Ok(FwsecStagingPlan {
        dma_image_bytes: dma,
        allocation: (u64::from(dma) + 4095) & !4095,
        imem_size: view.desc.imem_load_size,
        dmem_size: view.desc.dmem_load_size,
    })
}

/// Result of [`stage_checks`] (`NVGspFwsecStaging.hpp:19,43-46`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FwsecStagingPlan {
    pub dma_image_bytes: u32,
    /// `(size_t(dmaImageBytes) + 4095) & ~size_t(4095)`.
    pub allocation: u64,
    pub imem_size: u32,
    pub dmem_size: u32,
}
