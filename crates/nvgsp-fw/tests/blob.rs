//! The 570.144 AD10x Booter Unload blob, checked against the known hash and
//! parsed with the same `parseBooterLoad` used for Booter Load.
//!
//! NVIDIA firmware is **not** shipped in this repository. To run these tests,
//! build with `NVGSP_BOOTER_UNLOAD` set to your own copy of
//! `linux-firmware/nvidia/ad103/gsp/booter_unload-570.144.bin`; without it
//! the firmware-dependent tests skip.

#[path = "support/sha256.rs"]
mod sha256;

use nvgsp_fw::booter::{BooterStageFailure, parse_booter_load, signature_for_fuse, stage_checks};
use nvgsp_fw::booter::{FirmwareWrapperHeader, HsHeaderV2};

/// The build-time Booter Unload image, or `None` to skip.
fn unload_ad10x() -> Option<&'static [u8]> {
    if !nvgsp_fw::unload_blob_available() {
        eprintln!("skipping: build with NVGSP_BOOTER_UNLOAD=<booter_unload-570.144.bin>");
        return None;
    }
    Some(nvgsp_fw::UNLOAD_AD10X)
}

/// `sha256("abc")` (FIPS 180-4 test vector).
#[test]
fn sha256_self_test() {
    let digest = sha256::sha256(b"abc");
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

/// `NVGspBooterUnloadBlob.hpp:3-5` names
/// sha256 975b85a14ded8e430d30f000c3c1afdd55c15dee04f35ff9dfd876acd7e67186
/// for `nvidia/ad103/gsp/booter_unload-570.144.bin`.
#[test]
fn unload_blob_hash_matches_source_comment() {
    let Some(blob) = unload_ad10x() else {
        return;
    };
    assert_eq!(blob.len(), 41592);
    let digest = sha256::sha256(blob);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "975b85a14ded8e430d30f000c3c1afdd55c15dee04f35ff9dfd876acd7e67186"
    );
}

#[test]
fn unload_blob_wrapper_fields() {
    let Some(blob) = unload_ad10x() else {
        return;
    };
    let wrapper = FirmwareWrapperHeader::decode(blob).expect("wrapper");
    assert_eq!(wrapper.vendor, 0x10de);
    assert_eq!(wrapper.version, 1);
    // The array is 41,592 bytes; `totalSize` (0xa300) is the padded image size
    // and only has to be >= the received length (`NVGspBooter.hpp:53`).
    assert_eq!(wrapper.total_size, 41728);
    assert_eq!(wrapper.descriptor_offset, 24);
    assert_eq!(wrapper.image_offset, 0x378);
    assert_eq!(wrapper.image_size, 0x9f00);

    let hs = HsHeaderV2::decode(&blob[24..]).expect("hs");
    assert_eq!(hs.signatures_offset, 0x3c);
    assert_eq!(hs.signatures_size, 0x300);
    assert_eq!(hs.patch_location_offset, 0x33c);
    assert_eq!(hs.patch_signature_offset, 0x340);
    assert_eq!(hs.metadata_offset, 0x344);
    assert_eq!(hs.metadata_size, 12);
    assert_eq!(hs.signature_count_offset, 0x350);
    assert_eq!(hs.header_offset, 0x354);
    assert_eq!(hs.header_size, 36);
}

#[test]
fn unload_blob_parses() {
    let Some(blob) = unload_ad10x() else {
        return;
    };
    let view = parse_booter_load(blob).expect("booter unload");
    assert_eq!(view.image_size, 0x9f00);
    assert_eq!(view.image.len(), 0x9f00);
    assert_eq!(view.signature_count, 2);
    assert_eq!(view.signature_size, 384);
    assert_eq!(view.signatures.len(), 0x300);
    assert_eq!(view.patch_location, 0x5010);
    assert_eq!(view.fuse_version, 1);
    assert_eq!(view.engine_id, 1);
    assert_eq!(view.ucode_id, 3);
    assert_eq!(view.layout.app_count, 1);
    assert_eq!(view.layout.os_code_offset, 0);
    assert_eq!(view.layout.os_code_size, 0x100);
    assert_eq!(view.layout.os_data_offset, 0x5000);
    assert_eq!(view.layout.os_data_size, 0x4e00);
    assert_eq!(view.layout.app_code_offset, 0x100);
    assert_eq!(view.layout.app_code_size, 0x4f00);
    assert_eq!(view.layout.app_data_offset, 0x100);
    assert_eq!(view.layout.app_data_size, 0);
    // Every layout range is inside the image, as the parser guarantees.
    assert!(view.layout.os_code_offset + view.layout.os_code_size <= view.image_size);
    assert!(view.layout.os_data_offset + view.layout.os_data_size <= view.image_size);
    assert!(view.layout.app_code_offset + view.layout.app_code_size <= view.image_size);
    assert!(view.patch_location >= view.layout.os_data_offset);
    assert!(view.patch_location < view.image_size);
}

#[test]
fn unload_blob_signature_selection_is_fuse_descending() {
    let Some(blob) = unload_ad10x() else {
        return;
    };
    let view = parse_booter_load(blob).expect("booter unload");
    let fuse0 = signature_for_fuse(&view, 0).expect("fuse 0");
    let fuse1 = signature_for_fuse(&view, 1).expect("fuse 1");
    assert_ne!(fuse0, fuse1);
    assert_eq!(fuse0.len(), 384);
    assert_eq!(fuse1.len(), 384);
    assert!(signature_for_fuse(&view, 2).is_none());

    let plan = stage_checks(&view, 1, false).expect("stage plan");
    assert_eq!(plan.image_size, 0x9f00);
    assert_eq!(plan.allocation, 0xa000);
    assert_eq!(plan.selected_signature, 0);
    assert_eq!(plan.engine_id, 1);
    assert_eq!(plan.ucode_id, 3);
    assert_eq!(plan.patch_location, 0x5010);
    assert_eq!(
        stage_checks(&view, 2, false).unwrap_err(),
        BooterStageFailure::NoSignatureForFuse
    );
}
