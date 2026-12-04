//! `shims/include/nv_gsp_fw.h` — the `nvgsp-fw` C ABI.
//!
//! Every entry point validates pointers and `hdr.size`, converts into the
//! crate's borrowed types, and only writes the output struct after the whole
//! computation succeeded. Errors use the `nv_status` table from
//! `nv_common.h`; the per-variant mapping is in the `*_error` functions below
//! and is listed in `docs/PORT-nv-ffi.md` §2.
//!
//! One declaration is **not** exported: `nv_gsp_fw_fwsec_patch_frts` needs the
//! bytes behind `view->image`, but the declaration passes only a range whose
//! base is the buffer given to a previous `nv_gsp_fw_fwsec_parse` call. See
//! `inventory::MISSING` and `docs/PORT-nv-ffi.md` §3.

use core::mem::size_of;

use nvgsp_fw::{booter, fwsec, gmc, initargs, package, sequencer, staging, vbios, wpr};

use crate::common::{
    NV_CRATE_GSP_FW, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_CHECKSUM, NV_ERR_NO_SPACE,
    NV_ERR_NOT_FOUND, NV_ERR_RANGE, NV_ERR_STATE, NV_ERR_TRUNCATED, NV_ERR_UNSUPPORTED, NV_OK,
    NvAbi, NvBuf, NvCbuf, NvRange, abi_info, buf, cbuf, hdr_for, input_covers, output_fits,
};

/// `NV_GSP_FW_PACKAGE_ENTRIES`.
pub const NV_GSP_FW_PACKAGE_ENTRIES: usize = 6;
/// `NV_GSP_FW_PACKAGE_HEADER_BYTES`.
pub const NV_GSP_FW_PACKAGE_HEADER_BYTES: usize = 32;
/// `NV_GSP_FW_PACKAGE_ENTRY_BYTES`.
pub const NV_GSP_FW_PACKAGE_ENTRY_BYTES: usize = 32;
/// `NV_GSP_FW_FWSEC_DESC_BYTES`.
pub const NV_GSP_FW_FWSEC_DESC_BYTES: usize = 44;
/// `NV_GSP_FW_WPR_META_BYTES`.
pub const NV_GSP_FW_WPR_META_BYTES: usize = 256;
/// `NV_GSP_FW_BOOT_UCODE_DESC_BYTES`.
pub const NV_GSP_FW_BOOT_UCODE_DESC_BYTES: usize = 84;
/// `NV_GSP_FW_GMC_HEADER_BYTES`.
pub const NV_GSP_FW_GMC_HEADER_BYTES: usize = 40;

// ---------------------------------------------------------------------------
// ABI images
// ---------------------------------------------------------------------------

/// `nv_gsp_fw_package_header` (32 bytes) = `package::PackageHeader`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwPackageHeader {
    /// `kPackageMagic`.
    pub magic: [u8; 8],
    /// `1` or `2`.
    pub version: u32,
    /// Declared component count.
    pub entry_count: u32,
    /// Declared total package bytes.
    pub total_bytes: u64,
    /// Must be zero.
    pub reserved: u64,
}

/// `nv_gsp_fw_package_entry` (32 bytes) = `package::PackageEntry`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwPackageEntry {
    /// Component type, 1..=6.
    pub entry_type: u32,
    /// Must be zero.
    pub flags: u32,
    /// Offset relative to the package start.
    pub offset: u64,
    /// Component length.
    pub size: u64,
    /// Must be zero.
    pub reserved: u64,
}

/// `nv_gsp_fw_fwsec_desc` (44 bytes) = `fwsec::FwsecDescV3`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwFwsecDesc {
    /// `(declaredBytes << 16) | (version << 8) | flags`.
    pub vdesc: u32,
    /// Image bytes.
    pub stored_size: u32,
    /// PKC signature offset inside DMEM.
    pub pkc_data_offset: u32,
    /// App-interface header offset inside DMEM.
    pub interface_offset: u32,
    /// IMEM load address.
    pub imem_phys_base: u32,
    /// IMEM bytes.
    pub imem_load_size: u32,
    /// IMEM virtual base.
    pub imem_virt_base: u32,
    /// DMEM load address.
    pub dmem_phys_base: u32,
    /// DMEM bytes.
    pub dmem_load_size: u32,
    /// Target engines.
    pub engine_id_mask: u16,
    /// Microcode id, non-zero.
    pub ucode_id: u8,
    /// RSA-3K signatures in the descriptor table.
    pub signature_count: u8,
    /// Bit per fuse index.
    pub signature_versions: u16,
    /// Must be zero.
    pub reserved: u16,
}

/// `nv_gsp_fw_wpr_meta` (256 bytes) = `wpr::WprMeta`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwWprMeta {
    /// `WPR_META_MAGIC`.
    pub magic: u64,
    /// `WPR_META_REVISION`.
    pub revision: u64,
    /// Radix3 ELF DMA address.
    pub sysmem_addr_of_radix3_elf: u64,
    /// Radix3 ELF bytes.
    pub size_of_radix3_elf: u64,
    /// Bootloader DMA address.
    pub sysmem_addr_of_bootloader: u64,
    /// Bootloader image bytes.
    pub size_of_bootloader: u64,
    /// Monitor code offset.
    pub bootloader_code_offset: u64,
    /// Monitor data offset.
    pub bootloader_data_offset: u64,
    /// Manifest offset.
    pub bootloader_manifest_offset: u64,
    /// Signature DMA address.
    pub sysmem_addr_of_signature: u64,
    /// Signature bytes (4096).
    pub size_of_signature: u64,
    /// Reserved-heap start.
    pub gsp_fw_rsvd_start: u64,
    /// Non-WPR heap offset.
    pub non_wpr_heap_offset: u64,
    /// Non-WPR heap bytes.
    pub non_wpr_heap_size: u64,
    /// WPR start.
    pub gsp_fw_wpr_start: u64,
    /// GSP heap offset.
    pub gsp_fw_heap_offset: u64,
    /// GSP heap bytes.
    pub gsp_fw_heap_size: u64,
    /// GSP image offset.
    pub gsp_fw_offset: u64,
    /// Boot image offset.
    pub boot_bin_offset: u64,
    /// FRTS offset.
    pub frts_offset: u64,
    /// FRTS bytes.
    pub frts_size: u64,
    /// WPR end.
    pub gsp_fw_wpr_end: u64,
    /// FB size.
    pub fb_size: u64,
    /// VGA workspace offset.
    pub vga_workspace_offset: u64,
    /// VGA workspace bytes.
    pub vga_workspace_size: u64,
    /// Boot count (0 on a first normal boot).
    pub boot_count: u64,
    /// Partition RPC address.
    pub partition_rpc_addr: u64,
    /// Partition RPC request offset.
    pub partition_rpc_request_offset: u16,
    /// Partition RPC reply offset.
    pub partition_rpc_reply_offset: u16,
    /// ELF code offset.
    pub elf_code_offset: u32,
    /// ELF data offset.
    pub elf_data_offset: u32,
    /// ELF code bytes.
    pub elf_code_size: u32,
    /// ELF data bytes.
    pub elf_data_size: u32,
    /// LS microcode version.
    pub ls_ucode_version: u32,
    /// VF partitions.
    pub gsp_fw_heap_vf_partition_count: u8,
    /// Flags.
    pub flags: u8,
    /// Padding.
    pub padding: [u8; 2],
    /// PMU reserved bytes.
    pub pmu_reserved_size: u32,
    /// Pre-verified marker.
    pub verified: u64,
}

/// `nv_gsp_fw_boot_ucode_desc` (84 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvGspFwBootUcodeDesc {
    /// Raw ABI image; `wpr::BootUcodeDesc::decode` consumes it.
    pub bytes: [u8; NV_GSP_FW_BOOT_UCODE_DESC_BYTES],
}

/// `nv_gsp_fw_gmc_header` (40 bytes) = `gmc::GmcHeader`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwGmcHeader {
    /// `kGmcInitCommand` (+ `kGmcResponseFlag` in replies).
    pub command: u32,
    /// Payload bytes.
    pub size: u32,
    /// `kGmcInitSequence`.
    pub sequence: u64,
    /// Response status or max-response size.
    pub status_or_max_response: u32,
    /// Must be zero.
    pub reserved: [u32; 5],
}

/// `nv_gsp_fw_system_info` (104 bytes) = `gmc::GspSystemInfoParameters`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwSystemInfo {
    /// ABI header.
    pub hdr: NvAbi,
    /// BAR0 size/address as the shim reads it.
    pub bar0: u64,
    /// BAR1.
    pub bar1: u64,
    /// BAR2.
    pub bar2: u64,
    /// `(domain << 16) | (bus << 8) | device`.
    pub domain_bus_device: u64,
    /// Console memory bytes.
    pub console_mem_size: u64,
    /// Maximum user VA.
    pub max_user_va: u64,
    /// PCI device id.
    pub pci_device_id: u32,
    /// PCI subsystem device id.
    pub pci_sub_device_id: u32,
    /// PCI revision.
    pub pci_revision_id: u32,
    /// PCIe link capability word.
    pub pcie_link_cap: u32,
    /// GPU behind a PCIe bridge.
    pub gpu_behind_bridge: u8,
    /// FLR supported.
    pub flr_supported: u8,
    /// BAR0 is 64-bit.
    pub bar0_is_64_bit: u8,
    /// MNOC available.
    pub mnoc_available: u8,
    /// Primary GPU.
    pub is_primary: u8,
    /// Route display interrupts to the CPU.
    pub route_display_interrupts_to_cpu: u8,
    /// `OS_HYPERVISOR_*`; the C++ default is 4 = unknown.
    pub hypervisor_type: u32,
    /// Virtual config bits.
    pub virtual_config_bits: u32,
    /// Passthrough.
    pub is_passthru: u8,
}

/// `nv_gsp_fw_package` (248 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwPackage {
    /// ABI header.
    pub hdr: NvAbi,
    /// Decoded header.
    pub header: NvGspFwPackageHeader,
    /// Decoded entries; only `entry_count` are valid.
    pub entries: [NvGspFwPackageEntry; NV_GSP_FW_PACKAGE_ENTRIES],
    /// Entries actually present.
    pub entry_count: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

/// `nv_gsp_fw_booter` (120 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwBooter {
    /// ABI header.
    pub hdr: NvAbi,
    /// Firmware image inside the input buffer.
    pub image: NvRange,
    /// RSA-3K signature table inside the input buffer.
    pub signatures: NvRange,
    /// `wrapper.imageSize`.
    pub image_size: u32,
    /// Bytes per signature (384).
    pub signature_size: u32,
    /// Signatures present.
    pub signature_count: u32,
    /// Patch location inside the image.
    pub patch_location: u32,
    /// Fuse version from the metadata block.
    pub fuse_version: u32,
    /// Engine id.
    pub engine_id: u32,
    /// Microcode id.
    pub ucode_id: u32,
    /// Reserved, zero.
    pub reserved0: [u8; 4],
    /// `FalconLayout.osCodeOffset`.
    pub os_code_offset: u32,
    /// `FalconLayout.osCodeSize`.
    pub os_code_size: u32,
    /// `FalconLayout.osDataOffset`.
    pub os_data_offset: u32,
    /// `FalconLayout.osDataSize`.
    pub os_data_size: u32,
    /// `FalconLayout.appCount`.
    pub app_count: u32,
    /// `FalconLayout.appCodeOffset`.
    pub app_code_offset: u32,
    /// `FalconLayout.appCodeSize`.
    pub app_code_size: u32,
    /// `FalconLayout.appDataOffset`.
    pub app_data_offset: u32,
    /// `FalconLayout.appDataSize`.
    pub app_data_size: u32,
}

/// `nv_gsp_fw_fwsec` (104 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwFwsec {
    /// ABI header.
    pub hdr: NvAbi,
    /// Decoded 44-byte descriptor.
    pub desc: NvGspFwFwsecDesc,
    /// Image inside the input buffer.
    pub image: NvRange,
    /// Signature table inside the input buffer (after the descriptor).
    pub signatures: NvRange,
    /// Bytes per signature (384).
    pub signature_size: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

/// `nv_gsp_fw_vbios_fwsec` (80 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwVbiosFwsec {
    /// ABI header.
    pub hdr: NvAbi,
    /// FWSEC descriptor inside the ROM.
    pub descriptor: NvRange,
    /// DMA image inside the ROM.
    pub image: NvRange,
    /// BIOS bytes walked.
    pub bios_size: u32,
    /// Expansion ROM offset (extension image minus base size).
    pub expansion_offset: u32,
    /// BIT offset.
    pub bit_offset: u32,
    /// Falcon table offset.
    pub falcon_table_offset: u32,
    /// Descriptor offset.
    pub descriptor_offset: u32,
    /// 256-byte-rounded DMA image size.
    pub dma_image_size: u32,
    /// Falcon target id.
    pub target_id: u8,
    /// Reserved, zero.
    pub reserved0: [u8; 3],
}

/// `nv_gsp_fw_sequencer` (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwSequencer {
    /// ABI header.
    pub hdr: NvAbi,
    /// First word past the command list.
    pub command_end: u32,
    /// Words consumed by the header (20).
    pub header_words: u32,
    /// Instruction slots validated.
    pub validated: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

/// `nv_gsp_fw_instruction` (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwInstruction {
    /// ABI header.
    pub hdr: NvAbi,
    /// Opcode 0..=8.
    pub opcode: u32,
    /// Payload words after the opcode.
    pub payload_words: u32,
    /// Index of the opcode word.
    pub word_index: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

/// `nv_gsp_fw_staging_plan` (128 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwStagingPlan {
    /// ABI header.
    pub hdr: NvAbi,
    /// Firmware image bytes.
    pub firmware_bytes: u64,
    /// Signature bytes.
    pub signature_bytes: u64,
    /// Bootloader bytes.
    pub bootloader_bytes: u64,
    /// Metadata bytes (4096).
    pub metadata_bytes: u64,
    /// Radix pages per level; `[0]` is the root.
    pub radix_pages: [u64; 4],
    /// Radix level offsets.
    pub radix_offset: [u64; 4],
    /// Radix table bytes.
    pub radix_table_bytes: u64,
    /// Padded image data bytes.
    pub radix_padded_data_bytes: u64,
}

/// `nv_gsp_fw_fb_layout` (128 bytes) = `wpr::FbLayout`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwFbLayout {
    /// ABI header.
    pub hdr: NvAbi,
    /// Framebuffer bytes.
    pub fb_size: u64,
    /// VGA workspace offset.
    pub vga_workspace_offset: u64,
    /// VGA workspace bytes.
    pub vga_workspace_size: u64,
    /// WPR end.
    pub gsp_fw_wpr_end: u64,
    /// FRTS offset.
    pub frts_offset: u64,
    /// FRTS bytes.
    pub frts_size: u64,
    /// Boot image offset.
    pub boot_bin_offset: u64,
    /// GSP image offset.
    pub gsp_fw_offset: u64,
    /// GSP heap offset.
    pub gsp_fw_heap_offset: u64,
    /// GSP heap bytes.
    pub gsp_fw_heap_size: u64,
    /// WPR start.
    pub gsp_fw_wpr_start: u64,
    /// Non-WPR heap offset.
    pub non_wpr_heap_offset: u64,
    /// Non-WPR heap bytes.
    pub non_wpr_heap_size: u64,
    /// Reserved-heap start.
    pub gsp_fw_rsvd_start: u64,
}

/// `nv_gsp_fw_boot_dma` (32 bytes) = `wpr::BootDma`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFwBootDma {
    /// Radix root bus address.
    pub radix_root: u64,
    /// Bootloader bus address.
    pub bootloader: u64,
    /// Signature bus address.
    pub signature: u64,
    /// Signature bytes (must be 4096).
    pub signature_bytes: u64,
}

// ---------------------------------------------------------------------------
// Conversions (crate -> ABI image)
// ---------------------------------------------------------------------------

impl From<package::PackageHeader> for NvGspFwPackageHeader {
    fn from(value: package::PackageHeader) -> Self {
        Self {
            magic: value.magic,
            version: value.version,
            entry_count: value.entry_count,
            total_bytes: value.total_bytes,
            reserved: value.reserved,
        }
    }
}

impl From<package::PackageEntry> for NvGspFwPackageEntry {
    fn from(value: package::PackageEntry) -> Self {
        Self {
            entry_type: value.entry_type,
            offset: value.offset,
            size: value.size,
            flags: value.flags,
            reserved: value.reserved,
        }
    }
}

impl From<fwsec::FwsecDescV3> for NvGspFwFwsecDesc {
    fn from(value: fwsec::FwsecDescV3) -> Self {
        Self {
            vdesc: value.vdesc,
            stored_size: value.stored_size,
            pkc_data_offset: value.pkc_data_offset,
            interface_offset: value.interface_offset,
            imem_phys_base: value.imem_phys_base,
            imem_load_size: value.imem_load_size,
            imem_virt_base: value.imem_virt_base,
            dmem_phys_base: value.dmem_phys_base,
            dmem_load_size: value.dmem_load_size,
            engine_id_mask: value.engine_id_mask,
            ucode_id: value.ucode_id,
            signature_count: value.signature_count,
            signature_versions: value.signature_versions,
            reserved: value.reserved,
        }
    }
}

impl From<gmc::GmcHeader> for NvGspFwGmcHeader {
    fn from(value: gmc::GmcHeader) -> Self {
        Self {
            command: value.command,
            size: value.size,
            sequence: value.sequence,
            status_or_max_response: value.status_or_max_response,
            reserved: value.reserved,
        }
    }
}

impl From<wpr::WprMeta> for NvGspFwWprMeta {
    fn from(value: wpr::WprMeta) -> Self {
        Self {
            magic: value.magic,
            revision: value.revision,
            sysmem_addr_of_radix3_elf: value.sysmem_addr_of_radix3_elf,
            size_of_radix3_elf: value.size_of_radix3_elf,
            sysmem_addr_of_bootloader: value.sysmem_addr_of_bootloader,
            size_of_bootloader: value.size_of_bootloader,
            bootloader_code_offset: value.bootloader_code_offset,
            bootloader_data_offset: value.bootloader_data_offset,
            bootloader_manifest_offset: value.bootloader_manifest_offset,
            sysmem_addr_of_signature: value.sysmem_addr_of_signature,
            size_of_signature: value.size_of_signature,
            gsp_fw_rsvd_start: value.gsp_fw_rsvd_start,
            non_wpr_heap_offset: value.non_wpr_heap_offset,
            non_wpr_heap_size: value.non_wpr_heap_size,
            gsp_fw_wpr_start: value.gsp_fw_wpr_start,
            gsp_fw_heap_offset: value.gsp_fw_heap_offset,
            gsp_fw_heap_size: value.gsp_fw_heap_size,
            gsp_fw_offset: value.gsp_fw_offset,
            boot_bin_offset: value.boot_bin_offset,
            frts_offset: value.frts_offset,
            frts_size: value.frts_size,
            gsp_fw_wpr_end: value.gsp_fw_wpr_end,
            fb_size: value.fb_size,
            vga_workspace_offset: value.vga_workspace_offset,
            vga_workspace_size: value.vga_workspace_size,
            boot_count: value.boot_count,
            partition_rpc_addr: value.partition_rpc_addr,
            partition_rpc_request_offset: value.partition_rpc_request_offset,
            partition_rpc_reply_offset: value.partition_rpc_reply_offset,
            elf_code_offset: value.elf_code_offset,
            elf_data_offset: value.elf_data_offset,
            elf_code_size: value.elf_code_size,
            elf_data_size: value.elf_data_size,
            ls_ucode_version: value.ls_ucode_version,
            gsp_fw_heap_vf_partition_count: value.gsp_fw_heap_vf_partition_count,
            flags: value.flags,
            padding: value.padding,
            pmu_reserved_size: value.pmu_reserved_size,
            verified: value.verified,
        }
    }
}

impl From<wpr::FbLayout> for NvGspFwFbLayout {
    fn from(value: wpr::FbLayout) -> Self {
        Self {
            hdr: NvAbi::default(),
            fb_size: value.fb_size,
            vga_workspace_offset: value.vga_workspace_offset,
            vga_workspace_size: value.vga_workspace_size,
            gsp_fw_wpr_end: value.gsp_fw_wpr_end,
            frts_offset: value.frts_offset,
            frts_size: value.frts_size,
            boot_bin_offset: value.boot_bin_offset,
            gsp_fw_offset: value.gsp_fw_offset,
            gsp_fw_heap_offset: value.gsp_fw_heap_offset,
            gsp_fw_heap_size: value.gsp_fw_heap_size,
            gsp_fw_wpr_start: value.gsp_fw_wpr_start,
            non_wpr_heap_offset: value.non_wpr_heap_offset,
            non_wpr_heap_size: value.non_wpr_heap_size,
            gsp_fw_rsvd_start: value.gsp_fw_rsvd_start,
        }
    }
}

impl From<NvGspFwFbLayout> for wpr::FbLayout {
    fn from(value: NvGspFwFbLayout) -> Self {
        Self {
            fb_size: value.fb_size,
            vga_workspace_offset: value.vga_workspace_offset,
            vga_workspace_size: value.vga_workspace_size,
            gsp_fw_wpr_end: value.gsp_fw_wpr_end,
            frts_offset: value.frts_offset,
            frts_size: value.frts_size,
            boot_bin_offset: value.boot_bin_offset,
            gsp_fw_offset: value.gsp_fw_offset,
            gsp_fw_heap_offset: value.gsp_fw_heap_offset,
            gsp_fw_heap_size: value.gsp_fw_heap_size,
            gsp_fw_wpr_start: value.gsp_fw_wpr_start,
            non_wpr_heap_offset: value.non_wpr_heap_offset,
            non_wpr_heap_size: value.non_wpr_heap_size,
            gsp_fw_rsvd_start: value.gsp_fw_rsvd_start,
        }
    }
}

impl From<wpr::BootDma> for NvGspFwBootDma {
    fn from(value: wpr::BootDma) -> Self {
        Self {
            radix_root: value.radix_root,
            bootloader: value.bootloader,
            signature: value.signature,
            signature_bytes: value.signature_bytes,
        }
    }
}

impl From<NvGspFwBootDma> for wpr::BootDma {
    fn from(value: NvGspFwBootDma) -> Self {
        Self {
            radix_root: value.radix_root,
            bootloader: value.bootloader,
            signature: value.signature,
            signature_bytes: value.signature_bytes,
        }
    }
}

impl From<NvGspFwSystemInfo> for gmc::GspSystemInfoParameters {
    fn from(value: NvGspFwSystemInfo) -> Self {
        Self {
            bar0: value.bar0,
            bar1: value.bar1,
            bar2: value.bar2,
            domain_bus_device: value.domain_bus_device,
            console_mem_size: value.console_mem_size,
            max_user_va: value.max_user_va,
            pci_device_id: value.pci_device_id,
            pci_sub_device_id: value.pci_sub_device_id,
            pci_revision_id: value.pci_revision_id,
            pcie_link_cap: value.pcie_link_cap,
            gpu_behind_bridge: value.gpu_behind_bridge,
            flr_supported: value.flr_supported,
            bar0_is_64_bit: value.bar0_is_64_bit,
            mnoc_available: value.mnoc_available,
            is_primary: value.is_primary,
            route_display_interrupts_to_cpu: value.route_display_interrupts_to_cpu,
            hypervisor_type: value.hypervisor_type,
            virtual_config_bits: value.virtual_config_bits,
            is_passthru: value.is_passthru,
        }
    }
}

// ---------------------------------------------------------------------------
// nv_status mapping
// ---------------------------------------------------------------------------

fn booter_error(error: &booter::BooterParseError) -> i32 {
    match error {
        booter::BooterParseError::TooShort { .. } => NV_ERR_TRUNCATED,
        booter::BooterParseError::BadVendor { .. }
        | booter::BooterParseError::BadVersion { .. }
        | booter::BooterParseError::BadDescriptorOffset { .. }
        | booter::BooterParseError::BadLayoutSize { .. }
        | booter::BooterParseError::BadMetadataSize { .. }
        | booter::BooterParseError::PatchSignatureNotZero { .. }
        | booter::BooterParseError::NoSignatures
        | booter::BooterParseError::BadSignatureSize { .. }
        | booter::BooterParseError::BadAppCount { .. } => NV_ERR_CHECKSUM,
        booter::BooterParseError::TotalSizeTooSmall { .. }
        | booter::BooterParseError::ImageOutOfRange { .. }
        | booter::BooterParseError::HeaderFieldOutOfRange { .. }
        | booter::BooterParseError::BadPatchLocation { .. }
        | booter::BooterParseError::LayoutOutOfRange { .. } => NV_ERR_RANGE,
    }
}

fn package_error(error: &package::PackageError) -> i32 {
    match error {
        package::PackageError::TooShort { .. }
        | package::PackageError::TooShortForEntries { .. } => NV_ERR_TRUNCATED,
        package::PackageError::BadMagic { .. }
        | package::PackageError::EntryCountMismatch { .. }
        | package::PackageError::HeaderReservedNotZero { .. }
        | package::PackageError::EntryTypeOutOfRange { .. }
        | package::PackageError::EntryFlagsNotZero { .. }
        | package::PackageError::EntryReservedNotZero { .. }
        | package::PackageError::DuplicateComponent { .. } => NV_ERR_CHECKSUM,
        package::PackageError::UnsupportedVersion { .. } => NV_ERR_UNSUPPORTED,
        package::PackageError::MissingComponent { .. } => NV_ERR_NOT_FOUND,
        package::PackageError::TooLarge { .. }
        | package::PackageError::TotalBytesMismatch { .. }
        | package::PackageError::EntryOffsetUnaligned { .. }
        | package::PackageError::EntryOverlapsPrevious { .. }
        | package::PackageError::EntryOffsetBeyondLength { .. }
        | package::PackageError::EntrySizeZero { .. }
        | package::PackageError::EntrySizeBeyondLength { .. }
        | package::PackageError::UcodesSizeOutOfRange { .. }
        | package::PackageError::FwImageSizeOutOfRange { .. }
        | package::PackageError::SignatureSizeMismatch { .. }
        | package::PackageError::BootImageSizeOutOfRange { .. }
        | package::PackageError::BootDescriptorSizeMismatch { .. }
        | package::PackageError::BooterLoadTooLarge { .. } => NV_ERR_RANGE,
        package::PackageError::BooterLoadInvalid(error) => booter_error(error),
    }
}

fn fwsec_error(error: &fwsec::FwsecParseError) -> i32 {
    match error {
        fwsec::FwsecParseError::DescriptorTooShort { .. } => NV_ERR_TRUNCATED,
        fwsec::FwsecParseError::BadVersion { .. } => NV_ERR_UNSUPPORTED,
        fwsec::FwsecParseError::UcodeIdZero => NV_ERR_BAD_ARGUMENT,
        fwsec::FwsecParseError::DeclaredBytesMismatch { .. }
        | fwsec::FwsecParseError::StoredSizeMismatch { .. }
        | fwsec::FwsecParseError::NoSignatures
        | fwsec::FwsecParseError::SignatureTableSizeMismatch { .. }
        | fwsec::FwsecParseError::ImemExceedsImage { .. }
        | fwsec::FwsecParseError::DmemExceedsImage { .. }
        | fwsec::FwsecParseError::PkcOffsetBeyondDmem { .. }
        | fwsec::FwsecParseError::PkcSignatureBeyondDmem { .. }
        | fwsec::FwsecParseError::InterfaceOffsetBeyondDmem { .. } => NV_ERR_RANGE,
    }
}

fn vbios_error(error: &vbios::VbiosError) -> i32 {
    match error {
        vbios::VbiosError::RomTooSmall { .. }
        | vbios::VbiosError::RomTooLarge { .. }
        | vbios::VbiosError::PcirPointerOutOfRange { .. }
        | vbios::VbiosError::PcirOutOfRange { .. }
        | vbios::VbiosError::ImageOutOfRange { .. }
        | vbios::VbiosError::ExtensionBeforeBase { .. }
        | vbios::VbiosError::BitTokenOutOfRange { .. }
        | vbios::VbiosError::FalconTableOutOfRange { .. }
        | vbios::VbiosError::FalconEntryOutOfRange { .. }
        | vbios::VbiosError::DescriptorOverflow { .. }
        | vbios::VbiosError::DescriptorSizeOutOfRange { .. }
        | vbios::VbiosError::DmaImageRange { .. } => NV_ERR_RANGE,
        vbios::VbiosError::BadPcirSignature { .. }
        | vbios::VbiosError::NoLastImage
        | vbios::VbiosError::NoBaseImage
        | vbios::VbiosError::NoExtensionImage
        | vbios::VbiosError::NoBitHeader
        | vbios::VbiosError::BadBitTokenSize { .. }
        | vbios::VbiosError::NoFalconDataToken
        | vbios::VbiosError::BadFalconTable { .. }
        | vbios::VbiosError::NoFwsecDescriptor => NV_ERR_CHECKSUM,
        vbios::VbiosError::Fwsec(error) => fwsec_error(error),
    }
}

fn sequencer_error(error: &sequencer::SequencerError) -> i32 {
    match error {
        sequencer::SequencerError::TooShort { .. }
        | sequencer::SequencerError::TruncatedCommand { .. } => NV_ERR_TRUNCATED,
        sequencer::SequencerError::UnknownOpcode { .. } => NV_ERR_UNSUPPORTED,
        sequencer::SequencerError::OutputTooSmall { .. } => NV_ERR_NO_SPACE,
        sequencer::SequencerError::ZeroBufferSize
        | sequencer::SequencerError::CommandEndBeyondBuffer { .. }
        | sequencer::SequencerError::CommandsBeyondMessage { .. }
        | sequencer::SequencerError::IndexPastEnd { .. }
        | sequencer::SequencerError::TooManyCommands { .. } => NV_ERR_RANGE,
    }
}

fn gmc_build_error(error: &gmc::GmcBuildError) -> i32 {
    match error {
        gmc::GmcBuildError::CapacityTooSmall { .. } | gmc::GmcBuildError::OutOfSpace => {
            NV_ERR_NO_SPACE
        }
        gmc::GmcBuildError::CapacityTooLarge { .. } => NV_ERR_RANGE,
        gmc::GmcBuildError::MissingBar { .. }
        | gmc::GmcBuildError::RegistryTooSmall { .. }
        | gmc::GmcBuildError::RegistrySizeInvalid { .. }
        | gmc::GmcBuildError::RegistryCountInvalid { .. }
        | gmc::GmcBuildError::RegistryEntryInvalid { .. }
        | gmc::GmcBuildError::RegistryNameInvalid { .. }
        | gmc::GmcBuildError::RegistryEntryTypeInvalid { .. }
        | gmc::GmcBuildError::RegistryScalarLengthInvalid { .. }
        | gmc::GmcBuildError::RegistryDataInvalid { .. } => NV_ERR_BAD_ARGUMENT,
    }
}

fn gmc_parse_error(error: &gmc::GmcParseError) -> i32 {
    match error {
        gmc::GmcParseError::TooShort { .. } => NV_ERR_TRUNCATED,
        gmc::GmcParseError::TooLarge { .. }
        | gmc::GmcParseError::PayloadSizeOutOfRange { .. }
        | gmc::GmcParseError::NvdmSizeMismatch { .. }
        | gmc::GmcParseError::MessageSizeMismatch { .. }
        | gmc::GmcParseError::ResponseTooLarge { .. }
        | gmc::GmcParseError::NoticeSizeNotZero { .. }
        | gmc::GmcParseError::NoticeLengthMismatch { .. } => NV_ERR_RANGE,
        gmc::GmcParseError::BadMctpMagic { .. }
        | gmc::GmcParseError::BadMctpHeader { .. }
        | gmc::GmcParseError::BadNvdmHeader { .. }
        | gmc::GmcParseError::EnvelopeReservedNotZero { .. }
        | gmc::GmcParseError::BadCommand { .. }
        | gmc::GmcParseError::BadSequence { .. }
        | gmc::GmcParseError::HeaderReservedNotZero { .. }
        | gmc::GmcParseError::BadNoticeCommand { .. }
        | gmc::GmcParseError::NoticeSequenceZero
        | gmc::GmcParseError::NoticeStatusNotZero { .. } => NV_ERR_CHECKSUM,
    }
}

fn boot_ucode_error(error: &wpr::BootUcodeDescError) -> i32 {
    match error {
        wpr::BootUcodeDescError::BadVersion { .. } => NV_ERR_UNSUPPORTED,
        wpr::BootUcodeDescError::MonitorDisabled { .. } => NV_ERR_BAD_ARGUMENT,
        wpr::BootUcodeDescError::BootloaderRange { .. }
        | wpr::BootUcodeDescError::BootloaderParamRange { .. }
        | wpr::BootUcodeDescError::ManifestRange { .. }
        | wpr::BootUcodeDescError::MonitorDataRange { .. }
        | wpr::BootUcodeDescError::MonitorCodeRange { .. }
        | wpr::BootUcodeDescError::FbReservedSizeMismatch { .. } => NV_ERR_RANGE,
    }
}

fn wpr_meta_error(error: &wpr::WprMetaError) -> i32 {
    match error {
        wpr::WprMetaError::UcodeDesc(error) => boot_ucode_error(error),
        wpr::WprMetaError::RadixRootZero
        | wpr::WprMetaError::BootloaderZero
        | wpr::WprMetaError::SignatureZero
        | wpr::WprMetaError::SignatureBytesNot4096 { .. }
        | wpr::WprMetaError::BootloaderSizeZero => NV_ERR_BAD_ARGUMENT,
        wpr::WprMetaError::RadixRootMisaligned { .. }
        | wpr::WprMetaError::BootloaderMisaligned { .. }
        | wpr::WprMetaError::SignatureMisaligned { .. }
        | wpr::WprMetaError::FwOffsetBelowWprStart { .. }
        | wpr::WprMetaError::FwOffsetAboveBootBin { .. }
        | wpr::WprMetaError::FwImageTooLarge { .. }
        | wpr::WprMetaError::BootBinAboveFrts { .. }
        | wpr::WprMetaError::BootImageTooLarge { .. }
        | wpr::WprMetaError::BootloaderAddressOverflow { .. }
        | wpr::WprMetaError::BootloaderOffsetBeyondImage { .. }
        | wpr::WprMetaError::BootloaderSizeBeyondImage { .. } => NV_ERR_RANGE,
    }
}

fn radix_error(error: &wpr::RadixError) -> i32 {
    match error {
        wpr::RadixError::ZeroSize => NV_ERR_BAD_ARGUMENT,
        wpr::RadixError::SizeOverflow { .. }
        | wpr::RadixError::NotSingleRoot { .. }
        | wpr::RadixError::Overflow => NV_ERR_RANGE,
    }
}

fn fb_layout_error(error: &wpr::FbLayoutError) -> i32 {
    match error {
        wpr::FbLayoutError::BootloaderBytesZero | wpr::FbLayoutError::FwImageBytesZero => {
            NV_ERR_BAD_ARGUMENT
        }
        wpr::FbLayoutError::FbTooSmall { .. }
        | wpr::FbLayoutError::FbNotMiBAligned { .. }
        | wpr::FbLayoutError::WorkspaceBeyondFb { .. }
        | wpr::FbLayoutError::NoRoomForFrts { .. }
        | wpr::FbLayoutError::NoRoomForFwImage { .. }
        | wpr::FbLayoutError::NoRoomForHeap { .. } => NV_ERR_RANGE,
    }
}

fn staging_error(error: &staging::GspStageError) -> i32 {
    match error {
        staging::GspStageError::AlreadyReady => NV_ERR_STATE,
        staging::GspStageError::MissingFwImage
        | staging::GspStageError::MissingSignature
        | staging::GspStageError::MissingBootImage
        | staging::GspStageError::FwBytesZero
        | staging::GspStageError::BootBytesZero => NV_ERR_BAD_ARGUMENT,
        staging::GspStageError::FwNotPageAligned { .. }
        | staging::GspStageError::SignatureSize { .. }
        | staging::GspStageError::BootNotPageAligned { .. } => NV_ERR_RANGE,
        staging::GspStageError::UcodeDesc(error) => boot_ucode_error(error),
        staging::GspStageError::Radix(error) => radix_error(error),
    }
}

/// Offset of `slice` inside `base`, as the header's `nv_range` wants.
#[inline]
fn range_of(base: &[u8], slice: &[u8]) -> NvRange {
    let base = base.as_ptr() as usize;
    let start = slice.as_ptr() as usize;
    NvRange {
        offset: start.wrapping_sub(base) as u64,
        bytes: slice.len() as u64,
    }
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

/// Fills `out` with `NV_CRATE_GSP_FW` and this build's version.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_abi_info(out: *mut NvAbi) -> i32 {
    abi_info(out, NV_CRATE_GSP_FW)
}

/// Number of functions declared in `nv_gsp_fw.h`.
///
/// This is the declaration count (21), not the export count: one declaration
/// has no implementation in this pass, see [`crate::inventory::MISSING`].
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_function_count() -> i32 {
    21
}

/// `parse_package()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_package_parse(bytes: NvCbuf, out: *mut NvGspFwPackage) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `bytes` is the caller's read-only input for this call; `cbuf`
    // rejects null-with-length and lengths a slice cannot represent.
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // SAFETY: `out` is non-null and, per the C contract, points to a writable
    // `nv_gsp_fw_package`. The header size is read before any write.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFwPackage>()) {
        return NV_ERR_ABI;
    }
    if let Err(error) = package::parse_package(bytes) {
        return package_error(&error);
    }
    let Some(header) = package::PackageHeader::decode(bytes) else {
        return NV_ERR_TRUNCATED;
    };
    let count = header.entry_count.min(NV_GSP_FW_PACKAGE_ENTRIES as u32);
    let mut entries = [NvGspFwPackageEntry::default(); NV_GSP_FW_PACKAGE_ENTRIES];
    for (index, slot) in entries.iter_mut().take(count as usize).enumerate() {
        let base = NV_GSP_FW_PACKAGE_HEADER_BYTES + index * NV_GSP_FW_PACKAGE_ENTRY_BYTES;
        let Some(entry) = bytes.get(base..).and_then(package::PackageEntry::decode) else {
            return NV_ERR_TRUNCATED;
        };
        *slot = entry.into();
    }
    *out = NvGspFwPackage {
        hdr: hdr_for::<NvGspFwPackage>(NV_CRATE_GSP_FW),
        header: header.into(),
        entries,
        entry_count: count,
        reserved: 0,
    };
    NV_OK
}

/// `Package::get()`: the component range for `type` (1..=6).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_package_component(
    pkg: *const NvGspFwPackage,
    component_type: u32,
    out: *mut NvRange,
) -> i32 {
    if pkg.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `pkg` is non-null and the contract says it was filled by
    // `nv_gsp_fw_package_parse`; `out` is non-null and writable.
    let (pkg, out) = unsafe { (&*pkg, &mut *out) };
    if !output_fits(&pkg.hdr, size_of::<NvGspFwPackage>()) {
        return NV_ERR_ABI;
    }
    if component_type < 1 || component_type > NV_GSP_FW_PACKAGE_ENTRIES as u32 {
        return NV_ERR_BAD_ARGUMENT;
    }
    let count = (pkg.entry_count as usize).min(NV_GSP_FW_PACKAGE_ENTRIES);
    for entry in &pkg.entries[..count] {
        if entry.entry_type == component_type {
            *out = NvRange {
                offset: entry.offset,
                bytes: entry.size,
            };
            return NV_OK;
        }
    }
    NV_ERR_NOT_FOUND
}

/// `parse_booter_load()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_booter_parse(bytes: NvCbuf, out: *mut NvGspFwBooter) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only input for this call (`nv_cbuf` contract).
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_fw_booter`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFwBooter>()) {
        return NV_ERR_ABI;
    }
    let view = match booter::parse_booter_load(bytes) {
        Ok(view) => view,
        Err(error) => return booter_error(&error),
    };
    *out = NvGspFwBooter {
        hdr: hdr_for::<NvGspFwBooter>(NV_CRATE_GSP_FW),
        image: range_of(bytes, view.image),
        signatures: range_of(bytes, view.signatures),
        image_size: view.image_size,
        signature_size: view.signature_size,
        signature_count: view.signature_count,
        patch_location: view.patch_location,
        fuse_version: view.fuse_version,
        engine_id: view.engine_id,
        ucode_id: view.ucode_id,
        reserved0: [0; 4],
        os_code_offset: view.layout.os_code_offset,
        os_code_size: view.layout.os_code_size,
        os_data_offset: view.layout.os_data_offset,
        os_data_size: view.layout.os_data_size,
        app_count: view.layout.app_count,
        app_code_offset: view.layout.app_code_offset,
        app_code_size: view.layout.app_code_size,
        app_data_offset: view.layout.app_data_offset,
        app_data_size: view.layout.app_data_size,
    };
    NV_OK
}

/// `signature_for_fuse()` over the serialized view.
///
/// The crate helper needs the byte slice; the header only carries ranges, so
/// the wrapper applies the identical arithmetic (`count - 1 - fuse`, bounded
/// by `signatures.bytes`) to the view the caller already has.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_booter_signature(
    view: *const NvGspFwBooter,
    fuse_version: u32,
    out: *mut NvRange,
) -> i32 {
    if view.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers are non-null; the view was filled by
    // `nv_gsp_fw_booter_parse` and `out` is writable.
    let (view, out) = unsafe { (&*view, &mut *out) };
    if !output_fits(&view.hdr, size_of::<NvGspFwBooter>()) {
        return NV_ERR_ABI;
    }
    if view.signature_count == 0 || fuse_version >= view.signature_count {
        return NV_ERR_NOT_FOUND;
    }
    let index = u64::from(view.signature_count - 1 - fuse_version);
    let Some(start) = index.checked_mul(u64::from(view.signature_size)) else {
        return NV_ERR_RANGE;
    };
    let Some(end) = start.checked_add(u64::from(view.signature_size)) else {
        return NV_ERR_RANGE;
    };
    if view.signature_size == 0 || end > view.signatures.bytes {
        return NV_ERR_NOT_FOUND;
    }
    let Some(offset) = view.signatures.offset.checked_add(start) else {
        return NV_ERR_RANGE;
    };
    *out = NvRange {
        offset,
        bytes: u64::from(view.signature_size),
    };
    NV_OK
}

/// `parse_fwsec_v3()`: `bytes` is descriptor + image.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_fwsec_parse(bytes: NvCbuf, out: *mut NvGspFwFwsec) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only input for this call (`nv_cbuf` contract).
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_fw_fwsec`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFwFwsec>()) {
        return NV_ERR_ABI;
    }
    let Some(desc) = fwsec::FwsecDescV3::decode(bytes) else {
        return NV_ERR_TRUNCATED;
    };
    let signature_table = u64::from(desc.signature_count) * u64::from(fwsec::FWSEC_SIGNATURE_BYTES);
    let Some(descriptor_len) = (NV_GSP_FW_FWSEC_DESC_BYTES as u64).checked_add(signature_table)
    else {
        return NV_ERR_RANGE;
    };
    if descriptor_len > bytes.len() as u64 {
        return NV_ERR_TRUNCATED;
    }
    let (descriptor, image) = bytes.split_at(descriptor_len as usize);
    let view = match fwsec::parse_fwsec_v3(descriptor, image) {
        Ok(view) => view,
        Err(error) => return fwsec_error(&error),
    };
    *out = NvGspFwFwsec {
        hdr: hdr_for::<NvGspFwFwsec>(NV_CRATE_GSP_FW),
        desc: view.desc.into(),
        image: NvRange {
            offset: descriptor_len,
            bytes: image.len() as u64,
        },
        signatures: NvRange {
            offset: NV_GSP_FW_FWSEC_DESC_BYTES as u64,
            bytes: signature_table,
        },
        signature_size: view.signature_size,
        reserved: 0,
    };
    NV_OK
}

/// `fwsec_signature_for_fuse()` over the serialized view.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_fwsec_signature(
    view: *const NvGspFwFwsec,
    fuse_version: u32,
    out: *mut NvRange,
) -> i32 {
    if view.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers are non-null; the view was filled by
    // `nv_gsp_fw_fwsec_parse` and `out` is writable.
    let (view, out) = unsafe { (&*view, &mut *out) };
    if !output_fits(&view.hdr, size_of::<NvGspFwFwsec>()) {
        return NV_ERR_ABI;
    }
    if fuse_version >= 16 || (view.desc.signature_versions & (1u16 << fuse_version)) == 0 {
        return NV_ERR_NOT_FOUND;
    }
    let lower = view.desc.signature_versions & ((1u16 << fuse_version) - 1);
    let index = lower.count_ones();
    if index >= u32::from(view.desc.signature_count) || view.signature_size == 0 {
        return NV_ERR_NOT_FOUND;
    }
    let Some(start) = u64::from(index).checked_mul(u64::from(view.signature_size)) else {
        return NV_ERR_RANGE;
    };
    let Some(end) = start.checked_add(u64::from(view.signature_size)) else {
        return NV_ERR_RANGE;
    };
    if end > view.signatures.bytes {
        return NV_ERR_NOT_FOUND;
    }
    let Some(offset) = view.signatures.offset.checked_add(start) else {
        return NV_ERR_RANGE;
    };
    *out = NvRange {
        offset,
        bytes: u64::from(view.signature_size),
    };
    NV_OK
}

// NOTE: `nv_gsp_fw_fwsec_patch_frts` is intentionally not defined here.
// `fwsec::patch_fwsec_frts` copies `view.image` into the output buffer, but the
// header passes only `nv_range`s relative to the buffer that was given to
// `nv_gsp_fw_fwsec_parse` -- the bytes themselves are not reachable from this
// signature. See `inventory::MISSING` and docs/PORT-nv-ffi.md §3.

/// `parse_vbios_fwsec()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_vbios_fwsec_parse(rom: NvCbuf, out: *mut NvGspFwVbiosFwsec) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only ROM snapshot for this call (`nv_cbuf` contract).
    let rom = match unsafe { cbuf(rom) } {
        Ok(rom) => rom,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_fw_vbios_fwsec`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFwVbiosFwsec>()) {
        return NV_ERR_ABI;
    }
    let view = match vbios::parse_vbios_fwsec(rom) {
        Ok(view) => view,
        Err(error) => return vbios_error(&error),
    };
    let descriptor_bytes = view.fwsec.desc.declared_bytes();
    *out = NvGspFwVbiosFwsec {
        hdr: hdr_for::<NvGspFwVbiosFwsec>(NV_CRATE_GSP_FW),
        descriptor: NvRange {
            offset: u64::from(view.descriptor_offset),
            bytes: u64::from(descriptor_bytes),
        },
        image: NvRange {
            offset: u64::from(view.descriptor_offset) + u64::from(descriptor_bytes),
            bytes: u64::from(view.fwsec.desc.stored_size),
        },
        bios_size: view.bios_size,
        expansion_offset: view.expansion_offset,
        bit_offset: view.bit_offset,
        falcon_table_offset: view.falcon_table_offset,
        descriptor_offset: view.descriptor_offset,
        dma_image_size: view.dma_image_size,
        target_id: view.target_id,
        reserved0: [0; 3],
    };
    NV_OK
}

/// `SequencerProgram::decode() + validate()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_sequencer_validate(message: NvCbuf, out: *mut NvGspFwSequencer) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only message for this call (`nv_cbuf` contract).
    let message = match unsafe { cbuf(message) } {
        Ok(message) => message,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_fw_sequencer`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFwSequencer>()) {
        return NV_ERR_ABI;
    }
    let program = match sequencer::SequencerProgram::decode(message) {
        Ok(program) => program,
        Err(error) => return sequencer_error(&error),
    };
    let validated = match program.validate() {
        Ok(validated) => validated,
        Err(error) => return sequencer_error(&error),
    };
    *out = NvGspFwSequencer {
        hdr: hdr_for::<NvGspFwSequencer>(NV_CRATE_GSP_FW),
        command_end: program.command_end(),
        header_words: (sequencer::PARAMS_OFFSET / 4) as u32,
        validated,
        reserved: 0,
    };
    NV_OK
}

/// `SequencerProgram::instruction(index)`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_sequencer_instruction(
    message: NvCbuf,
    index: u32,
    out: *mut NvGspFwInstruction,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only message for this call (`nv_cbuf` contract).
    let message = match unsafe { cbuf(message) } {
        Ok(message) => message,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_fw_instruction`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFwInstruction>()) {
        return NV_ERR_ABI;
    }
    let program = match sequencer::SequencerProgram::decode(message) {
        Ok(program) => program,
        Err(error) => return sequencer_error(&error),
    };
    let (instruction, _next) = match program.instruction(index as usize) {
        Ok(pair) => pair,
        Err(error) => return sequencer_error(&error),
    };
    *out = NvGspFwInstruction {
        hdr: hdr_for::<NvGspFwInstruction>(NV_CRATE_GSP_FW),
        opcode: instruction.opcode(),
        payload_words: instruction.payload_words(),
        word_index: index,
        reserved: 0,
    };
    NV_OK
}

/// `build_gmc_init()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_gmc_build_init(
    system: *const NvGspFwSystemInfo,
    registry: NvCbuf,
    record: NvBuf,
    out_message_bytes: *mut u64,
) -> i32 {
    if system.is_null() || out_message_bytes.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `system` is non-null and points to a const input struct; its
    // header size is checked before any field is read.
    let system = unsafe { &*system };
    if !input_covers::<NvGspFwSystemInfo>(&system.hdr) {
        return NV_ERR_ABI;
    }
    // A null `registry.data` is the header's "may be empty"; a non-null pointer
    // with a non-zero length is validated by `cbuf`. A non-null pointer with
    // length 0 stays `Some(&[])`, which is the C++ "present but empty" case.
    let registry_slice = if registry.data.is_null() {
        None
    } else {
        // SAFETY: caller's read-only registry blob for this call.
        match unsafe { cbuf(registry) } {
            Ok(slice) => Some(slice),
            Err(status) => return status,
        }
    };
    // SAFETY: caller's writable output buffer for this call (`nv_buf` contract).
    let record = match unsafe { buf(record) } {
        Ok(record) => record,
        Err(status) => return status,
    };
    let parameters: gmc::GspSystemInfoParameters = (*system).into();
    let message_bytes = match gmc::build_gmc_init(record, &parameters, registry_slice) {
        Ok(bytes) => bytes,
        Err(error) => return gmc_build_error(&error),
    };
    // SAFETY: `out_message_bytes` was checked non-null and the C contract says
    // it points to a writable u64.
    unsafe { *out_message_bytes = u64::from(message_bytes) };
    NV_OK
}

/// `parse_gmc_init_response()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_gmc_parse_response(record: NvCbuf, out: *mut NvGspFwGmcHeader) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only record for this call (`nv_cbuf` contract).
    let record = match unsafe { cbuf(record) } {
        Ok(record) => record,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_fw_gmc_header` (a fixed value type, so
    // it carries no `nv_abi` header to validate).
    let out = unsafe { &mut *out };
    match gmc::parse_gmc_init_response(record) {
        Ok(header) => {
            *out = header.into();
            NV_OK
        }
        Err(error) => gmc_parse_error(&error),
    }
}

/// `parse_gmc_mmu_notice615()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_gmc_mmu_notice(packet: NvCbuf, out: *mut NvGspFwGmcHeader) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's read-only packet for this call (`nv_cbuf` contract).
    let packet = match unsafe { cbuf(packet) } {
        Ok(packet) => packet,
        Err(status) => return status,
    };
    // SAFETY: non-null writable `nv_gsp_fw_gmc_header` (fixed value type).
    let out = unsafe { &mut *out };
    match gmc::parse_gmc_mmu_notice615(packet) {
        Ok(header) => {
            *out = header.into();
            NV_OK
        }
        Err(error) => gmc_parse_error(&error),
    }
}

/// `build_ad103_wpr_meta()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_wpr_build_meta(
    fb: *const NvGspFwFbLayout,
    desc: *const NvGspFwBootUcodeDesc,
    boot_image_bytes: u64,
    fw_image_bytes: u64,
    dma: *const NvGspFwBootDma,
    out: *mut NvGspFwWprMeta,
) -> i32 {
    if fb.is_null() || desc.is_null() || dma.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: all pointers are non-null; `fb` carries a header that is checked
    // before its fields are read, `desc` is a fixed 84-byte image, `dma` is a
    // fixed value type, and `out` is writable.
    let (fb, desc, dma, out) = unsafe { (&*fb, &*desc, &*dma, &mut *out) };
    if !input_covers::<NvGspFwFbLayout>(&fb.hdr) {
        return NV_ERR_ABI;
    }
    let Some(desc) = wpr::BootUcodeDesc::decode(&desc.bytes) else {
        return NV_ERR_TRUNCATED;
    };
    let layout: wpr::FbLayout = (*fb).into();
    let dma: wpr::BootDma = (*dma).into();
    match wpr::build_ad103_wpr_meta(&layout, &desc, boot_image_bytes, fw_image_bytes, &dma) {
        Ok(meta) => {
            *out = meta.into();
            NV_OK
        }
        Err(error) => wpr_meta_error(&error),
    }
}

/// `plan_ad103_fb_layout()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_wpr_plan_fb(
    fb_size: u64,
    workspace_valid: i32,
    workspace_offset: u64,
    bootloader_bytes: u64,
    fw_image_bytes: u64,
    out: *mut NvGspFwFbLayout,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null writable `nv_gsp_fw_fb_layout`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFwFbLayout>()) {
        return NV_ERR_ABI;
    }
    match wpr::plan_ad103_fb_layout(
        fb_size,
        workspace_valid != 0,
        workspace_offset,
        bootloader_bytes,
        fw_image_bytes,
    ) {
        Ok(layout) => {
            let mut result: NvGspFwFbLayout = layout.into();
            result.hdr = hdr_for::<NvGspFwFbLayout>(NV_CRATE_GSP_FW);
            *out = result;
            NV_OK
        }
        Err(error) => fb_layout_error(&error),
    }
}

/// `radix_layout()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_wpr_radix_layout(
    image_bytes: u64,
    pages: *mut u64,
    offsets: *mut u64,
    out_table_bytes: *mut u64,
    out_padded_data_bytes: *mut u64,
) -> i32 {
    if pages.is_null()
        || offsets.is_null()
        || out_table_bytes.is_null()
        || out_padded_data_bytes.is_null()
    {
        return NV_ERR_BAD_ARGUMENT;
    }
    let layout = match wpr::radix_layout(image_bytes) {
        Ok(layout) => layout,
        Err(error) => return radix_error(&error),
    };
    // SAFETY: all four pointers were checked non-null; the C contract says the
    // arrays hold four u64 each and the scalars one u64 each.
    unsafe {
        core::ptr::copy_nonoverlapping(layout.pages.as_ptr(), pages, 4);
        core::ptr::copy_nonoverlapping(layout.offset.as_ptr(), offsets, 4);
        *out_table_bytes = layout.table_bytes;
        *out_padded_data_bytes = layout.padded_data_bytes;
    }
    NV_OK
}

/// `build_gsp_arguments()`: 184-byte `GspArgumentsCached` image.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_initargs_build(
    queue_root_bus: u64,
    bindata_radix: u64,
    bindata_bytes: u64,
    state_monitor_bus: u64,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller's writable output buffer for this call (`nv_buf` contract).
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    if out.len() < initargs::GSP_ARGUMENTS_BYTES {
        // SAFETY: `out_written` was checked non-null.
        unsafe { *out_written = initargs::GSP_ARGUMENTS_BYTES as u64 };
        return NV_ERR_NO_SPACE;
    }
    let arguments = initargs::build_gsp_arguments(
        queue_root_bus,
        bindata_radix,
        bindata_bytes,
        state_monitor_bus,
    );
    if !arguments.write_to(out) {
        return NV_ERR_NO_SPACE;
    }
    // SAFETY: `out_written` was checked non-null.
    unsafe { *out_written = initargs::GSP_ARGUMENTS_BYTES as u64 };
    NV_OK
}

/// `gsp_staging_checks()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_staging_check(
    ready: i32,
    has_fw: i32,
    fw_bytes: u64,
    has_signature: i32,
    signature_bytes: u64,
    has_boot: i32,
    boot_bytes: u64,
    desc: *const NvGspFwBootUcodeDesc,
    out: *mut NvGspFwStagingPlan,
) -> i32 {
    if desc.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers are non-null; `desc` is a fixed 84-byte image and
    // `out` is writable.
    let (desc, out) = unsafe { (&*desc, &mut *out) };
    if !output_fits(&out.hdr, size_of::<NvGspFwStagingPlan>()) {
        return NV_ERR_ABI;
    }
    let Some(desc) = wpr::BootUcodeDesc::decode(&desc.bytes) else {
        return NV_ERR_TRUNCATED;
    };
    match staging::gsp_staging_checks(
        ready != 0,
        has_fw != 0,
        fw_bytes,
        has_signature != 0,
        signature_bytes,
        has_boot != 0,
        boot_bytes,
        &desc,
    ) {
        Ok(plan) => {
            *out = NvGspFwStagingPlan {
                hdr: hdr_for::<NvGspFwStagingPlan>(NV_CRATE_GSP_FW),
                firmware_bytes: plan.firmware_bytes,
                signature_bytes: plan.signature_bytes,
                bootloader_bytes: plan.bootloader_bytes,
                metadata_bytes: plan.metadata_bytes,
                radix_pages: plan.radix.pages,
                radix_offset: plan.radix.offset,
                radix_table_bytes: plan.radix.table_bytes,
                radix_padded_data_bytes: plan.radix.padded_data_bytes,
            };
            NV_OK
        }
        Err(error) => staging_error(&error),
    }
}

/// The build-time 570.144 AD10x unload blob (`UNLOAD_AD10X`, `.rodata` lifetime).
/// Returns `NV_ERR_NOT_FOUND` when the library was built without one.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_unload_blob(out: *mut NvCbuf) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let blob: &'static [u8] = nvgsp_fw::UNLOAD_AD10X;
    if blob.is_empty() {
        return NV_ERR_NOT_FOUND;
    }
    // SAFETY: `out` is non-null and writable; the pointer/length pair refers to
    // the staticlib's `.rodata` and stays valid for the process lifetime.
    unsafe {
        *out = NvCbuf {
            data: blob.as_ptr(),
            len: blob.len(),
        };
    }
    NV_OK
}
