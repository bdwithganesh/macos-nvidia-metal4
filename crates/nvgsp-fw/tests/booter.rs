//! Booter Load/Unload wrapper parsing: valid, truncated, bad magic, ranges,
//! signature table, layout and stage-plan checks.

#[path = "support/fixtures.rs"]
mod fixtures;

use fixtures::{BooterFixture, build_booter_load, put_u32};
use nvgsp_fw::booter::{
    BooterParseError, BooterStageFailure, SIGNATURE_BYTES, WRAPPER_HEADER_BYTES, parse_booter_load,
    signature_for_fuse, stage_checks,
};

const WRAPPER_VENDOR: usize = 0;
const WRAPPER_VERSION: usize = 4;
const WRAPPER_TOTAL: usize = 8;
const WRAPPER_DESC: usize = 12;
const WRAPPER_IMG_OFF: usize = 16;
const WRAPPER_IMG_SIZE: usize = 20;
const HS_BASE: usize = 24;
const HS_SIGNATURES_OFF: usize = HS_BASE + 0;
const HS_SIGNATURES_SIZE: usize = HS_BASE + 4;
const HS_METADATA_SIZE: usize = HS_BASE + 20;
const HS_HEADER_SIZE: usize = HS_BASE + 32;

fn valid() -> BooterFixture {
    build_booter_load(0x1000, 2, 1, 1, 3)
}

#[test]
fn valid_parse() {
    let fixture = valid();
    let view = parse_booter_load(&fixture.bytes).expect("valid");
    assert_eq!(view.image_size, 0x1000);
    assert_eq!(view.image.len(), 0x1000);
    assert_eq!(view.signature_count, 2);
    assert_eq!(view.signature_size, SIGNATURE_BYTES);
    assert_eq!(view.signature_size, 384);
    assert_eq!(view.patch_location, 0x100);
    assert_eq!(view.fuse_version, 1);
    assert_eq!(view.engine_id, 1);
    assert_eq!(view.ucode_id, 3);
    assert_eq!(view.layout.app_count, 1);
    assert_eq!(fixture.bytes.len(), fixture.image_offset + 0x1000);
    assert_eq!(
        view.image.as_ptr(),
        fixture.bytes[fixture.image_offset..].as_ptr()
    );
}

#[test]
fn truncated_wrapper_is_rejected() {
    let fixture = valid();
    for length in 0..WRAPPER_HEADER_BYTES + 36 {
        assert_eq!(
            parse_booter_load(&fixture.bytes[..length]).unwrap_err(),
            BooterParseError::TooShort { bytes: length }
        );
    }
}

#[test]
fn bad_vendor_is_rejected() {
    let mut fixture = valid();
    put_u32(&mut fixture.bytes, WRAPPER_VENDOR, 0x1002);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadVendor { vendor: 0x1002 }
    );
}

#[test]
fn bad_version_and_descriptor_offset_are_rejected() {
    let mut fixture = valid();
    put_u32(&mut fixture.bytes, WRAPPER_VERSION, 2);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadVersion { version: 2 }
    );

    let mut fixture = valid();
    put_u32(&mut fixture.bytes, WRAPPER_DESC, 20);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadDescriptorOffset { offset: 20 }
    );
}

#[test]
fn total_size_smaller_than_buffer_is_rejected() {
    let mut fixture = valid();
    let short = fixture.bytes.len() as u32 - 1;
    put_u32(&mut fixture.bytes, WRAPPER_TOTAL, short);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::TotalSizeTooSmall {
            declared: short,
            actual: fixture.bytes.len() as u64
        }
    );
}

#[test]
fn image_out_of_range_is_rejected() {
    let mut fixture = valid();
    put_u32(&mut fixture.bytes, WRAPPER_IMG_SIZE, 0x2000);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::ImageOutOfRange {
            offset: fixture.image_offset as u32,
            size: 0x2000,
            bytes: fixture.bytes.len() as u64
        }
    );

    let mut fixture = valid();
    put_u32(&mut fixture.bytes, WRAPPER_IMG_OFF, 0xffff_fff0);
    assert!(matches!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::ImageOutOfRange { .. }
    ));
}

#[test]
fn header_size_and_metadata_size_are_checked() {
    let mut fixture = valid();
    put_u32(&mut fixture.bytes, HS_HEADER_SIZE, 40);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadLayoutSize { size: 40 }
    );

    let mut fixture = valid();
    put_u32(&mut fixture.bytes, HS_METADATA_SIZE, 16);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadMetadataSize { size: 16 }
    );
}

#[test]
fn header_fields_must_be_inside_the_image_offset() {
    let mut fixture = valid();
    let spilled = fixture.image_offset as u32 + 8;
    put_u32(&mut fixture.bytes, HS_SIGNATURES_OFF, spilled);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::HeaderFieldOutOfRange {
            field: "signatures",
            offset: spilled,
            size: 2 * 384,
            limit: fixture.image_offset as u32,
        }
    );
}

#[test]
fn patch_signature_must_be_zero() {
    let mut fixture = valid();
    let offset = fixture.patch_signature_offset;
    put_u32(&mut fixture.bytes, offset, 0x1234);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::PatchSignatureNotZero { value: 0x1234 }
    );
}

#[test]
fn signature_table_must_match_count_and_384() {
    let mut fixture = valid();
    put_u32(&mut fixture.bytes, fixture.signature_count_offset, 0);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadSignatureSize {
            size: 2 * 384,
            count: 0
        }
    );

    let mut fixture = valid();
    put_u32(&mut fixture.bytes, HS_SIGNATURES_SIZE, 767);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadSignatureSize {
            size: 767,
            count: 2
        }
    );

    // 768 / 3 == 256, not 384.
    let mut fixture = valid();
    put_u32(&mut fixture.bytes, fixture.signature_count_offset, 3);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadSignatureSize {
            size: 2 * 384,
            count: 3
        }
    );
}

#[test]
fn app_count_must_be_one() {
    let mut fixture = valid();
    let app_count = fixture.header_offset + 16;
    put_u32(&mut fixture.bytes, app_count, 2);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadAppCount { count: 2 }
    );
}

#[test]
fn patch_location_must_be_inside_os_data() {
    let mut fixture = valid();
    put_u32(&mut fixture.bytes, fixture.patch_location_offset, 0x80);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadPatchLocation {
            location: 0x80,
            image_size: 0x1000
        }
    );

    let mut fixture = valid();
    put_u32(&mut fixture.bytes, fixture.patch_location_offset, 0x1000);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::BadPatchLocation {
            location: 0x1000,
            image_size: 0x1000
        }
    );
}

#[test]
fn layout_ranges_are_bounded_by_the_image() {
    let mut fixture = valid();
    let os_data_size = fixture.header_offset + 12;
    put_u32(&mut fixture.bytes, os_data_size, 0x1000);
    assert_eq!(
        parse_booter_load(&fixture.bytes).unwrap_err(),
        BooterParseError::LayoutOutOfRange {
            field: "osData",
            offset: 0x100,
            size: 0x1000,
            image_size: 0x1000
        }
    );
}

#[test]
fn signature_for_fuse_walks_down() {
    let fixture = build_booter_load(0x1000, 4, 0, 0, 0);
    let view = parse_booter_load(&fixture.bytes).expect("valid");
    for fuse in 0..4 {
        let signature = signature_for_fuse(&view, fuse).expect("signature");
        let expected = fixture.signatures_offset + (4 - 1 - fuse as usize) * 384;
        assert_eq!(signature, &fixture.bytes[expected..expected + 384]);
    }
    assert!(signature_for_fuse(&view, 4).is_none());
}

#[test]
fn stage_plan_promotes_before_rounding() {
    // 0.180.12: the old uint32_t expression wrapped near 4 GiB; the plan is
    // 64-bit (`NVGspBooterStaging.hpp:20-23`).
    let fixture = build_booter_load(0x1234, 1, 0, 5, 6);
    let view = parse_booter_load(&fixture.bytes).expect("valid");
    let plan = stage_checks(&view, 0, false).expect("plan");
    assert_eq!(plan.image_size, 0x1234);
    assert_eq!(plan.allocation, 0x2000);
    assert_eq!(plan.selected_signature, 0);
    assert_eq!(plan.engine_id, 5);
    assert_eq!(plan.ucode_id, 6);
    assert_eq!(plan.layout, view.layout);

    assert_eq!(
        stage_checks(&view, 0, true).unwrap_err(),
        BooterStageFailure::InvalidView
    );
    assert_eq!(
        stage_checks(&view, 1, false).unwrap_err(),
        BooterStageFailure::NoSignatureForFuse
    );

    let fixture = valid();
    let parsed = parse_booter_load(&fixture.bytes).expect("valid");
    let bad = nvgsp_fw::booter::BooterView {
        patch_location: 0x2000,
        ..parsed
    };
    assert_eq!(
        stage_checks(&bad, 0, false).unwrap_err(),
        BooterStageFailure::InvalidView
    );
}
