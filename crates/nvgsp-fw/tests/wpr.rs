//! WPR metadata layout, RISC-V boot descriptor, radix planner and the AD103
//! framebuffer layout planner.

use core::mem::{offset_of, size_of};

use nvgsp_fw::wpr::{
    BOOT_UCODE_DESC_BYTES, BootDma, BootUcodeDesc, BootUcodeDescError, FbLayout, FbLayoutError,
    GIB, MIB, RadixError, RadixFillError, RadixLayout, WPR_META_BYTES, WPR_META_MAGIC,
    WPR_META_REVISION, WPR_META_VERIFIED, WprMeta, WprMetaError, ad103_heap_size, align_down,
    align_up, build_ad103_wpr_meta, fill_radix_tables, image_range, plan_ad103_fb_layout,
    radix_layout, valid_boot_ucode_desc,
};

#[test]
fn struct_sizes_match_the_cpp_static_asserts() {
    assert_eq!(size_of::<WprMeta>(), WPR_META_BYTES);
    assert_eq!(size_of::<WprMeta>(), 256);
    assert_eq!(size_of::<BootUcodeDesc>(), BOOT_UCODE_DESC_BYTES);
    assert_eq!(size_of::<BootUcodeDesc>(), 84);
    assert_eq!(size_of::<FbLayout>(), 14 * 8);
    assert_eq!(size_of::<RadixLayout>(), 80);
    assert_eq!(offset_of!(WprMeta, sysmem_addr_of_radix3_elf), 16);
    assert_eq!(offset_of!(WprMeta, sysmem_addr_of_bootloader), 32);
    assert_eq!(offset_of!(WprMeta, gsp_fw_wpr_start), 112);
    assert_eq!(offset_of!(WprMeta, gsp_fw_heap_size), 128);
    assert_eq!(offset_of!(WprMeta, boot_count), 200);
    assert_eq!(offset_of!(WprMeta, flags), 241);
    assert_eq!(offset_of!(WprMeta, verified), 248);
    assert_eq!(offset_of!(BootUcodeDesc, manifest_offset), 32);
    assert_eq!(offset_of!(BootUcodeDesc, monitor_code_offset), 48);
}

#[test]
fn wpr_meta_round_trips() {
    let mut meta = WprMeta::default();
    for (index, field) in [
        &mut meta.magic,
        &mut meta.revision,
        &mut meta.sysmem_addr_of_radix3_elf,
        &mut meta.size_of_radix3_elf,
        &mut meta.sysmem_addr_of_bootloader,
        &mut meta.size_of_bootloader,
        &mut meta.bootloader_code_offset,
        &mut meta.bootloader_data_offset,
        &mut meta.bootloader_manifest_offset,
        &mut meta.sysmem_addr_of_signature,
        &mut meta.size_of_signature,
        &mut meta.gsp_fw_rsvd_start,
        &mut meta.non_wpr_heap_offset,
        &mut meta.non_wpr_heap_size,
        &mut meta.gsp_fw_wpr_start,
        &mut meta.gsp_fw_heap_offset,
        &mut meta.gsp_fw_heap_size,
        &mut meta.gsp_fw_offset,
        &mut meta.boot_bin_offset,
        &mut meta.frts_offset,
        &mut meta.frts_size,
        &mut meta.gsp_fw_wpr_end,
        &mut meta.fb_size,
        &mut meta.vga_workspace_offset,
        &mut meta.vga_workspace_size,
        &mut meta.boot_count,
        &mut meta.partition_rpc_addr,
    ]
    .into_iter()
    .enumerate()
    {
        *field = 0x1000_0000_0000_0000 + index as u64;
    }
    meta.partition_rpc_request_offset = 0x1234;
    meta.partition_rpc_reply_offset = 0x5678;
    meta.elf_code_offset = 1;
    meta.elf_data_offset = 2;
    meta.elf_code_size = 3;
    meta.elf_data_size = 4;
    meta.ls_ucode_version = 5;
    meta.gsp_fw_heap_vf_partition_count = 6;
    meta.flags = 7;
    meta.padding = [8, 9];
    meta.pmu_reserved_size = 10;
    meta.verified = WPR_META_VERIFIED;

    let mut bytes = [0u8; WPR_META_BYTES];
    assert!(meta.write_to(&mut bytes));
    assert_eq!(WprMeta::from_bytes(&bytes), Some(meta));
    assert_eq!(
        u64::from_le_bytes(bytes[0..8].try_into().unwrap()),
        0x1000_0000_0000_0000
    );
    assert_eq!(bytes[241], 7);
    assert_eq!(bytes[242], 8);
    assert_eq!(bytes[243], 9);
    assert_eq!(bytes[248], 0xa0);
    assert!(WprMeta::from_bytes(&bytes[..255]).is_none());
}

fn valid_desc(boot_bytes: u64) -> BootUcodeDesc {
    BootUcodeDesc {
        version: 5,
        bootloader_offset: 0x100,
        bootloader_size: 0x100,
        bootloader_param_offset: 0x200,
        bootloader_param_size: 0x40,
        riscv_elf_offset: 0x300,
        riscv_elf_size: 0x400,
        app_version: 0x0d0e0f10,
        manifest_offset: 0x800,
        manifest_size: 0x100,
        monitor_data_offset: 0x900,
        monitor_data_size: 0x80,
        monitor_code_offset: 0xa00,
        monitor_code_size: 0x200,
        monitor_enabled: 1,
        swbrom_code_offset: 0,
        swbrom_code_size: 0,
        swbrom_data_offset: 0,
        swbrom_data_size: 0,
        fb_reserved_size: boot_bytes as u32,
        signed_as_code: 0,
    }
}

fn valid_fb() -> FbLayout {
    plan_ad103_fb_layout(16 * GIB, false, 0, 0x10000, 27 * MIB).expect("layout")
}

#[test]
fn boot_ucode_desc_validation_matches_the_cpp() {
    let desc = valid_desc(0x1000);
    assert!(valid_boot_ucode_desc(&desc, 0x1000).is_ok());

    let mut bad = desc;
    bad.version = 4;
    assert_eq!(
        valid_boot_ucode_desc(&bad, 0x1000).unwrap_err(),
        BootUcodeDescError::BadVersion { version: 4 }
    );

    let mut bad = desc;
    bad.monitor_enabled = 0;
    assert_eq!(
        valid_boot_ucode_desc(&bad, 0x1000).unwrap_err(),
        BootUcodeDescError::MonitorDisabled { enabled: 0 }
    );

    let mut bad = desc;
    bad.bootloader_size = 0;
    assert!(matches!(
        valid_boot_ucode_desc(&bad, 0x1000).unwrap_err(),
        BootUcodeDescError::BootloaderRange { .. }
    ));

    let mut bad = desc;
    bad.bootloader_param_offset = 0x1000;
    assert!(matches!(
        valid_boot_ucode_desc(&bad, 0x1000).unwrap_err(),
        BootUcodeDescError::BootloaderParamRange { .. }
    ));

    let mut bad = desc;
    bad.manifest_size = 0;
    assert!(matches!(
        valid_boot_ucode_desc(&bad, 0x1000).unwrap_err(),
        BootUcodeDescError::ManifestRange { .. }
    ));

    let mut bad = desc;
    bad.monitor_data_offset = 0xfc0;
    assert!(matches!(
        valid_boot_ucode_desc(&bad, 0x1000).unwrap_err(),
        BootUcodeDescError::MonitorDataRange { .. }
    ));

    let mut bad = desc;
    bad.monitor_code_size = 0x1000;
    assert!(matches!(
        valid_boot_ucode_desc(&bad, 0x1000).unwrap_err(),
        BootUcodeDescError::MonitorCodeRange { .. }
    ));

    let mut bad = desc;
    bad.fb_reserved_size = 0x2000;
    assert_eq!(
        valid_boot_ucode_desc(&bad, 0x1000).unwrap_err(),
        BootUcodeDescError::FbReservedSizeMismatch {
            declared: 0x2000,
            image_bytes: 0x1000
        }
    );

    assert_eq!(image_range(0, 0, 10), false);
    assert_eq!(image_range(10, 0, 10), false);
    assert_eq!(image_range(10, 1, 10), false);
    assert_eq!(image_range(0, 10, 10), true);
}

#[test]
fn wpr_meta_build_uses_the_expected_fields() {
    let fb = valid_fb();
    let boot_bytes = 0x1000u64;
    let desc = valid_desc(boot_bytes);
    let dma = BootDma {
        radix_root: 0x10_0000,
        bootloader: 0x20_0000,
        signature: 0x30_0000,
        signature_bytes: 4096,
    };
    let meta = build_ad103_wpr_meta(&fb, &desc, boot_bytes, 27 * MIB, &dma).expect("meta");
    assert_eq!(meta.magic, WPR_META_MAGIC);
    assert_eq!(meta.magic, 0xdc3a_ae21_371a_60b3);
    assert_eq!(meta.revision, WPR_META_REVISION);
    assert_eq!(meta.sysmem_addr_of_radix3_elf, dma.radix_root);
    assert_eq!(meta.size_of_radix3_elf, 27 * MIB);
    assert_eq!(meta.sysmem_addr_of_bootloader, dma.bootloader);
    assert_eq!(meta.size_of_bootloader, boot_bytes);
    assert_eq!(meta.bootloader_code_offset, 0xa00);
    assert_eq!(meta.bootloader_data_offset, 0x900);
    assert_eq!(meta.bootloader_manifest_offset, 0x800);
    assert_eq!(meta.sysmem_addr_of_signature, dma.signature);
    assert_eq!(meta.size_of_signature, 4096);
    assert_eq!(meta.gsp_fw_rsvd_start, fb.gsp_fw_rsvd_start);
    assert_eq!(meta.gsp_fw_wpr_start, fb.gsp_fw_wpr_start);
    assert_eq!(meta.gsp_fw_heap_size, fb.gsp_fw_heap_size);
    assert_eq!(meta.boot_count, 0);
    assert_eq!(meta.verified, 0);
    assert_eq!(meta.partition_rpc_addr, 0);
    assert_eq!(meta.flags, 0);
}

#[test]
fn wpr_meta_build_rejects_bad_inputs() {
    let fb = valid_fb();
    let desc = valid_desc(0x1000);
    let dma = BootDma {
        radix_root: 0x10_0000,
        bootloader: 0x20_0000,
        signature: 0x30_0000,
        signature_bytes: 4096,
    };
    let build = |fb: &FbLayout, desc: &BootUcodeDesc, boot: u64, fw: u64, dma: &BootDma| {
        build_ad103_wpr_meta(fb, desc, boot, fw, dma)
    };

    assert_eq!(
        build(
            &fb,
            &desc,
            0x1000,
            27 * MIB,
            &BootDma {
                radix_root: 0,
                ..dma
            }
        )
        .unwrap_err(),
        WprMetaError::RadixRootZero
    );
    assert_eq!(
        build(
            &fb,
            &desc,
            0x1000,
            27 * MIB,
            &BootDma {
                bootloader: 0,
                ..dma
            }
        )
        .unwrap_err(),
        WprMetaError::BootloaderZero
    );
    assert_eq!(
        build(
            &fb,
            &desc,
            0x1000,
            27 * MIB,
            &BootDma {
                signature: 0,
                ..dma
            }
        )
        .unwrap_err(),
        WprMetaError::SignatureZero
    );
    assert_eq!(
        build(
            &fb,
            &desc,
            0x1000,
            27 * MIB,
            &BootDma {
                signature_bytes: 512,
                ..dma
            }
        )
        .unwrap_err(),
        WprMetaError::SignatureBytesNot4096 { bytes: 512 }
    );
    assert_eq!(
        build(
            &fb,
            &desc,
            0x1000,
            27 * MIB,
            &BootDma {
                radix_root: 0x10_0001,
                ..dma
            }
        )
        .unwrap_err(),
        WprMetaError::RadixRootMisaligned { address: 0x10_0001 }
    );

    // `desc.bootloaderSize == 0` is caught earlier by `imageRange` (which
    // rejects a zero size), so `BootloaderSizeZero` is unreachable — same as
    // the C++ where `validBootUcodeDesc` runs first (`NVGspBoot.hpp:37-43`).
    let mut bad_desc = desc;
    bad_desc.bootloader_size = 0;
    assert!(matches!(
        build(&fb, &bad_desc, 0x1000, 27 * MIB, &dma).unwrap_err(),
        WprMetaError::UcodeDesc(BootUcodeDescError::BootloaderRange { .. })
    ));

    // fb.gspFwOffset < fb.gspFwWprStart
    let mut bad_fb = fb;
    bad_fb.gsp_fw_wpr_start = bad_fb.gsp_fw_offset + 1;
    assert!(matches!(
        build(&bad_fb, &desc, 0x1000, 27 * MIB, &dma).unwrap_err(),
        WprMetaError::FwOffsetBelowWprStart { .. }
    ));

    let mut bad_fb = fb;
    bad_fb.boot_bin_offset = bad_fb.gsp_fw_offset - 1;
    assert!(matches!(
        build(&bad_fb, &desc, 0x1000, 27 * MIB, &dma).unwrap_err(),
        WprMetaError::FwOffsetAboveBootBin { .. }
    ));

    assert!(matches!(
        build(&fb, &desc, 0x1000, 512 * MIB, &dma).unwrap_err(),
        WprMetaError::FwImageTooLarge { .. }
    ));

    let mut bad_fb = fb;
    bad_fb.frts_offset = bad_fb.boot_bin_offset - 1;
    assert!(matches!(
        build(&bad_fb, &desc, 0x1000, 27 * MIB, &dma).unwrap_err(),
        WprMetaError::BootBinAboveFrts { .. }
    ));

    let large_boot_desc = valid_desc(16 * MIB);
    assert!(matches!(
        build(&fb, &large_boot_desc, 16 * MIB, 27 * MIB, &dma).unwrap_err(),
        WprMetaError::BootImageTooLarge { .. }
    ));

    assert!(matches!(
        build(
            &fb,
            &desc,
            0x1000,
            27 * MIB,
            &BootDma {
                bootloader: u64::MAX & !4095,
                ..dma
            }
        )
        .unwrap_err(),
        WprMetaError::BootloaderAddressOverflow { .. }
    ));

    // Both trailing checks are unreachable: `validBootUcodeDesc` already
    // requires the same range (`NVGspBoot.hpp:38`), exactly like the C++.
    let mut bad_desc = desc;
    bad_desc.bootloader_offset = 0x1001;
    assert!(matches!(
        build(&fb, &bad_desc, 0x1000, 27 * MIB, &dma).unwrap_err(),
        WprMetaError::UcodeDesc(BootUcodeDescError::BootloaderRange { .. })
    ));

    let mut bad_desc = desc;
    bad_desc.bootloader_size = 0x1000;
    assert!(matches!(
        build(&fb, &bad_desc, 0x1000, 27 * MIB, &dma).unwrap_err(),
        WprMetaError::UcodeDesc(BootUcodeDescError::BootloaderRange { .. })
    ));
}

#[test]
fn radix_layout_matches_nvidia_kernel_gsp() {
    let layout = radix_layout(4096).expect("4 KiB");
    assert_eq!(layout.pages, [1, 1, 1, 1]);
    assert_eq!(layout.offset, [0, 4096, 8192, 12288]);
    assert_eq!(layout.table_bytes, 12288);
    assert_eq!(layout.padded_data_bytes, 4096);

    let layout = radix_layout(2 * MIB).expect("2 MiB");
    assert_eq!(layout.pages, [1, 1, 1, 512]);
    assert_eq!(layout.table_bytes, 12288);
    assert_eq!(layout.padded_data_bytes, 2 * MIB);

    assert_eq!(radix_layout(0).unwrap_err(), RadixError::ZeroSize);
    assert!(matches!(
        radix_layout(u64::MAX).unwrap_err(),
        RadixError::SizeOverflow { .. }
    ));
    // 512^3 data pages (2^39 bytes = 512 GiB) is the largest image with a
    // single root page; one more byte needs two.
    assert!(radix_layout(0x0080_0000_0000).is_ok());
    assert_eq!(
        radix_layout(0x0080_0000_0001).unwrap_err(),
        RadixError::NotSingleRoot { pages: 2 }
    );
    assert!(matches!(
        radix_layout(0x0100_0000_0000).unwrap_err(),
        RadixError::NotSingleRoot { .. }
    ));
}

#[test]
fn radix_fill_writes_every_level() {
    let layout = radix_layout(4096).expect("layout");
    let mut table = vec![0u8; layout.table_bytes as usize];
    let mut table_calls = Vec::new();
    let mut image_calls = Vec::new();
    fill_radix_tables(
        &layout,
        &mut table,
        |index| {
            table_calls.push(index);
            Some(0x1000 * (index + 1))
        },
        |index| {
            image_calls.push(index);
            Some(0x20_0000 + 0x1000 * index)
        },
    )
    .expect("fill");
    assert_eq!(table_calls, vec![1, 2]);
    assert_eq!(image_calls, vec![0]);
    let entry = |offset: usize| u64::from_le_bytes(table[offset..offset + 8].try_into().unwrap());
    assert_eq!(entry(0), 0x2000);
    assert_eq!(entry(512 * 8), 0x3000);
    assert_eq!(entry(1024 * 8), 0x20_0000);
    // Everything else stays zero.
    assert_eq!(entry(8), 0);

    let mut small = vec![0u8; 8];
    assert!(matches!(
        fill_radix_tables(&layout, &mut small, |_| Some(0x1000), |_| Some(0x2000)).unwrap_err(),
        RadixFillError::TableTooLarge { .. }
    ));
    let mut table = vec![0u8; layout.table_bytes as usize];
    assert_eq!(
        fill_radix_tables(&layout, &mut table, |_| Some(0), |_| Some(0x2000)).unwrap_err(),
        RadixFillError::BadPageAddress {
            level: 0,
            address: 0
        }
    );
    assert_eq!(
        fill_radix_tables(&layout, &mut table, |_| Some(0x1000), |_| None).unwrap_err(),
        RadixFillError::PageUnavailable { level: 2, index: 0 }
    );
    let mut misaligned = layout;
    misaligned.pages[0] = 2;
    assert_eq!(
        fill_radix_tables(&misaligned, &mut table, |_| Some(0x1000), |_| Some(0x2000)).unwrap_err(),
        RadixFillError::NotSingleRoot
    );
}

#[test]
fn ad103_heap_size_constants() {
    assert_eq!(ad103_heap_size(0), 0);
    // 16 GiB -> ceil(16 GiB / 1 GiB) = 16; 16 * 96 KiB = 1.5 MiB -> 2 MiB.
    // 22 + 8 + 2 + 96 = 128 MiB.
    assert_eq!(ad103_heap_size(16 * GIB), 128 * MIB);
    // 256 MiB -> 1 GiB -> 96 KiB -> 1 MiB; 22 + 8 + 1 + 96 = 127 MiB.
    assert_eq!(ad103_heap_size(256 * MIB), 127 * MIB);
    // 1 TiB -> 96 MiB; 22 + 8 + 96 + 96 = 222 MiB.
    assert_eq!(ad103_heap_size(1024 * GIB), 222 * MIB);
    // 4 TiB -> 384 + 30 = 414 MiB, clamped to 280 MiB.
    assert_eq!(ad103_heap_size(4096 * GIB), 280 * MIB);
    assert_eq!(ad103_heap_size(u64::MAX), 0);
}

#[test]
fn fb_layout_planner_matches_the_cpp_arithmetic() {
    let fb = valid_fb();
    assert_eq!(fb.fb_size, 16 * GIB);
    assert_eq!(fb.frts_size, MIB);
    assert_eq!(fb.vga_workspace_offset, 16 * GIB - MIB);
    assert_eq!(fb.vga_workspace_size, MIB);
    assert_eq!(
        fb.gsp_fw_wpr_end,
        align_down(fb.vga_workspace_offset, 0x20000)
    );
    assert_eq!(fb.frts_offset, fb.gsp_fw_wpr_end - MIB);
    assert_eq!(
        fb.boot_bin_offset,
        align_down(fb.frts_offset - 0x10000, 4096)
    );
    assert_eq!(
        fb.gsp_fw_offset,
        align_down(fb.boot_bin_offset - 27 * MIB, 0x10000)
    );
    assert_eq!(
        fb.gsp_fw_heap_offset,
        align_down(fb.gsp_fw_offset - 128 * MIB, MIB)
    );
    assert_eq!(
        fb.gsp_fw_heap_size,
        align_down(fb.gsp_fw_offset - fb.gsp_fw_heap_offset, MIB)
    );
    assert_eq!(fb.gsp_fw_wpr_start, fb.gsp_fw_heap_offset - MIB);
    assert_eq!(fb.non_wpr_heap_size, MIB);
    assert_eq!(fb.non_wpr_heap_offset, fb.gsp_fw_wpr_start - MIB);
    assert_eq!(fb.gsp_fw_rsvd_start, fb.non_wpr_heap_offset);
    assert!(fb.gsp_fw_rsvd_start < fb.gsp_fw_wpr_start);
    assert!(fb.gsp_fw_wpr_start < fb.gsp_fw_offset);
    assert!(fb.gsp_fw_offset < fb.boot_bin_offset);
    assert!(fb.boot_bin_offset <= fb.frts_offset);

    // Workspace valid but too close to the top: use the decoded offset.
    let layout = plan_ad103_fb_layout(16 * GIB, true, 16 * GIB - 0x10000, 0x10000, 27 * MIB)
        .expect("workspace");
    assert_eq!(layout.vga_workspace_offset, 16 * GIB - 0x10000);
    let layout = plan_ad103_fb_layout(16 * GIB, true, 0x1000_0000, 0x10000, 27 * MIB)
        .expect("workspace far");
    assert_eq!(layout.vga_workspace_offset, 16 * GIB - 0x20000);
}

#[test]
fn fb_layout_planner_rejects_bad_inputs() {
    assert_eq!(
        plan_ad103_fb_layout(255 * MIB, false, 0, 0x10000, MIB).unwrap_err(),
        FbLayoutError::FbTooSmall { fb_size: 255 * MIB }
    );
    assert_eq!(
        plan_ad103_fb_layout(16 * GIB, false, 0, 0, MIB).unwrap_err(),
        FbLayoutError::BootloaderBytesZero
    );
    assert_eq!(
        plan_ad103_fb_layout(16 * GIB, false, 0, 0x10000, 0).unwrap_err(),
        FbLayoutError::FwImageBytesZero
    );
    assert_eq!(
        plan_ad103_fb_layout(16 * GIB + 1, false, 0, 0x10000, MIB).unwrap_err(),
        FbLayoutError::FbNotMiBAligned {
            fb_size: 16 * GIB + 1
        }
    );
    assert!(matches!(
        plan_ad103_fb_layout(16 * GIB, true, 16 * GIB + 1, 0x10000, MIB).unwrap_err(),
        FbLayoutError::WorkspaceBeyondFb { .. }
    ));
    assert!(matches!(
        plan_ad103_fb_layout(16 * GIB, false, 0, 16 * GIB, MIB).unwrap_err(),
        FbLayoutError::NoRoomForFrts { .. }
    ));
    assert!(matches!(
        plan_ad103_fb_layout(16 * GIB, false, 0, 0x10000, 16 * GIB).unwrap_err(),
        FbLayoutError::NoRoomForFwImage { .. }
    ));
}

#[test]
fn alignment_helpers_match_the_cpp() {
    assert_eq!(align_down(0x1234_5678, 0x1000), 0x1234_5000);
    assert_eq!(align_up(0x1234_5678, 0x1000), 0x1234_6000);
    assert_eq!(align_up(u64::MAX, 0x1000), 0);
}
