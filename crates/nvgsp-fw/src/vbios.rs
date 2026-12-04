//! VBIOS PCI Data Structure / BIT / Falcon FWSEC walk.
//!
//! Source: `NVGspCore/NVGspVbios.hpp` (whole file, 141 lines), called from
//! `NVGspControl/NVGspControl.cpp:1458,16744,17216` with the 1 MiB PROM
//! snapshot (`kPromBytes = 0x100000`, `:60`).
//!
//! The C++ returns pointers that alias the caller-owned PROM snapshot; the
//! Rust view borrows the same slice, so every offset below is relative to the
//! ROM start exactly as in the C++.

use crate::fwsec::{FWSEC_DESC_V3_BYTES, FwsecDescV3, FwsecParseError, FwsecView, parse_fwsec_v3};
use crate::util::{u16_at, u32_at};

/// Minimum accepted ROM (`romSize < 512`, `NVGspVbios.hpp:29`).
pub const MIN_ROM_BYTES: u64 = 512;
/// Maximum accepted ROM, `UINT32_MAX` (`NVGspVbios.hpp:29`).
pub const MAX_ROM_BYTES: u64 = u32::MAX as u64;
/// Maximum chained images (`image < 32`, `NVGspVbios.hpp:33`).
pub const MAX_IMAGES: u32 = 32;
/// `PCIR` offset inside the image header (`NVGspVbios.hpp:35`).
pub const PCIR_POINTER_OFFSET: usize = 0x18;
/// `sizeof(PCIR)` used for the range check (`NVGspVbios.hpp:36`).
pub const PCIR_BYTES: u64 = 24;
/// `imageBlocks` offset (`NVGspVbios.hpp:42`).
pub const PCIR_IMAGE_BLOCKS_OFFSET: usize = 16;
/// `codeType` offset (`NVGspVbios.hpp:44`).
pub const PCIR_CODE_TYPE_OFFSET: usize = 20;
/// `indicator` offset, bit 7 = last image (`NVGspVbios.hpp:45`).
pub const PCIR_INDICATOR_OFFSET: usize = 21;
/// `NPDE` pointer offset (`NVGspVbios.hpp:46`).
pub const PCIR_NPDE_OFFSET: usize = 10;
/// `NPDE` revision offset (`NVGspVbios.hpp:51`).
pub const NPDE_REVISION_OFFSET: usize = 4;
/// `NPDE` length offset (`NVGspVbios.hpp:52`).
pub const NPDE_LENGTH_OFFSET: usize = 6;
/// `NPDE` sub-block count offset (`NVGspVbios.hpp:54`).
pub const NPDE_SUBBLOCKS_OFFSET: usize = 8;
/// `NPDE` indicator offset (`NVGspVbios.hpp:55`).
pub const NPDE_INDICATOR_OFFSET: usize = 10;
/// Accepted `NPDE` revisions (`NVGspVbios.hpp:53`).
pub const NPDE_REVISIONS: [u16; 2] = [0x100, 0x101];
/// Code type of the base image (`NVGspVbios.hpp:64`).
pub const CODE_TYPE_BASE: u8 = 0;
/// Code type of the extension image (`NVGspVbios.hpp:65`).
pub const CODE_TYPE_EXTENSION: u8 = 0xE0;
/// PROM block size (`NVGspVbios.hpp:60`).
pub const BLOCK_BYTES: u64 = 512;
/// BIT signature (`NVGspVbios.hpp:75-77`).
pub const BIT_SIGNATURE: [u8; 6] = [0xff, 0xb8, b'B', b'I', b'T', 0];
/// BIT header size offset (`NVGspVbios.hpp:79`).
pub const BIT_HEADER_SIZE_OFFSET: usize = 8;
/// BIT token size offset (`NVGspVbios.hpp:87`).
pub const BIT_TOKEN_SIZE_OFFSET: usize = 9;
/// BIT token count offset (`NVGspVbios.hpp:88`).
pub const BIT_TOKEN_COUNT_OFFSET: usize = 10;
/// Valid BIT token sizes (`NVGspVbios.hpp:89`).
pub const BIT_TOKEN_SIZES: [u8; 2] = [6, 8];
/// Falcon data token id (`NVGspVbios.hpp:99`).
pub const BIT_TOKEN_FALCON_DATA: u8 = 0x70;
/// Falcon data token version (`NVGspVbios.hpp:99`).
pub const BIT_TOKEN_FALCON_VERSION: u8 = 2;
/// Falcon table version (`NVGspVbios.hpp:107`).
pub const FALCON_TABLE_VERSION: u8 = 1;
/// Minimum Falcon table header size (`NVGspVbios.hpp:107`).
pub const FALCON_TABLE_MIN_HEADER: u8 = 6;
/// Minimum Falcon table entry size (`NVGspVbios.hpp:107`).
pub const FALCON_TABLE_MIN_ENTRY: u8 = 6;
/// FWSEC descriptor entry id (`NVGspVbios.hpp:115`).
pub const FALCON_ENTRY_FWSEC_DESCRIPTOR: u8 = 0x85;
/// DMA image rounding (`NVGspVbios.hpp:130`).
pub const DMA_IMAGE_ALIGN: u32 = 256;

/// `VbiosFwsecView` (`NVGspVbios.hpp:7-12`).
#[derive(Clone, Copy, Debug)]
pub struct VbiosFwsecView<'a> {
    pub fwsec: FwsecView<'a>,
    pub bios_size: u32,
    pub expansion_offset: u32,
    pub bit_offset: u32,
    pub falcon_table_offset: u32,
    pub descriptor_offset: u32,
    pub dma_image_size: u32,
    pub target_id: u8,
}

/// `rangeWithin` (`NVGspVbios.hpp:14-16`).
#[inline]
pub fn range_within(offset: u64, size: u64, total: u64) -> bool {
    offset <= total && size <= total - offset
}

/// Failure kinds of [`parse_vbios_fwsec`], one per `return false` in
/// `NVGspVbios.hpp:29-135`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VbiosError {
    /// `romSize < 512`.
    RomTooSmall { bytes: u64 },
    /// `romSize > UINT32_MAX`.
    RomTooLarge { bytes: u64 },
    /// `!rangeWithin(current + 0x18, 2, romSize)`.
    PcirPointerOutOfRange { current: u32 },
    /// `!rangeWithin(pcir, 24, romSize)`.
    PcirOutOfRange { pcir: u64 },
    /// Neither `PCIR` nor `NPDS` at the computed offset.
    BadPcirSignature { pcir: u64 },
    /// `!size` or `!rangeWithin(current, size, romSize)` or
    /// `current + size > UINT32_MAX`.
    ImageOutOfRange {
        current: u32,
        size: u64,
        rom_size: u64,
    },
    /// Loop ended without the last-image indicator.
    NoLastImage,
    /// No image with `codeType == 0`.
    NoBaseImage,
    /// No image with `codeType == 0xe0`.
    NoExtensionImage,
    /// `extensionImage < baseSize`.
    ExtensionBeforeBase { extension: u32, base: u32 },
    /// No valid BIT header with a zero header checksum.
    NoBitHeader,
    /// `tokenSize != 6 && tokenSize != 8`.
    BadBitTokenSize { size: u8 },
    /// `!rangeWithin(token, tokenSize, biosSize)`.
    BitTokenOutOfRange { token: u64, size: u8 },
    /// No `0x70`/v2 Falcon data token, or its pointer is out of range.
    NoFalconDataToken,
    /// `!rangeWithin(expansion + readLe32(falconData), 6, biosSize)`.
    FalconTableOutOfRange { table: u64 },
    /// `version != 1 || headerSize < 6 || entrySize < 6`.
    BadFalconTable {
        version: u8,
        header_size: u8,
        entry_size: u8,
        count: u8,
    },
    /// `!rangeWithin(entry, 6, biosSize)`.
    FalconEntryOutOfRange { entry: u64 },
    /// `expansion + readLe32(entry + 2) > UINT32_MAX`.
    DescriptorOverflow { offset: u64 },
    /// No entry with id `0x85`, or its descriptor is out of range.
    NoFwsecDescriptor,
    /// `!rangeWithin(descriptor, descriptorSize, biosSize)`.
    DescriptorSizeOutOfRange {
        descriptor: u32,
        size: u32,
        bios_size: u32,
    },
    /// `dmaImageSize < storedSize` (u32 wrap) or the rounded range exceeds
    /// the ROM.
    DmaImageRange {
        descriptor: u32,
        dma_image_size: u32,
        stored_size: u32,
        bios_size: u32,
    },
    /// `parseFwsecV3` rejected the descriptor/image pair.
    Fwsec(FwsecParseError),
}

impl core::fmt::Display for VbiosError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for VbiosError {}

/// `parseVbiosFwsec` (`NVGspVbios.hpp:27-139`).
pub fn parse_vbios_fwsec(rom: &[u8]) -> Result<VbiosFwsecView<'_>, VbiosError> {
    let rom_size = rom.len() as u64;
    if rom_size < MIN_ROM_BYTES {
        return Err(VbiosError::RomTooSmall { bytes: rom_size });
    }
    if rom_size > MAX_ROM_BYTES {
        return Err(VbiosError::RomTooLarge { bytes: rom_size });
    }

    let mut current: u32 = 0;
    let mut base_size: u32 = 0;
    let mut extension_image: u32 = 0;
    let mut bios_size: u32 = 0;
    let mut last = false;
    for _image in 0..MAX_IMAGES {
        if last {
            break;
        }
        if !range_within(u64::from(current) + 0x18, 2, rom_size) {
            return Err(VbiosError::PcirPointerOutOfRange { current });
        }
        let pcir_offset = u16_at(rom, current as usize + PCIR_POINTER_OFFSET)
            .ok_or(VbiosError::PcirPointerOutOfRange { current })?;
        let pcir64 = u64::from(current) + u64::from(pcir_offset);
        if !range_within(pcir64, PCIR_BYTES, rom_size) {
            return Err(VbiosError::PcirOutOfRange { pcir: pcir64 });
        }
        let pcir = pcir64 as usize;
        let is_pcir = rom[pcir] == b'P'
            && rom[pcir + 1] == b'C'
            && rom[pcir + 2] == b'I'
            && rom[pcir + 3] == b'R';
        let is_npds = rom[pcir] == b'N'
            && rom[pcir + 1] == b'P'
            && rom[pcir + 2] == b'D'
            && rom[pcir + 3] == b'S';
        if !is_pcir && !is_npds {
            return Err(VbiosError::BadPcirSignature { pcir: pcir64 });
        }
        let image_blocks = u16_at(rom, pcir + PCIR_IMAGE_BLOCKS_OFFSET)
            .ok_or(VbiosError::PcirOutOfRange { pcir: pcir64 })?;
        let mut sub_blocks = image_blocks;
        let code_type = rom[pcir + PCIR_CODE_TYPE_OFFSET];
        last = rom[pcir + PCIR_INDICATOR_OFFSET] & 0x80 != 0;
        let ext_pointer = u16_at(rom, pcir + PCIR_NPDE_OFFSET)
            .ok_or(VbiosError::PcirOutOfRange { pcir: pcir64 })?;
        let ext64 = (pcir64 + u64::from(ext_pointer) + 15) & !15u64;
        if range_within(ext64, 11, rom_size) {
            let ext = ext64 as usize;
            if rom[ext] == b'N'
                && rom[ext + 1] == b'P'
                && rom[ext + 2] == b'D'
                && rom[ext + 3] == b'E'
            {
                let revision = u16_at(rom, ext + NPDE_REVISION_OFFSET)
                    .ok_or(VbiosError::PcirOutOfRange { pcir: pcir64 })?;
                let length = u16_at(rom, ext + NPDE_LENGTH_OFFSET)
                    .ok_or(VbiosError::PcirOutOfRange { pcir: pcir64 })?;
                if NPDE_REVISIONS.contains(&revision) {
                    sub_blocks = u16_at(rom, ext + NPDE_SUBBLOCKS_OFFSET)
                        .ok_or(VbiosError::PcirOutOfRange { pcir: pcir64 })?;
                    if length >= 11 {
                        last = rom[ext + NPDE_INDICATOR_OFFSET] & 0x80 != 0;
                    } else if sub_blocks < image_blocks {
                        last = false;
                    }
                }
            }
        }
        let size = u64::from(sub_blocks) * BLOCK_BYTES;
        if size == 0
            || !range_within(u64::from(current), size, rom_size)
            || u64::from(current) + size > MAX_ROM_BYTES
        {
            return Err(VbiosError::ImageOutOfRange {
                current,
                size,
                rom_size,
            });
        }
        if base_size == 0 && code_type == CODE_TYPE_BASE {
            base_size = size as u32;
        }
        if extension_image == 0 && code_type == CODE_TYPE_EXTENSION {
            extension_image = current;
        }
        current += size as u32;
        bios_size = current;
    }
    if !last {
        return Err(VbiosError::NoLastImage);
    }
    if base_size == 0 {
        return Err(VbiosError::NoBaseImage);
    }
    if extension_image == 0 {
        return Err(VbiosError::NoExtensionImage);
    }
    if extension_image < base_size {
        return Err(VbiosError::ExtensionBeforeBase {
            extension: extension_image,
            base: base_size,
        });
    }
    let expansion = extension_image - base_size;

    let mut bit = u32::MAX;
    if bios_size >= 12 {
        for offset in 0..=bios_size - 12 {
            let at = offset as usize;
            if rom[at..at + 6] != BIT_SIGNATURE {
                continue;
            }
            let header_size = rom[at + BIT_HEADER_SIZE_OFFSET];
            if !range_within(
                u64::from(offset),
                u64::from(header_size),
                u64::from(bios_size),
            ) {
                continue;
            }
            let mut sum: u8 = 0;
            for index in 0..header_size as usize {
                sum = sum.wrapping_add(rom[at + index]);
            }
            if sum == 0 {
                bit = offset;
                break;
            }
        }
    }
    if bit == u32::MAX {
        return Err(VbiosError::NoBitHeader);
    }
    let bit_at = bit as usize;
    let header_size = rom[bit_at + BIT_HEADER_SIZE_OFFSET];
    let token_size = rom[bit_at + BIT_TOKEN_SIZE_OFFSET];
    let token_count = rom[bit_at + BIT_TOKEN_COUNT_OFFSET];
    if !BIT_TOKEN_SIZES.contains(&token_size) {
        return Err(VbiosError::BadBitTokenSize { size: token_size });
    }
    let mut falcon_data = u32::MAX;
    for index in 0..u32::from(token_count) {
        let token64 =
            u64::from(bit) + u64::from(header_size) + u64::from(index) * u64::from(token_size);
        if !range_within(token64, u64::from(token_size), u64::from(bios_size)) {
            return Err(VbiosError::BitTokenOutOfRange {
                token: token64,
                size: token_size,
            });
        }
        let token = token64 as usize;
        let id = rom[token];
        let version = rom[token + 1];
        let size = u16_at(rom, token + 2).ok_or(VbiosError::BitTokenOutOfRange {
            token: token64,
            size: token_size,
        })?;
        let pointer = if token_size == 6 {
            u32::from(
                u16_at(rom, token + 4).ok_or(VbiosError::BitTokenOutOfRange {
                    token: token64,
                    size: token_size,
                })?,
            )
        } else {
            u32_at(rom, token + 4).ok_or(VbiosError::BitTokenOutOfRange {
                token: token64,
                size: token_size,
            })?
        };
        if id == BIT_TOKEN_FALCON_DATA && version == BIT_TOKEN_FALCON_VERSION && size >= 4 {
            falcon_data = pointer;
            break;
        }
    }
    if falcon_data == u32::MAX || !range_within(u64::from(falcon_data), 4, u64::from(bios_size)) {
        return Err(VbiosError::NoFalconDataToken);
    }
    let falcon_head = u32_at(rom, falcon_data as usize).ok_or(VbiosError::NoFalconDataToken)?;
    let table64 = u64::from(expansion) + u64::from(falcon_head);
    if !range_within(table64, 6, u64::from(bios_size)) {
        return Err(VbiosError::FalconTableOutOfRange { table: table64 });
    }
    let table = table64 as usize;
    let version = rom[table];
    let table_header_size = rom[table + 1];
    let entry_size = rom[table + 2];
    let entry_count = rom[table + 3];
    if version != FALCON_TABLE_VERSION
        || table_header_size < FALCON_TABLE_MIN_HEADER
        || entry_size < FALCON_TABLE_MIN_ENTRY
    {
        return Err(VbiosError::BadFalconTable {
            version,
            header_size: table_header_size,
            entry_size,
            count: entry_count,
        });
    }

    let mut descriptor = u32::MAX;
    let mut target_id = 0u8;
    for index in 0..u32::from(entry_count) {
        let entry64 =
            table64 + u64::from(table_header_size) + u64::from(index) * u64::from(entry_size);
        if !range_within(entry64, 6, u64::from(bios_size)) {
            return Err(VbiosError::FalconEntryOutOfRange { entry: entry64 });
        }
        let entry = entry64 as usize;
        if rom[entry] == FALCON_ENTRY_FWSEC_DESCRIPTOR {
            target_id = rom[entry + 1];
            let head = u32_at(rom, entry + 2)
                .ok_or(VbiosError::FalconEntryOutOfRange { entry: entry64 })?;
            let desc64 = u64::from(expansion) + u64::from(head);
            if desc64 > u64::from(u32::MAX) {
                return Err(VbiosError::DescriptorOverflow { offset: desc64 });
            }
            descriptor = desc64 as u32;
            break;
        }
    }
    if descriptor == u32::MAX
        || !range_within(
            u64::from(descriptor),
            FWSEC_DESC_V3_BYTES as u64,
            u64::from(bios_size),
        )
    {
        return Err(VbiosError::NoFwsecDescriptor);
    }
    let desc = rom
        .get(descriptor as usize..)
        .and_then(FwsecDescV3::decode)
        .ok_or(VbiosError::NoFwsecDescriptor)?;
    let descriptor_size = desc.vdesc >> 16;
    if !range_within(
        u64::from(descriptor),
        u64::from(descriptor_size),
        u64::from(bios_size),
    ) {
        return Err(VbiosError::DescriptorSizeOutOfRange {
            descriptor,
            size: descriptor_size,
            bios_size,
        });
    }
    let image_offset = u64::from(descriptor) + u64::from(descriptor_size);
    let dma_image_size =
        desc.stored_size.wrapping_add(DMA_IMAGE_ALIGN - 1) & !(DMA_IMAGE_ALIGN - 1);
    if dma_image_size < desc.stored_size
        || !range_within(
            image_offset,
            u64::from(dma_image_size),
            u64::from(bios_size),
        )
    {
        return Err(VbiosError::DmaImageRange {
            descriptor,
            dma_image_size,
            stored_size: desc.stored_size,
            bios_size,
        });
    }
    let desc_start = descriptor as usize;
    let desc_end = desc_start + descriptor_size as usize;
    let image_start = image_offset as usize;
    let image_end =
        image_start
            .checked_add(desc.stored_size as usize)
            .ok_or(VbiosError::DmaImageRange {
                descriptor,
                dma_image_size,
                stored_size: desc.stored_size,
                bios_size,
            })?;
    let descriptor_bytes =
        rom.get(desc_start..desc_end)
            .ok_or(VbiosError::DescriptorSizeOutOfRange {
                descriptor,
                size: descriptor_size,
                bios_size,
            })?;
    let image_bytes = rom
        .get(image_start..image_end)
        .ok_or(VbiosError::DmaImageRange {
            descriptor,
            dma_image_size,
            stored_size: desc.stored_size,
            bios_size,
        })?;
    let fwsec = parse_fwsec_v3(descriptor_bytes, image_bytes).map_err(VbiosError::Fwsec)?;
    Ok(VbiosFwsecView {
        fwsec,
        bios_size,
        expansion_offset: expansion,
        bit_offset: bit,
        falcon_table_offset: table64 as u32,
        descriptor_offset: descriptor,
        dma_image_size,
        target_id,
    })
}
