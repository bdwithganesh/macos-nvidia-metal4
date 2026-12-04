//! `GspStaging::stage` validation (the DMA half is deferred).

use nvgsp_fw::staging::{
    GspStageError, METADATA_BYTES, PAGE_ALIGN, SIGNATURE_BYTES, gsp_staging_checks,
};
use nvgsp_fw::wpr::{BootUcodeDesc, BootUcodeDescError, RadixError};

fn desc(boot_bytes: u64) -> BootUcodeDesc {
    BootUcodeDesc {
        version: 5,
        bootloader_offset: 0,
        bootloader_size: 0x100,
        bootloader_param_offset: 0x100,
        bootloader_param_size: 0x40,
        riscv_elf_offset: 0x200,
        riscv_elf_size: 0x100,
        app_version: 1,
        manifest_offset: 0x300,
        manifest_size: 0x80,
        monitor_data_offset: 0x380,
        monitor_data_size: 0x40,
        monitor_code_offset: 0x3c0,
        monitor_code_size: 0x40,
        monitor_enabled: 1,
        swbrom_code_offset: 0,
        swbrom_code_size: 0,
        swbrom_data_offset: 0,
        swbrom_data_size: 0,
        fb_reserved_size: boot_bytes as u32,
        signed_as_code: 0,
    }
}

#[test]
fn valid_plan_matches_the_c_allocations() {
    let plan = gsp_staging_checks(
        false,
        true,
        27 << 20,
        true,
        SIGNATURE_BYTES,
        true,
        0x1000,
        &desc(0x1000),
    )
    .expect("plan");
    assert_eq!(plan.firmware_bytes, 27 << 20);
    assert_eq!(plan.signature_bytes, 4096);
    assert_eq!(plan.bootloader_bytes, 0x1000);
    assert_eq!(plan.metadata_bytes, METADATA_BYTES);
    assert_eq!(plan.metadata_bytes, 4096);
    // `radix_.allocate(radixLayoutValue.tableBytes, ...)`.
    assert_eq!(plan.radix, nvgsp_fw::wpr::radix_layout(27 << 20).unwrap());
    assert_eq!(plan.radix.padded_data_bytes, 27 << 20);
}

#[test]
fn null_arguments_are_rejected() {
    let base = desc(0x1000);
    let checks = |has_fw, fw, has_sig, sig, has_boot, boot, ready| {
        gsp_staging_checks(ready, has_fw, fw, has_sig, sig, has_boot, boot, &base)
    };
    assert_eq!(
        checks(true, 4096, true, 4096, true, 4096, true).unwrap_err(),
        GspStageError::AlreadyReady
    );
    assert_eq!(
        checks(false, 4096, true, 4096, true, 4096, false).unwrap_err(),
        GspStageError::MissingFwImage
    );
    assert_eq!(
        checks(true, 4096, false, 4096, true, 4096, false).unwrap_err(),
        GspStageError::MissingSignature
    );
    assert_eq!(
        checks(true, 4096, true, 4096, false, 4096, false).unwrap_err(),
        GspStageError::MissingBootImage
    );
}

#[test]
fn sizes_must_be_page_aligned_and_signature_4096() {
    let base = desc(0x1000);
    assert_eq!(
        gsp_staging_checks(false, true, 0, true, 4096, true, 0x1000, &base).unwrap_err(),
        GspStageError::FwBytesZero
    );
    assert_eq!(
        gsp_staging_checks(false, true, 4097, true, 4096, true, 0x1000, &base).unwrap_err(),
        GspStageError::FwNotPageAligned { bytes: 4097 }
    );
    assert_eq!(
        gsp_staging_checks(false, true, 4096, true, 4095, true, 0x1000, &base).unwrap_err(),
        GspStageError::SignatureSize { bytes: 4095 }
    );
    assert_eq!(
        gsp_staging_checks(false, true, 4096, true, 4096, true, 0, &base).unwrap_err(),
        GspStageError::BootBytesZero
    );
    assert_eq!(
        gsp_staging_checks(false, true, 4096, true, 4096, true, 0x1001, &base).unwrap_err(),
        GspStageError::BootNotPageAligned { bytes: 0x1001 }
    );
    assert_eq!(PAGE_ALIGN, 4096);
}

#[test]
fn descriptor_and_radix_failures_are_propagated() {
    let mut bad = desc(0x1000);
    bad.version = 4;
    assert_eq!(
        gsp_staging_checks(false, true, 4096, true, 4096, true, 0x1000, &bad).unwrap_err(),
        GspStageError::UcodeDesc(BootUcodeDescError::BadVersion { version: 4 })
    );

    // radix_layout rejects a zero-byte image, but fwBytes==0 is caught first.
    // 1 TiB needs two root pages, so the failure is NotSingleRoot.
    let plan = gsp_staging_checks(
        false,
        true,
        1 << 40,
        true,
        4096,
        true,
        0x1000,
        &desc(0x1000),
    );
    assert!(matches!(
        plan.unwrap_err(),
        GspStageError::Radix(RadixError::NotSingleRoot { .. })
    ));
    assert!(matches!(
        nvgsp_fw::wpr::radix_layout(u64::MAX).unwrap_err(),
        RadixError::SizeOverflow { .. }
    ));
}
