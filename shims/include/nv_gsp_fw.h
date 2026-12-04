/*
 * nv_gsp_fw.h - nvgsp-fw: GSP firmware/VBIOS/WPR/package/GMC parsers.
 *
 * Rust crate:  crates/nvgsp-fw   (#![no_std], no alloc, #![forbid(unsafe_code)])
 * Source of truth: NVGspCore/{NVGspBooterUnloadBlob,NVGspPackage,NVGspVbios,
 *                  NVGspFwsec*,NVGspWpr*,NVGspGmcInit,NVGspStaging,NVGspSequencer}.hpp
 * Shim entry points: NVGspControl::start() / executeBoot() / stagePackage()
 *                  (NVGspControl.cpp), which own every allocation and register
 *                  write.  This header only parses bytes and builds records.
 *
 * Every result struct starts with nv_abi hdr.  Ranges are relative to the input
 * buffer that was passed to the parse call, so a caller can hand the same bytes
 * to the booter without a second copy.
 */

#ifndef NV_GSP_FW_H
#define NV_GSP_FW_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_GSP_FW_ABI_VERSION 1u

/* ------------------------------------------------------------------------- */
/* ABI image structs (repr(C) in the crate; sizes asserted there)            */
/* ------------------------------------------------------------------------- */

#define NV_GSP_FW_PACKAGE_HEADER_BYTES 32u
#define NV_GSP_FW_PACKAGE_ENTRY_BYTES 32u
#define NV_GSP_FW_PACKAGE_ENTRIES 6u
#define NV_GSP_FW_FWSEC_DESC_BYTES 44u
#define NV_GSP_FW_WPR_META_BYTES 256u
#define NV_GSP_FW_BOOT_UCODE_DESC_BYTES 84u
#define NV_GSP_FW_GMC_HEADER_BYTES 40u

/* Package header: nvgsp_fw::package::PackageHeader. */
typedef struct nv_gsp_fw_package_header {
    uint8_t magic[8];
    uint32_t version;
    uint32_t entry_count;
    uint64_t total_bytes;
    uint64_t reserved;
} nv_gsp_fw_package_header;

/* Package entry: nvgsp_fw::package::PackageEntry. */
typedef struct nv_gsp_fw_package_entry {
    uint32_t entry_type;
    uint32_t flags;
    uint64_t offset;
    uint64_t size;
    uint64_t reserved;
} nv_gsp_fw_package_entry;

/* Fwsec V3 descriptor: nvgsp_fw::fwsec::FwsecDescV3 (44 bytes). */
typedef struct nv_gsp_fw_fwsec_desc {
    uint32_t vdesc;
    uint32_t stored_size;
    uint32_t pkc_data_offset;
    uint32_t interface_offset;
    uint32_t imem_phys_base;
    uint32_t imem_load_size;
    uint32_t imem_virt_base;
    uint32_t dmem_phys_base;
    uint32_t dmem_load_size;
    uint16_t engine_id_mask;
    uint8_t ucode_id;
    uint8_t signature_count;
    uint16_t signature_versions;
    uint16_t reserved;
} nv_gsp_fw_fwsec_desc;

/* WPR metadata: nvgsp_fw::wpr::WprMeta, exactly the 256-byte ABI image. */
typedef struct nv_gsp_fw_wpr_meta {
    uint64_t magic;
    uint64_t revision;
    uint64_t sysmem_addr_of_radix3_elf;
    uint64_t size_of_radix3_elf;
    uint64_t sysmem_addr_of_bootloader;
    uint64_t size_of_bootloader;
    uint64_t bootloader_code_offset;
    uint64_t bootloader_data_offset;
    uint64_t bootloader_manifest_offset;
    uint64_t sysmem_addr_of_signature;
    uint64_t size_of_signature;
    uint64_t gsp_fw_rsvd_start;
    uint64_t non_wpr_heap_offset;
    uint64_t non_wpr_heap_size;
    uint64_t gsp_fw_wpr_start;
    uint64_t gsp_fw_heap_offset;
    uint64_t gsp_fw_heap_size;
    uint64_t gsp_fw_offset;
    uint64_t boot_bin_offset;
    uint64_t frts_offset;
    uint64_t frts_size;
    uint64_t gsp_fw_wpr_end;
    uint64_t fb_size;
    uint64_t vga_workspace_offset;
    uint64_t vga_workspace_size;
    uint64_t boot_count;
    uint64_t partition_rpc_addr;
    uint16_t partition_rpc_request_offset;
    uint16_t partition_rpc_reply_offset;
    uint32_t elf_code_offset;
    uint32_t elf_data_offset;
    uint32_t elf_code_size;
    uint32_t elf_data_size;
    uint32_t ls_ucode_version;
    uint8_t gsp_fw_heap_vf_partition_count;
    uint8_t flags;
    uint8_t padding[2];
    uint32_t pmu_reserved_size;
    uint64_t verified;
} nv_gsp_fw_wpr_meta;

/* Boot ucode descriptor, kept as its 84-byte ABI image because the crate's
 * decoder is the only consumer.  nvgsp_fw::wpr::BootUcodeDesc::decode(). */
typedef struct nv_gsp_fw_boot_ucode_desc {
    uint8_t bytes[NV_GSP_FW_BOOT_UCODE_DESC_BYTES];
} nv_gsp_fw_boot_ucode_desc;

/* GSP queue element / GMC header: nvgsp_fw::gmc::GmcHeader. */
typedef struct nv_gsp_fw_gmc_header {
    uint32_t command;
    uint32_t size;
    uint64_t sequence;
    uint32_t status_or_max_response;
    uint32_t reserved[5];
} nv_gsp_fw_gmc_header;

/* `GspSystemInfoParameters` (NVGspInitAbi.hpp:85-94).  `hypervisor_type`
 * defaults to 4 = OS_HYPERVISOR_UNKNOWN. */
typedef struct nv_gsp_fw_system_info {
    nv_abi hdr;
    uint64_t bar0;
    uint64_t bar1;
    uint64_t bar2;
    uint64_t domain_bus_device;
    uint64_t console_mem_size;
    uint64_t max_user_va;
    uint32_t pci_device_id;
    uint32_t pci_sub_device_id;
    uint32_t pci_revision_id;
    uint32_t pcie_link_cap;
    uint8_t gpu_behind_bridge;
    uint8_t flr_supported;
    uint8_t bar0_is_64_bit;
    uint8_t mnoc_available;
    uint8_t is_primary;
    uint8_t route_display_interrupts_to_cpu;
    uint32_t hypervisor_type;
    uint32_t virtual_config_bits;
    uint8_t is_passthru;
} nv_gsp_fw_system_info;

/* ------------------------------------------------------------------------- */
/* Parse results                                                             */
/* ------------------------------------------------------------------------- */

typedef struct nv_gsp_fw_package {
    nv_abi hdr;
    nv_gsp_fw_package_header header;
    nv_gsp_fw_package_entry entries[NV_GSP_FW_PACKAGE_ENTRIES];
    uint32_t entry_count; /* entries actually present */
    uint32_t reserved;
} nv_gsp_fw_package;

typedef struct nv_gsp_fw_booter {
    nv_abi hdr;
    nv_range image;            /* view.image */
    nv_range signatures;       /* view.signatures */
    uint32_t image_size;
    uint32_t signature_size;
    uint32_t signature_count;
    uint32_t patch_location;
    uint32_t fuse_version;
    uint32_t engine_id;
    uint32_t ucode_id;
    uint8_t reserved0[4];
    /* FalconLayout (NVGspBooter.hpp:19-22), 36 bytes, field order preserved. */
    uint32_t os_code_offset;
    uint32_t os_code_size;
    uint32_t os_data_offset;
    uint32_t os_data_size;
    uint32_t app_count;
    uint32_t app_code_offset;
    uint32_t app_code_size;
    uint32_t app_data_offset;
    uint32_t app_data_size;
} nv_gsp_fw_booter;

typedef struct nv_gsp_fw_fwsec {
    nv_abi hdr;
    nv_gsp_fw_fwsec_desc desc;
    nv_range image;      /* desc.stored_size bytes from the input */
    nv_range signatures; /* starts after the 44-byte descriptor */
    uint32_t signature_size;
    uint32_t reserved;
} nv_gsp_fw_fwsec;

typedef struct nv_gsp_fw_vbios_fwsec {
    nv_abi hdr;
    nv_range descriptor; /* where the FwsecDescV3 lives inside the ROM */
    nv_range image;      /* DMA image inside the ROM */
    uint32_t bios_size;
    uint32_t expansion_offset;
    uint32_t bit_offset;
    uint32_t falcon_table_offset;
    uint32_t descriptor_offset;
    uint32_t dma_image_size;
    uint8_t target_id;
    uint8_t reserved0[3];
} nv_gsp_fw_vbios_fwsec;

/* nvgsp_fw::sequencer::{SequencerHeader, SequencerProgram}. */
typedef struct nv_gsp_fw_sequencer {
    nv_abi hdr;
    uint32_t command_end;   /* first word past the command list */
    uint32_t header_words;  /* words consumed by the header (20) */
    uint32_t validated;     /* instruction slots validated, out */
    uint32_t reserved;
} nv_gsp_fw_sequencer;

typedef struct nv_gsp_fw_instruction {
    nv_abi hdr;
    uint32_t opcode;
    uint32_t payload_words;
    uint32_t word_index; /* index of the opcode word */
    uint32_t reserved;
} nv_gsp_fw_instruction;

typedef struct nv_gsp_fw_staging_plan {
    nv_abi hdr;
    uint64_t firmware_bytes;
    uint64_t signature_bytes;
    uint64_t bootloader_bytes;
    uint64_t metadata_bytes;
    /* RadixLayout (NVGspAbi.hpp:67-72): [0]=root, [1..3] = lower levels. */
    uint64_t radix_pages[4];
    uint64_t radix_offset[4];
    uint64_t radix_table_bytes;
    uint64_t radix_padded_data_bytes;
} nv_gsp_fw_staging_plan;

/* FbLayout (NVGspFbLayout.hpp:12-27), 112 bytes, field order preserved. */
typedef struct nv_gsp_fw_fb_layout {
    nv_abi hdr;
    uint64_t fb_size;
    uint64_t vga_workspace_offset;
    uint64_t vga_workspace_size;
    uint64_t gsp_fw_wpr_end;
    uint64_t frts_offset;
    uint64_t frts_size;
    uint64_t boot_bin_offset;
    uint64_t gsp_fw_offset;
    uint64_t gsp_fw_heap_offset;
    uint64_t gsp_fw_heap_size;
    uint64_t gsp_fw_wpr_start;
    uint64_t non_wpr_heap_offset;
    uint64_t non_wpr_heap_size;
    uint64_t gsp_fw_rsvd_start;
} nv_gsp_fw_fb_layout;

/* BootDma (NVGspBoot.hpp:24-29). */
typedef struct nv_gsp_fw_boot_dma {
    uint64_t radix_root;
    uint64_t bootloader;
    uint64_t signature;
    uint64_t signature_bytes;
} nv_gsp_fw_boot_dma;

/* ------------------------------------------------------------------------- */
/* Functions                                                                 */
/* ------------------------------------------------------------------------- */

/* Fills `out` with crate id/version.  Every header has this entry point. */
NV_API int32_t nv_gsp_fw_abi_info(nv_abi *out);

/* Number of functions declared in this header, for link-time self checks.
 * Returns the count as a positive value. */
NV_API int32_t nv_gsp_fw_function_count(void);

/* parse_package(): `bytes` is the whole admin package. */
NV_API int32_t nv_gsp_fw_package_parse(nv_cbuf bytes, nv_gsp_fw_package *out);

/* Package::get(): returns the component range for `type`
 * (PACKAGE_TYPE_FW_IMAGE 1 .. PACKAGE_TYPE_UCODES 6). */
NV_API int32_t nv_gsp_fw_package_component(const nv_gsp_fw_package *pkg,
                                           uint32_t type, nv_range *out);

/* parse_booter_load(). */
NV_API int32_t nv_gsp_fw_booter_parse(nv_cbuf bytes, nv_gsp_fw_booter *out);

/* signature_for_fuse(): range of the 384-byte signature for `fuse_version`. */
NV_API int32_t nv_gsp_fw_booter_signature(const nv_gsp_fw_booter *view,
                                          uint32_t fuse_version, nv_range *out);

/* parse_fwsec_v3(): `bytes` is descriptor + image + signature table. */
NV_API int32_t nv_gsp_fw_fwsec_parse(nv_cbuf bytes, nv_gsp_fw_fwsec *out);

/* fwsec_signature_for_fuse(): index into view.signatures. */
NV_API int32_t nv_gsp_fw_fwsec_signature(const nv_gsp_fw_fwsec *view,
                                         uint32_t fuse_version, nv_range *out);

/* patch_fwsec_frts(): copies the image into `output`, patches the selected
 * signature and the DMEM mapper.  `init_command` is INIT_COMMAND_FRTS 0x15 or
 * INIT_COMMAND_SB 0x19. */
NV_API int32_t nv_gsp_fw_fwsec_patch_frts(const nv_gsp_fw_fwsec *view,
                                          uint32_t fuse_version,
                                          uint64_t frts_offset,
                                          uint32_t init_command,
                                          nv_buf output,
                                          uint64_t *out_written);

/* parse_vbios_fwsec(): locates the FWSEC descriptor and DMA image in `rom`. */
NV_API int32_t nv_gsp_fw_vbios_fwsec_parse(nv_cbuf rom,
                                           nv_gsp_fw_vbios_fwsec *out);

/* SequencerProgram::decode + validate: pure message decode. */
NV_API int32_t nv_gsp_fw_sequencer_validate(nv_cbuf message,
                                            nv_gsp_fw_sequencer *out);

/* SequencerProgram::instruction(): decodes one slot. */
NV_API int32_t nv_gsp_fw_sequencer_instruction(nv_cbuf message,
                                               uint32_t index,
                                               nv_gsp_fw_instruction *out);

/* build_gmc_init(): writes the MCTP payload into `record`; returns its size. */
NV_API int32_t nv_gsp_fw_gmc_build_init(const nv_gsp_fw_system_info *system,
                                        nv_cbuf registry, /* may be empty */
                                        nv_buf record,
                                        uint64_t *out_message_bytes);

/* parse_gmc_init_response(). */
NV_API int32_t nv_gsp_fw_gmc_parse_response(nv_cbuf record,
                                            nv_gsp_fw_gmc_header *out);

/* parse_gmc_mmu_notice615(). */
NV_API int32_t nv_gsp_fw_gmc_mmu_notice(nv_cbuf packet,
                                        nv_gsp_fw_gmc_header *out);

/* build_ad103_wpr_meta(): fills a 256-byte WprMeta from an FbLayout, the boot
 * ucode descriptor, the two image sizes and the DMA base addresses. */
NV_API int32_t nv_gsp_fw_wpr_build_meta(const nv_gsp_fw_fb_layout *fb,
                                        const nv_gsp_fw_boot_ucode_desc *desc,
                                        uint64_t boot_image_bytes,
                                        uint64_t fw_image_bytes,
                                        const nv_gsp_fw_boot_dma *dma,
                                        nv_gsp_fw_wpr_meta *out);

/* plan_ad103_fb_layout(): WPR/heap/FW/FRTS placement for `fb_size`. */
NV_API int32_t nv_gsp_fw_wpr_plan_fb(uint64_t fb_size,
                                     int workspace_valid,
                                     uint64_t workspace_offset,
                                     uint64_t bootloader_bytes,
                                     uint64_t fw_image_bytes,
                                     nv_gsp_fw_fb_layout *out);

/* radix_layout(): page/offset geometry of the radix3 ELF tables
 * (nvgsp_fw::wpr::RadixLayout, 80 bytes). */
NV_API int32_t nv_gsp_fw_wpr_radix_layout(uint64_t image_bytes,
                                          uint64_t pages[4],
                                          uint64_t offsets[4],
                                          uint64_t *out_table_bytes,
                                          uint64_t *out_padded_data_bytes);

/* build_gsp_arguments(): 184-byte GspArgumentsCached image. */
NV_API int32_t nv_gsp_fw_initargs_build(uint64_t queue_root_bus,
                                        uint64_t bindata_radix,
                                        uint64_t bindata_bytes,
                                        uint64_t state_monitor_bus,
                                        nv_buf out, /* >= 184 bytes */
                                        uint64_t *out_written);

/* gsp_staging_checks(): allocation sizes for GspStaging::stage. */
NV_API int32_t nv_gsp_fw_staging_check(int ready,
                                      int has_fw, uint64_t fw_bytes,
                                      int has_signature, uint64_t signature_bytes,
                                      int has_boot, uint64_t boot_bytes,
                                      const nv_gsp_fw_boot_ucode_desc *desc,
                                      nv_gsp_fw_staging_plan *out);

/* The bundled 570.144 AD10x unload blob, for BooterStaging::unload. */
NV_API int32_t nv_gsp_fw_unload_blob(nv_cbuf *out);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_GSP_FW_H */
