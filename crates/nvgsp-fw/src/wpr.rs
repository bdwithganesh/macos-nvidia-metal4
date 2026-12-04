//! GSP WPR metadata layout, RISC-V boot descriptor, radix-tree planner and the
//! AD103 framebuffer layout planner.
//!
//! Source: `NVGspCore/NVGspAbi.hpp` (whole file, 123 lines),
//! `NVGspCore/NVGspBoot.hpp` (whole file, 101 lines) and
//! `NVGspCore/NVGspFbLayout.hpp` (whole file, 88 lines).
//!
//! `NVGspAbi.hpp` / `NVGspBoot.hpp` / `NVGspFbLayout.hpp` are outside the file
//! list in the lane brief but `WprMeta`, `radixLayout`, `BootUcodeDesc` and
//! `FbLayout` are required by it; both are quoted above and in
//! `docs/PORT-nvgsp-fw.md`.

use core::mem::{offset_of, size_of};

use crate::util::{put_u8, put_u16, put_u32, put_u64, u16_at, u32_at, u64_at};

/// `kWprMetaMagic` (`NVGspAbi.hpp:10`).
pub const WPR_META_MAGIC: u64 = 0xdc3a_ae21_371a_60b3;
/// `kWprMetaRevision` (`NVGspAbi.hpp:11`).
pub const WPR_META_REVISION: u64 = 1;
/// `kWprMetaVerified` (`NVGspAbi.hpp:12`) — the pre-verified marker; a first
/// normal boot writes 0 instead (`NVGspBoot.hpp:94-96`).
pub const WPR_META_VERIFIED: u64 = 0xa0a0_a0a0_a0a0_a0a0;
/// `kRadixPageSize` (`NVGspAbi.hpp:13`).
pub const RADIX_PAGE_SIZE: u64 = 4096;
/// `kRadixEntriesPerPage` (`NVGspAbi.hpp:14`).
pub const RADIX_ENTRIES_PER_PAGE: u64 = 512;
/// `kMiB` (`NVGspFbLayout.hpp:9`).
pub const MIB: u64 = 1 << 20;
/// `kGiB` (`NVGspFbLayout.hpp:10`).
pub const GIB: u64 = 1 << 30;
/// `sizeof(WprMeta)` (`NVGspAbi.hpp:58`).
pub const WPR_META_BYTES: usize = 256;
/// `sizeof(BootUcodeDesc)` (`NVGspBoot.hpp:20`).
pub const BOOT_UCODE_DESC_BYTES: usize = 84;
/// `desc.version == 5` (`NVGspBoot.hpp:37`).
pub const BOOT_UCODE_VERSION: u32 = 5;

/// `struct WprMeta` (`NVGspAbi.hpp:16-56`), 256 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WprMeta {
    pub magic: u64,
    pub revision: u64,
    pub sysmem_addr_of_radix3_elf: u64,
    pub size_of_radix3_elf: u64,
    pub sysmem_addr_of_bootloader: u64,
    pub size_of_bootloader: u64,
    pub bootloader_code_offset: u64,
    pub bootloader_data_offset: u64,
    pub bootloader_manifest_offset: u64,
    pub sysmem_addr_of_signature: u64,
    pub size_of_signature: u64,
    pub gsp_fw_rsvd_start: u64,
    pub non_wpr_heap_offset: u64,
    pub non_wpr_heap_size: u64,
    pub gsp_fw_wpr_start: u64,
    pub gsp_fw_heap_offset: u64,
    pub gsp_fw_heap_size: u64,
    pub gsp_fw_offset: u64,
    pub boot_bin_offset: u64,
    pub frts_offset: u64,
    pub frts_size: u64,
    pub gsp_fw_wpr_end: u64,
    pub fb_size: u64,
    pub vga_workspace_offset: u64,
    pub vga_workspace_size: u64,
    pub boot_count: u64,
    pub partition_rpc_addr: u64,
    pub partition_rpc_request_offset: u16,
    pub partition_rpc_reply_offset: u16,
    pub elf_code_offset: u32,
    pub elf_data_offset: u32,
    pub elf_code_size: u32,
    pub elf_data_size: u32,
    pub ls_ucode_version: u32,
    pub gsp_fw_heap_vf_partition_count: u8,
    pub flags: u8,
    pub padding: [u8; 2],
    pub pmu_reserved_size: u32,
    pub verified: u64,
}

const _: () = assert!(size_of::<WprMeta>() == WPR_META_BYTES);
const _: () = assert!(offset_of!(WprMeta, sysmem_addr_of_radix3_elf) == 16);
const _: () = assert!(offset_of!(WprMeta, sysmem_addr_of_bootloader) == 32);
const _: () = assert!(offset_of!(WprMeta, gsp_fw_wpr_start) == 112);
const _: () = assert!(offset_of!(WprMeta, gsp_fw_heap_size) == 128);
const _: () = assert!(offset_of!(WprMeta, boot_count) == 200);
const _: () = assert!(offset_of!(WprMeta, flags) == 241);
const _: () = assert!(offset_of!(WprMeta, verified) == 248);

impl WprMeta {
    /// Decode the 256-byte ABI image.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..WPR_META_BYTES)?;
        let mut padding = [0u8; 2];
        padding.copy_from_slice(b.get(242..244)?);
        Some(Self {
            magic: u64_at(b, 0)?,
            revision: u64_at(b, 8)?,
            sysmem_addr_of_radix3_elf: u64_at(b, 16)?,
            size_of_radix3_elf: u64_at(b, 24)?,
            sysmem_addr_of_bootloader: u64_at(b, 32)?,
            size_of_bootloader: u64_at(b, 40)?,
            bootloader_code_offset: u64_at(b, 48)?,
            bootloader_data_offset: u64_at(b, 56)?,
            bootloader_manifest_offset: u64_at(b, 64)?,
            sysmem_addr_of_signature: u64_at(b, 72)?,
            size_of_signature: u64_at(b, 80)?,
            gsp_fw_rsvd_start: u64_at(b, 88)?,
            non_wpr_heap_offset: u64_at(b, 96)?,
            non_wpr_heap_size: u64_at(b, 104)?,
            gsp_fw_wpr_start: u64_at(b, 112)?,
            gsp_fw_heap_offset: u64_at(b, 120)?,
            gsp_fw_heap_size: u64_at(b, 128)?,
            gsp_fw_offset: u64_at(b, 136)?,
            boot_bin_offset: u64_at(b, 144)?,
            frts_offset: u64_at(b, 152)?,
            frts_size: u64_at(b, 160)?,
            gsp_fw_wpr_end: u64_at(b, 168)?,
            fb_size: u64_at(b, 176)?,
            vga_workspace_offset: u64_at(b, 184)?,
            vga_workspace_size: u64_at(b, 192)?,
            boot_count: u64_at(b, 200)?,
            partition_rpc_addr: u64_at(b, 208)?,
            partition_rpc_request_offset: u16_at(b, 216)?,
            partition_rpc_reply_offset: u16_at(b, 218)?,
            elf_code_offset: u32_at(b, 220)?,
            elf_data_offset: u32_at(b, 224)?,
            elf_code_size: u32_at(b, 228)?,
            elf_data_size: u32_at(b, 232)?,
            ls_ucode_version: u32_at(b, 236)?,
            gsp_fw_heap_vf_partition_count: *b.get(240)?,
            flags: *b.get(241)?,
            padding,
            pmu_reserved_size: u32_at(b, 244)?,
            verified: u64_at(b, 248)?,
        })
    }

    /// Encode the 256-byte ABI image (little-endian, natural padding).
    pub fn write_to(&self, out: &mut [u8]) -> bool {
        put_u64(out, 0, self.magic)
            && put_u64(out, 8, self.revision)
            && put_u64(out, 16, self.sysmem_addr_of_radix3_elf)
            && put_u64(out, 24, self.size_of_radix3_elf)
            && put_u64(out, 32, self.sysmem_addr_of_bootloader)
            && put_u64(out, 40, self.size_of_bootloader)
            && put_u64(out, 48, self.bootloader_code_offset)
            && put_u64(out, 56, self.bootloader_data_offset)
            && put_u64(out, 64, self.bootloader_manifest_offset)
            && put_u64(out, 72, self.sysmem_addr_of_signature)
            && put_u64(out, 80, self.size_of_signature)
            && put_u64(out, 88, self.gsp_fw_rsvd_start)
            && put_u64(out, 96, self.non_wpr_heap_offset)
            && put_u64(out, 104, self.non_wpr_heap_size)
            && put_u64(out, 112, self.gsp_fw_wpr_start)
            && put_u64(out, 120, self.gsp_fw_heap_offset)
            && put_u64(out, 128, self.gsp_fw_heap_size)
            && put_u64(out, 136, self.gsp_fw_offset)
            && put_u64(out, 144, self.boot_bin_offset)
            && put_u64(out, 152, self.frts_offset)
            && put_u64(out, 160, self.frts_size)
            && put_u64(out, 168, self.gsp_fw_wpr_end)
            && put_u64(out, 176, self.fb_size)
            && put_u64(out, 184, self.vga_workspace_offset)
            && put_u64(out, 192, self.vga_workspace_size)
            && put_u64(out, 200, self.boot_count)
            && put_u64(out, 208, self.partition_rpc_addr)
            && put_u16(out, 216, self.partition_rpc_request_offset)
            && put_u16(out, 218, self.partition_rpc_reply_offset)
            && put_u32(out, 220, self.elf_code_offset)
            && put_u32(out, 224, self.elf_data_offset)
            && put_u32(out, 228, self.elf_code_size)
            && put_u32(out, 232, self.elf_data_size)
            && put_u32(out, 236, self.ls_ucode_version)
            && put_u8(out, 240, self.gsp_fw_heap_vf_partition_count)
            && put_u8(out, 241, self.flags)
            && put_u8(out, 242, self.padding[0])
            && put_u8(out, 243, self.padding[1])
            && put_u32(out, 244, self.pmu_reserved_size)
            && put_u64(out, 248, self.verified)
    }
}

/// `struct BootUcodeDesc` (`NVGspBoot.hpp:9-19`), 84 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootUcodeDesc {
    pub version: u32,
    pub bootloader_offset: u32,
    pub bootloader_size: u32,
    pub bootloader_param_offset: u32,
    pub bootloader_param_size: u32,
    pub riscv_elf_offset: u32,
    pub riscv_elf_size: u32,
    pub app_version: u32,
    pub manifest_offset: u32,
    pub manifest_size: u32,
    pub monitor_data_offset: u32,
    pub monitor_data_size: u32,
    pub monitor_code_offset: u32,
    pub monitor_code_size: u32,
    pub monitor_enabled: u32,
    pub swbrom_code_offset: u32,
    pub swbrom_code_size: u32,
    pub swbrom_data_offset: u32,
    pub swbrom_data_size: u32,
    pub fb_reserved_size: u32,
    pub signed_as_code: u32,
}

const _: () = assert!(size_of::<BootUcodeDesc>() == BOOT_UCODE_DESC_BYTES);
const _: () = assert!(offset_of!(BootUcodeDesc, manifest_offset) == 32);
const _: () = assert!(offset_of!(BootUcodeDesc, monitor_code_offset) == 48);

impl BootUcodeDesc {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..BOOT_UCODE_DESC_BYTES)?;
        Some(Self {
            version: u32_at(b, 0)?,
            bootloader_offset: u32_at(b, 4)?,
            bootloader_size: u32_at(b, 8)?,
            bootloader_param_offset: u32_at(b, 12)?,
            bootloader_param_size: u32_at(b, 16)?,
            riscv_elf_offset: u32_at(b, 20)?,
            riscv_elf_size: u32_at(b, 24)?,
            app_version: u32_at(b, 28)?,
            manifest_offset: u32_at(b, 32)?,
            manifest_size: u32_at(b, 36)?,
            monitor_data_offset: u32_at(b, 40)?,
            monitor_data_size: u32_at(b, 44)?,
            monitor_code_offset: u32_at(b, 48)?,
            monitor_code_size: u32_at(b, 52)?,
            monitor_enabled: u32_at(b, 56)?,
            swbrom_code_offset: u32_at(b, 60)?,
            swbrom_code_size: u32_at(b, 64)?,
            swbrom_data_offset: u32_at(b, 68)?,
            swbrom_data_size: u32_at(b, 72)?,
            fb_reserved_size: u32_at(b, 76)?,
            signed_as_code: u32_at(b, 80)?,
        })
    }

    pub fn write_to(&self, out: &mut [u8]) -> bool {
        put_u32(out, 0, self.version)
            && put_u32(out, 4, self.bootloader_offset)
            && put_u32(out, 8, self.bootloader_size)
            && put_u32(out, 12, self.bootloader_param_offset)
            && put_u32(out, 16, self.bootloader_param_size)
            && put_u32(out, 20, self.riscv_elf_offset)
            && put_u32(out, 24, self.riscv_elf_size)
            && put_u32(out, 28, self.app_version)
            && put_u32(out, 32, self.manifest_offset)
            && put_u32(out, 36, self.manifest_size)
            && put_u32(out, 40, self.monitor_data_offset)
            && put_u32(out, 44, self.monitor_data_size)
            && put_u32(out, 48, self.monitor_code_offset)
            && put_u32(out, 52, self.monitor_code_size)
            && put_u32(out, 56, self.monitor_enabled)
            && put_u32(out, 60, self.swbrom_code_offset)
            && put_u32(out, 64, self.swbrom_code_size)
            && put_u32(out, 68, self.swbrom_data_offset)
            && put_u32(out, 72, self.swbrom_data_size)
            && put_u32(out, 76, self.fb_reserved_size)
            && put_u32(out, 80, self.signed_as_code)
    }
}

/// `struct BootDma` (`NVGspBoot.hpp:24-29`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootDma {
    pub radix_root: u64,
    pub bootloader: u64,
    pub signature: u64,
    pub signature_bytes: u64,
}

/// `struct FbLayout` (`NVGspFbLayout.hpp:12-27`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FbLayout {
    pub fb_size: u64,
    pub vga_workspace_offset: u64,
    pub vga_workspace_size: u64,
    pub gsp_fw_wpr_end: u64,
    pub frts_offset: u64,
    pub frts_size: u64,
    pub boot_bin_offset: u64,
    pub gsp_fw_offset: u64,
    pub gsp_fw_heap_offset: u64,
    pub gsp_fw_heap_size: u64,
    pub gsp_fw_wpr_start: u64,
    pub non_wpr_heap_offset: u64,
    pub non_wpr_heap_size: u64,
    pub gsp_fw_rsvd_start: u64,
}

const _: () = assert!(size_of::<FbLayout>() == 14 * 8);

/// `struct RadixLayout` (`NVGspAbi.hpp:67-72`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RadixLayout {
    pub pages: [u64; 4],
    pub offset: [u64; 4],
    pub table_bytes: u64,
    pub padded_data_bytes: u64,
}

const _: () = assert!(size_of::<RadixLayout>() == 80);

/// `alignDown` (`NVGspFbLayout.hpp:29-31`).
#[inline]
pub fn align_down(value: u64, alignment: u64) -> u64 {
    value & !(alignment - 1)
}

/// `alignUp` (`NVGspFbLayout.hpp:33-35`), including the C++ unsigned wraparound.
#[inline]
pub fn align_up(value: u64, alignment: u64) -> u64 {
    value.wrapping_add(alignment - 1) & !(alignment - 1)
}

/// `imageRange` (`NVGspBoot.hpp:31-33`).
#[inline]
pub fn image_range(offset: u64, size: u64, image_bytes: u64) -> bool {
    size != 0 && offset <= image_bytes && size <= image_bytes - offset
}

/// Failure kinds of [`valid_boot_ucode_desc`] (`NVGspBoot.hpp:35-44`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootUcodeDescError {
    /// `desc.version != 5`.
    BadVersion { version: u32 },
    /// `desc.monitorEnabled != 1`.
    MonitorDisabled { enabled: u32 },
    /// `imageRange(desc.bootloaderOffset, desc.bootloaderSize, imageBytes)`.
    BootloaderRange {
        offset: u32,
        size: u32,
        image_bytes: u64,
    },
    /// `imageRange(desc.bootloaderParamOffset, desc.bootloaderParamSize, ...)`.
    BootloaderParamRange {
        offset: u32,
        size: u32,
        image_bytes: u64,
    },
    /// `imageRange(desc.manifestOffset, desc.manifestSize, ...)`.
    ManifestRange {
        offset: u32,
        size: u32,
        image_bytes: u64,
    },
    /// `imageRange(desc.monitorDataOffset, desc.monitorDataSize, ...)`.
    MonitorDataRange {
        offset: u32,
        size: u32,
        image_bytes: u64,
    },
    /// `imageRange(desc.monitorCodeOffset, desc.monitorCodeSize, ...)`.
    MonitorCodeRange {
        offset: u32,
        size: u32,
        image_bytes: u64,
    },
    /// `desc.fbReservedSize != imageBytes`.
    FbReservedSizeMismatch { declared: u32, image_bytes: u64 },
}

impl core::fmt::Display for BootUcodeDescError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for BootUcodeDescError {}

/// `validBootUcodeDesc` (`NVGspBoot.hpp:35-44`).
pub fn valid_boot_ucode_desc(
    desc: &BootUcodeDesc,
    image_bytes: u64,
) -> Result<(), BootUcodeDescError> {
    if desc.version != BOOT_UCODE_VERSION {
        return Err(BootUcodeDescError::BadVersion {
            version: desc.version,
        });
    }
    if desc.monitor_enabled != 1 {
        return Err(BootUcodeDescError::MonitorDisabled {
            enabled: desc.monitor_enabled,
        });
    }
    if !image_range(
        u64::from(desc.bootloader_offset),
        u64::from(desc.bootloader_size),
        image_bytes,
    ) {
        return Err(BootUcodeDescError::BootloaderRange {
            offset: desc.bootloader_offset,
            size: desc.bootloader_size,
            image_bytes,
        });
    }
    if !image_range(
        u64::from(desc.bootloader_param_offset),
        u64::from(desc.bootloader_param_size),
        image_bytes,
    ) {
        return Err(BootUcodeDescError::BootloaderParamRange {
            offset: desc.bootloader_param_offset,
            size: desc.bootloader_param_size,
            image_bytes,
        });
    }
    if !image_range(
        u64::from(desc.manifest_offset),
        u64::from(desc.manifest_size),
        image_bytes,
    ) {
        return Err(BootUcodeDescError::ManifestRange {
            offset: desc.manifest_offset,
            size: desc.manifest_size,
            image_bytes,
        });
    }
    if !image_range(
        u64::from(desc.monitor_data_offset),
        u64::from(desc.monitor_data_size),
        image_bytes,
    ) {
        return Err(BootUcodeDescError::MonitorDataRange {
            offset: desc.monitor_data_offset,
            size: desc.monitor_data_size,
            image_bytes,
        });
    }
    if !image_range(
        u64::from(desc.monitor_code_offset),
        u64::from(desc.monitor_code_size),
        image_bytes,
    ) {
        return Err(BootUcodeDescError::MonitorCodeRange {
            offset: desc.monitor_code_offset,
            size: desc.monitor_code_size,
            image_bytes,
        });
    }
    if u64::from(desc.fb_reserved_size) != image_bytes {
        return Err(BootUcodeDescError::FbReservedSizeMismatch {
            declared: desc.fb_reserved_size,
            image_bytes,
        });
    }
    Ok(())
}

/// Failure kinds of [`build_ad103_wpr_meta`] (`NVGspBoot.hpp:49-62`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WprMetaError {
    /// `validBootUcodeDesc` failed.
    UcodeDesc(BootUcodeDescError),
    /// `!dma.radixRoot`.
    RadixRootZero,
    /// `!dma.bootloader`.
    BootloaderZero,
    /// `!dma.signature`.
    SignatureZero,
    /// `dma.signatureBytes != 4096`.
    SignatureBytesNot4096 { bytes: u64 },
    /// `!desc.bootloaderSize`.
    BootloaderSizeZero,
    /// `(dma.radixRoot & 4095)`.
    RadixRootMisaligned { address: u64 },
    /// `(dma.bootloader & 4095)`.
    BootloaderMisaligned { address: u64 },
    /// `(dma.signature & 4095)`.
    SignatureMisaligned { address: u64 },
    /// `fb.gspFwOffset < fb.gspFwWprStart`.
    FwOffsetBelowWprStart { offset: u64, start: u64 },
    /// `fb.gspFwOffset > fb.bootBinOffset`.
    FwOffsetAboveBootBin { offset: u64, boot_bin: u64 },
    /// `fwImageBytes > fb.bootBinOffset - fb.gspFwOffset`.
    FwImageTooLarge { bytes: u64, available: u64 },
    /// `fb.bootBinOffset > fb.frtsOffset`.
    BootBinAboveFrts { boot_bin: u64, frts: u64 },
    /// `bootImageBytes > fb.frtsOffset - fb.bootBinOffset`.
    BootImageTooLarge { bytes: u64, available: u64 },
    /// `bootImageBytes > UINT64_MAX - dma.bootloader`.
    BootloaderAddressOverflow { address: u64, bytes: u64 },
    /// `desc.bootloaderOffset > bootImageBytes`.
    BootloaderOffsetBeyondImage { offset: u32, image_bytes: u64 },
    /// `desc.bootloaderSize > bootImageBytes - desc.bootloaderOffset`.
    BootloaderSizeBeyondImage { size: u32, available: u64 },
}

impl core::fmt::Display for WprMetaError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for WprMetaError {}

/// `buildAd103WprMeta` (`NVGspBoot.hpp:46-99`).
pub fn build_ad103_wpr_meta(
    fb: &FbLayout,
    desc: &BootUcodeDesc,
    boot_image_bytes: u64,
    fw_image_bytes: u64,
    dma: &BootDma,
) -> Result<WprMeta, WprMetaError> {
    valid_boot_ucode_desc(desc, boot_image_bytes).map_err(WprMetaError::UcodeDesc)?;
    if dma.radix_root == 0 {
        return Err(WprMetaError::RadixRootZero);
    }
    if dma.bootloader == 0 {
        return Err(WprMetaError::BootloaderZero);
    }
    if dma.signature == 0 {
        return Err(WprMetaError::SignatureZero);
    }
    if dma.signature_bytes != 4096 {
        return Err(WprMetaError::SignatureBytesNot4096 {
            bytes: dma.signature_bytes,
        });
    }
    if desc.bootloader_size == 0 {
        return Err(WprMetaError::BootloaderSizeZero);
    }
    if dma.radix_root & 4095 != 0 {
        return Err(WprMetaError::RadixRootMisaligned {
            address: dma.radix_root,
        });
    }
    if dma.bootloader & 4095 != 0 {
        return Err(WprMetaError::BootloaderMisaligned {
            address: dma.bootloader,
        });
    }
    if dma.signature & 4095 != 0 {
        return Err(WprMetaError::SignatureMisaligned {
            address: dma.signature,
        });
    }
    if fb.gsp_fw_offset < fb.gsp_fw_wpr_start {
        return Err(WprMetaError::FwOffsetBelowWprStart {
            offset: fb.gsp_fw_offset,
            start: fb.gsp_fw_wpr_start,
        });
    }
    if fb.gsp_fw_offset > fb.boot_bin_offset {
        return Err(WprMetaError::FwOffsetAboveBootBin {
            offset: fb.gsp_fw_offset,
            boot_bin: fb.boot_bin_offset,
        });
    }
    if fw_image_bytes > fb.boot_bin_offset - fb.gsp_fw_offset {
        return Err(WprMetaError::FwImageTooLarge {
            bytes: fw_image_bytes,
            available: fb.boot_bin_offset - fb.gsp_fw_offset,
        });
    }
    if fb.boot_bin_offset > fb.frts_offset {
        return Err(WprMetaError::BootBinAboveFrts {
            boot_bin: fb.boot_bin_offset,
            frts: fb.frts_offset,
        });
    }
    if boot_image_bytes > fb.frts_offset - fb.boot_bin_offset {
        return Err(WprMetaError::BootImageTooLarge {
            bytes: boot_image_bytes,
            available: fb.frts_offset - fb.boot_bin_offset,
        });
    }
    if boot_image_bytes > u64::MAX - dma.bootloader {
        return Err(WprMetaError::BootloaderAddressOverflow {
            address: dma.bootloader,
            bytes: boot_image_bytes,
        });
    }
    if u64::from(desc.bootloader_offset) > boot_image_bytes {
        return Err(WprMetaError::BootloaderOffsetBeyondImage {
            offset: desc.bootloader_offset,
            image_bytes: boot_image_bytes,
        });
    }
    if u64::from(desc.bootloader_size) > boot_image_bytes - u64::from(desc.bootloader_offset) {
        return Err(WprMetaError::BootloaderSizeBeyondImage {
            size: desc.bootloader_size,
            available: boot_image_bytes - u64::from(desc.bootloader_offset),
        });
    }

    Ok(WprMeta {
        magic: WPR_META_MAGIC,
        revision: WPR_META_REVISION,
        sysmem_addr_of_radix3_elf: dma.radix_root,
        size_of_radix3_elf: fw_image_bytes,
        // `NVGspBoot.hpp:69-74`: the SEC2 Booter Load copies the *complete*
        // signed image; bootloaderOffset/Size describe a later RISC-V stage.
        sysmem_addr_of_bootloader: dma.bootloader,
        size_of_bootloader: boot_image_bytes,
        bootloader_code_offset: u64::from(desc.monitor_code_offset),
        bootloader_data_offset: u64::from(desc.monitor_data_offset),
        bootloader_manifest_offset: u64::from(desc.manifest_offset),
        sysmem_addr_of_signature: dma.signature,
        size_of_signature: dma.signature_bytes,
        gsp_fw_rsvd_start: fb.gsp_fw_rsvd_start,
        non_wpr_heap_offset: fb.non_wpr_heap_offset,
        non_wpr_heap_size: fb.non_wpr_heap_size,
        gsp_fw_wpr_start: fb.gsp_fw_wpr_start,
        gsp_fw_heap_offset: fb.gsp_fw_heap_offset,
        gsp_fw_heap_size: fb.gsp_fw_heap_size,
        gsp_fw_offset: fb.gsp_fw_offset,
        boot_bin_offset: fb.boot_bin_offset,
        frts_offset: fb.frts_offset,
        frts_size: fb.frts_size,
        gsp_fw_wpr_end: fb.gsp_fw_wpr_end,
        fb_size: fb.fb_size,
        vga_workspace_offset: fb.vga_workspace_offset,
        vga_workspace_size: fb.vga_workspace_size,
        // `NVGspBoot.hpp:94-96`: NVIDIA zeroes these on a first normal boot.
        boot_count: 0,
        partition_rpc_addr: 0,
        partition_rpc_request_offset: 0,
        partition_rpc_reply_offset: 0,
        elf_code_offset: 0,
        elf_data_offset: 0,
        elf_code_size: 0,
        elf_data_size: 0,
        ls_ucode_version: 0,
        gsp_fw_heap_vf_partition_count: 0,
        flags: 0,
        padding: [0; 2],
        pmu_reserved_size: 0,
        verified: 0,
    })
}

/// Failure kinds of [`radix_layout`] (`NVGspAbi.hpp:80-97`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadixError {
    /// `!imageBytes`.
    ZeroSize,
    /// `imageBytes > UINT64_MAX - (kRadixPageSize - 1)`.
    SizeOverflow { bytes: u64 },
    /// `pages[0] != 1`: more than one top-level page.
    NotSingleRoot { pages: u64 },
    /// Internal arithmetic overflow.
    Overflow,
}

impl core::fmt::Display for RadixError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for RadixError {}

/// `radixLayout` (`NVGspAbi.hpp:80-97`).
// The `(a + b - 1) / b` form is kept identical to the C++ expression.
#[allow(clippy::manual_div_ceil)]
pub fn radix_layout(image_bytes: u64) -> Result<RadixLayout, RadixError> {
    if image_bytes == 0 {
        return Err(RadixError::ZeroSize);
    }
    if image_bytes > u64::MAX - (RADIX_PAGE_SIZE - 1) {
        return Err(RadixError::SizeOverflow { bytes: image_bytes });
    }
    let mut layout = RadixLayout::default();
    // The C++ is `(imageBytes + kRadixPageSize - 1)` on unsigned 64-bit, so
    // the addition wraps at the very top of the range; `wrapping_add` keeps
    // that behaviour instead of panicking in debug builds.
    layout.pages[3] = image_bytes.wrapping_add(RADIX_PAGE_SIZE - 1) / RADIX_PAGE_SIZE;
    for i in (1..4).rev() {
        layout.pages[i - 1] =
            layout.pages[i].wrapping_add(RADIX_ENTRIES_PER_PAGE - 1) / RADIX_ENTRIES_PER_PAGE;
    }
    if layout.pages[0] != 1 {
        return Err(RadixError::NotSingleRoot {
            pages: layout.pages[0],
        });
    }
    layout.offset[0] = 0;
    let mut table_pages = 0u64;
    for i in 1..4 {
        table_pages = table_pages
            .checked_add(layout.pages[i - 1])
            .ok_or(RadixError::Overflow)?;
        layout.offset[i] = table_pages
            .checked_mul(RADIX_PAGE_SIZE)
            .ok_or(RadixError::Overflow)?;
    }
    layout.table_bytes = table_pages
        .checked_mul(RADIX_PAGE_SIZE)
        .ok_or(RadixError::Overflow)?;
    layout.padded_data_bytes = layout.pages[3]
        .checked_mul(RADIX_PAGE_SIZE)
        .ok_or(RadixError::Overflow)?;
    Ok(layout)
}

/// Failure kinds of [`fill_radix_tables`] (`NVGspAbi.hpp:99-121`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadixFillError {
    /// `layout.pages[0] != 1`.
    NotSingleRoot,
    /// `layout.tableBytes > capacity`.
    TableTooLarge { table_bytes: u64, capacity: u64 },
    /// `layout.tableBytes & 7`.
    TableUnaligned { table_bytes: u64 },
    /// `count > layout.pages[level] * kRadixEntriesPerPage`.
    LevelOverflow { level: usize, count: u64 },
    /// A page callback returned `None`.
    PageUnavailable { level: usize, index: u64 },
    /// A page callback returned 0 or a non-4096-aligned address.
    BadPageAddress { level: usize, address: u64 },
    /// The write landed outside `table_memory`.
    EntryOutOfRange { index: u64 },
}

impl core::fmt::Display for RadixFillError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for RadixFillError {}

/// `fillRadixTables` (`NVGspAbi.hpp:99-121`) with the C++ page callbacks
/// replaced by closures. `table_page` resolves a table page index and
/// `image_page` an image page index, both returning the page-aligned bus
/// address exactly like `PageAddress`.
pub fn fill_radix_tables<T, I>(
    layout: &RadixLayout,
    table_memory: &mut [u8],
    mut table_page: T,
    mut image_page: I,
) -> Result<(), RadixFillError>
where
    T: FnMut(u64) -> Option<u64>,
    I: FnMut(u64) -> Option<u64>,
{
    if layout.pages[0] != 1 {
        return Err(RadixFillError::NotSingleRoot);
    }
    if layout.table_bytes > table_memory.len() as u64 {
        return Err(RadixFillError::TableTooLarge {
            table_bytes: layout.table_bytes,
            capacity: table_memory.len() as u64,
        });
    }
    if layout.table_bytes & 7 != 0 {
        return Err(RadixFillError::TableUnaligned {
            table_bytes: layout.table_bytes,
        });
    }
    for byte in table_memory.iter_mut() {
        *byte = 0;
    }
    for level in 0..3usize {
        let count = layout.pages[level + 1];
        let capacity = layout.pages[level]
            .checked_mul(RADIX_ENTRIES_PER_PAGE)
            .ok_or(RadixFillError::LevelOverflow { level, count })?;
        if count > capacity {
            return Err(RadixFillError::LevelOverflow { level, count });
        }
        let first = layout.offset[level] / 8;
        for i in 0..count {
            let address = if level == 2 {
                image_page(i)
            } else {
                table_page(layout.offset[level + 1] / RADIX_PAGE_SIZE + i)
            };
            let address = address.ok_or(RadixFillError::PageUnavailable { level, index: i })?;
            if address == 0 || address & (RADIX_PAGE_SIZE - 1) != 0 {
                return Err(RadixFillError::BadPageAddress { level, address });
            }
            let slot = first + i;
            let offset = slot
                .checked_mul(8)
                .ok_or(RadixFillError::EntryOutOfRange { index: slot })?;
            let target = offset
                .checked_add(8)
                .and_then(|end| table_memory.get_mut(offset as usize..end as usize))
                .ok_or(RadixFillError::EntryOutOfRange { index: slot })?;
            target.copy_from_slice(&address.to_le_bytes());
        }
    }
    Ok(())
}

/// `ad103HeapSize` (`NVGspFbLayout.hpp:41-49`).
///
/// Uses wrapping arithmetic on purpose: the C++ is unsigned and would wrap in
/// the same places, and `fbSize` is validated far below `u64::MAX` by
/// [`plan_ad103_fb_layout`].
// The `(a + b - 1) / b` form is kept identical to the C++ expression.
#[allow(clippy::manual_div_ceil)]
pub fn ad103_heap_size(fb_size: u64) -> u64 {
    if fb_size == 0 || fb_size > u64::MAX - (GIB - 1) {
        return 0;
    }
    let fb_gib = (fb_size + GIB - 1) / GIB;
    if fb_gib > u64::MAX / (96 * 1024) {
        return 0;
    }
    let size = 22 * MIB + 8 * MIB + align_up(fb_gib * 96 * 1024, MIB) + 96 * MIB;
    if size < 88 * MIB {
        return 88 * MIB;
    }
    if size > 280 * MIB { 280 * MIB } else { size }
}

/// Failure kinds of [`plan_ad103_fb_layout`] (`NVGspFbLayout.hpp:57-78`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FbLayoutError {
    /// `fbSize < 256 MiB`.
    FbTooSmall { fb_size: u64 },
    /// `!bootloaderBytes`.
    BootloaderBytesZero,
    /// `!fwImageBytes`.
    FwImageBytesZero,
    /// `fbSize & (kMiB - 1)`.
    FbNotMiBAligned { fb_size: u64 },
    /// `workspaceOffset > fbSize`.
    WorkspaceBeyondFb { offset: u64, fb_size: u64 },
    /// `gspFwWprEnd < frtsSize + bootloaderBytes`.
    NoRoomForFrts { wpr_end: u64, needed: u64 },
    /// `bootBinOffset < fwImageBytes`.
    NoRoomForFwImage { boot_bin: u64, fw_image: u64 },
    /// `!heapSize || gspFwOffset < heapSize + 2 MiB`.
    NoRoomForHeap { fw_offset: u64, heap_size: u64 },
}

impl core::fmt::Display for FbLayoutError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for FbLayoutError {}

/// `planAd103FbLayout` (`NVGspFbLayout.hpp:54-86`) — offline planner, no
/// hardware access.
pub fn plan_ad103_fb_layout(
    fb_size: u64,
    workspace_valid: bool,
    workspace_offset: u64,
    bootloader_bytes: u64,
    fw_image_bytes: u64,
) -> Result<FbLayout, FbLayoutError> {
    if fb_size < 256 * MIB {
        return Err(FbLayoutError::FbTooSmall { fb_size });
    }
    if bootloader_bytes == 0 {
        return Err(FbLayoutError::BootloaderBytesZero);
    }
    if fw_image_bytes == 0 {
        return Err(FbLayoutError::FwImageBytesZero);
    }
    if fb_size & (MIB - 1) != 0 {
        return Err(FbLayoutError::FbNotMiBAligned { fb_size });
    }
    let mut layout = FbLayout {
        fb_size,
        ..FbLayout::default()
    };
    if workspace_valid {
        if workspace_offset > fb_size {
            return Err(FbLayoutError::WorkspaceBeyondFb {
                offset: workspace_offset,
                fb_size,
            });
        }
        layout.vga_workspace_offset = if workspace_offset < fb_size - MIB {
            fb_size - 0x20000
        } else {
            workspace_offset
        };
    } else {
        layout.vga_workspace_offset = fb_size - MIB;
    }
    layout.vga_workspace_size = fb_size - layout.vga_workspace_offset;
    layout.gsp_fw_wpr_end = align_down(layout.vga_workspace_offset, 0x20000);
    layout.frts_size = MIB;
    if layout.gsp_fw_wpr_end < layout.frts_size + bootloader_bytes {
        return Err(FbLayoutError::NoRoomForFrts {
            wpr_end: layout.gsp_fw_wpr_end,
            needed: layout.frts_size + bootloader_bytes,
        });
    }
    layout.frts_offset = layout.gsp_fw_wpr_end - layout.frts_size;
    layout.boot_bin_offset = align_down(layout.frts_offset - bootloader_bytes, 4096);
    if layout.boot_bin_offset < fw_image_bytes {
        return Err(FbLayoutError::NoRoomForFwImage {
            boot_bin: layout.boot_bin_offset,
            fw_image: fw_image_bytes,
        });
    }
    layout.gsp_fw_offset = align_down(layout.boot_bin_offset - fw_image_bytes, 0x10000);
    let heap_size = ad103_heap_size(fb_size);
    if heap_size == 0 || layout.gsp_fw_offset < heap_size + 2 * MIB {
        return Err(FbLayoutError::NoRoomForHeap {
            fw_offset: layout.gsp_fw_offset,
            heap_size,
        });
    }
    layout.gsp_fw_heap_offset = align_down(layout.gsp_fw_offset - heap_size, MIB);
    layout.gsp_fw_heap_size = align_down(layout.gsp_fw_offset - layout.gsp_fw_heap_offset, MIB);
    layout.gsp_fw_wpr_start = layout.gsp_fw_heap_offset - MIB; // metadata region
    layout.non_wpr_heap_size = MIB;
    layout.non_wpr_heap_offset = layout.gsp_fw_wpr_start - layout.non_wpr_heap_size;
    layout.gsp_fw_rsvd_start = layout.non_wpr_heap_offset;
    Ok(layout)
}
