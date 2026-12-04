//! FWSEC v3 descriptor parsing, fuse-selected signature and FRTS/SB patching.

#[path = "support/fixtures.rs"]
mod fixtures;

use fixtures::{FwsecFixture, build_fwsec, put_u32};
use nvgsp_fw::fwsec::{
    DMEM_MAPPER_SIGNATURE, FWSEC_SIGNATURE_BYTES, FwsecFrtsCommand, FwsecParseError,
    FwsecPatchError, FwsecStageFailure, INIT_COMMAND_FRTS, INIT_COMMAND_SB,
    fwsec_signature_for_fuse, fwsec_signature_for_fuse_index, parse_fwsec_v3, patch_fwsec_frts,
    stage_checks,
};

fn valid() -> FwsecFixture {
    build_fwsec(2, 0b11)
}

fn parse<'a>(fixture: &'a FwsecFixture) -> nvgsp_fw::fwsec::FwsecView<'a> {
    parse_fwsec_v3(&fixture.descriptor, &fixture.image).expect("valid")
}

#[test]
fn descriptor_layout_constants() {
    use core::mem::{offset_of, size_of};
    assert_eq!(size_of::<nvgsp_fw::fwsec::FwsecDescV3>(), 44);
    assert_eq!(offset_of!(nvgsp_fw::fwsec::FwsecDescV3, ucode_id), 38);
    assert_eq!(size_of::<nvgsp_fw::fwsec::FalconDmemMapperV3>(), 64);
    assert_eq!(size_of::<nvgsp_fw::fwsec::FwsecReadVbiosDesc>(), 24);
    assert_eq!(size_of::<nvgsp_fw::fwsec::FwsecFrtsRegionDesc>(), 20);
    assert_eq!(size_of::<nvgsp_fw::fwsec::FwsecFrtsCommand>(), 48);
    assert_eq!(FWSEC_SIGNATURE_BYTES, 384);
}

#[test]
fn valid_parse() {
    let fixture = valid();
    let view = parse(&fixture);
    assert_eq!(view.desc.signature_count, 2);
    assert_eq!(view.desc.stored_size, 0x500);
    assert_eq!(view.image.len(), 0x500);
    assert_eq!(view.signature_size, 384);
    assert_eq!(view.signatures.len(), 2 * 384);
    assert_eq!(view.desc.declared_bytes(), (44 + 2 * 384) as u32);
    assert_eq!(view.desc.version(), 3);
}

#[test]
fn truncated_descriptor_is_rejected() {
    let fixture = valid();
    for length in 0..44 {
        assert_eq!(
            parse_fwsec_v3(&fixture.descriptor[..length], &fixture.image).unwrap_err(),
            FwsecParseError::DescriptorTooShort { bytes: length }
        );
    }
}

#[test]
fn bad_version_is_rejected() {
    let mut fixture = valid();
    let declared = fixture.descriptor.len() as u32;
    put_u32(&mut fixture.descriptor, 0, declared << 16 | (2 << 8));
    assert_eq!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::BadVersion { version: 2 }
    );
}

#[test]
fn declared_and_stored_sizes_are_checked() {
    let mut fixture = valid();
    let declared = fixture.descriptor.len() as u32 - 4;
    put_u32(&mut fixture.descriptor, 0, declared << 16 | (3 << 8));
    assert_eq!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::DeclaredBytesMismatch {
            declared,
            actual: fixture.descriptor.len() as u64
        }
    );

    let fixture = valid();
    assert_eq!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image[..0x4ff]).unwrap_err(),
        FwsecParseError::StoredSizeMismatch {
            declared: 0x500,
            actual: 0x4ff
        }
    );
}

#[test]
fn signature_count_and_table_are_checked() {
    let mut fixture = valid();
    fixture.descriptor[39] = 0;
    assert_eq!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::NoSignatures
    );

    let mut fixture = valid();
    fixture.descriptor[39] = 3;
    assert_eq!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::SignatureTableSizeMismatch {
            expected: 44 + 3 * 384,
            actual: fixture.descriptor.len() as u64
        }
    );
}

#[test]
fn imem_dmem_and_descriptor_offsets_are_checked() {
    let mut fixture = valid();
    put_u32(&mut fixture.descriptor, 20, 0x501);
    assert!(matches!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::ImemExceedsImage { .. }
    ));

    let mut fixture = valid();
    put_u32(&mut fixture.descriptor, 32, 0x401);
    assert!(matches!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::DmemExceedsImage { .. }
    ));

    let mut fixture = valid();
    put_u32(&mut fixture.descriptor, 8, 0x401);
    assert_eq!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::PkcOffsetBeyondDmem {
            pkc: 0x401,
            dmem: 0x400
        }
    );

    let mut fixture = valid();
    put_u32(&mut fixture.descriptor, 8, 0x300);
    assert_eq!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::PkcSignatureBeyondDmem {
            pkc: 0x300,
            dmem: 0x400
        }
    );

    let mut fixture = valid();
    put_u32(&mut fixture.descriptor, 12, 0x400);
    assert_eq!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::InterfaceOffsetBeyondDmem {
            interface: 0x400,
            dmem: 0x400
        }
    );

    let mut fixture = valid();
    fixture.descriptor[38] = 0;
    assert_eq!(
        parse_fwsec_v3(&fixture.descriptor, &fixture.image).unwrap_err(),
        FwsecParseError::UcodeIdZero
    );
}

#[test]
fn signature_selection_follows_the_fuse_bitmask() {
    let fixture = build_fwsec(3, 0b101);
    let view = parse(&fixture);
    // bit0 set -> index 0, bit1 clear -> None, bit2 set -> index 1.
    assert_eq!(fwsec_signature_for_fuse_index(&view, 0).unwrap().0, 0);
    assert!(fwsec_signature_for_fuse(&view, 1).is_none());
    assert_eq!(fwsec_signature_for_fuse_index(&view, 2).unwrap().0, 1);
    assert!(fwsec_signature_for_fuse(&view, 3).is_none());
    assert!(fwsec_signature_for_fuse(&view, 16).is_none());
    let (_, bytes) = fwsec_signature_for_fuse_index(&view, 2).unwrap();
    assert_eq!(bytes.len(), 384);
    assert_eq!(bytes, &fixture.descriptor[44 + 384..44 + 768]);
}

#[test]
fn patch_frts_builds_the_exact_command() {
    let fixture = valid();
    let view = parse(&fixture);
    let mut output = vec![0u8; 0x500];
    let info =
        patch_fwsec_frts(&view, 1, 0x1234_5000, &mut output, INIT_COMMAND_FRTS).expect("patch");
    assert_eq!(info.selected_signature, 1);
    assert_eq!(info.signature_offset, 0x200);
    assert_eq!(info.interface_offset, 0x40);
    assert_eq!(info.mapper_offset, 0x100);
    assert_eq!(info.command_offset, 0x1c0);

    // IMEM is copied verbatim; DMEM is patched below.
    assert_eq!(&output[..0x100], &fixture.image[..0x100]);
    assert_eq!(
        &output[0x100 + 0x200..0x100 + 0x200 + 384],
        &fixture.descriptor[44 + 384..44 + 768]
    );

    let mapper = &output[0x100 + 0x100..0x100 + 0x100 + 64];
    assert_eq!(
        u32::from_le_bytes(mapper[0..4].try_into().unwrap()),
        DMEM_MAPPER_SIGNATURE
    );
    assert_eq!(
        u32::from_le_bytes(mapper[44..48].try_into().unwrap()),
        INIT_COMMAND_FRTS
    );

    let command = FwsecFrtsCommand::decode(&output[0x100 + 0x1c0..0x100 + 0x1f0]).expect("command");
    assert_eq!(command.read_vbios.version, 1);
    assert_eq!(command.read_vbios.size, 24);
    assert_eq!(command.read_vbios.flags, 2);
    assert_eq!(command.read_vbios.gfw_image_offset, 0);
    assert_eq!(command.region.version, 1);
    assert_eq!(command.region.size, 20);
    assert_eq!(command.region.offset4_k, 0x1234_5);
    assert_eq!(command.region.size4_k, 0x100);
    assert_eq!(command.region.media_type, 2);
}

#[test]
fn patch_sb_writes_no_command_body() {
    let fixture = valid();
    let view = parse(&fixture);
    let mut output = vec![0u8; 0x500];
    let info = patch_fwsec_frts(&view, 0, 0x1000, &mut output, INIT_COMMAND_SB).expect("patch");
    assert_eq!(info.selected_signature, 0);
    // Mapper still advertises SB.
    let mapper = &output[0x100 + 0x100..0x100 + 0x100 + 64];
    assert_eq!(
        u32::from_le_bytes(mapper[44..48].try_into().unwrap()),
        INIT_COMMAND_SB
    );
    // Command body untouched (`NVGspFwsec.hpp:163-164`).
    assert_eq!(&output[0x100 + 0x1c0..0x100 + 0x1f0], &[0u8; 48]);
}

#[test]
fn patch_rejects_bad_output_and_frts() {
    let fixture = valid();
    let view = parse(&fixture);
    let mut small = vec![0u8; 0x4ff];
    assert!(matches!(
        patch_fwsec_frts(&view, 0, 0, &mut small, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::OutputTooSmall { .. }
    ));
    let mut output = vec![0u8; 0x500];
    assert_eq!(
        patch_fwsec_frts(&view, 0, 1, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::FrtsNotPageAligned { frts_offset: 1 }
    );
    let page = (u64::from(u32::MAX) + 1) << 12;
    assert_eq!(
        patch_fwsec_frts(&view, 0, page, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::FrtsPageIndexOverflow { frts_offset: page }
    );
    assert_eq!(
        patch_fwsec_frts(&view, 2, 0, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::NoSignatureForFuse { fuse_version: 2 }
    );
}

#[test]
fn patch_rejects_bad_app_interface_and_mapper() {
    // Header version 2.
    let mut fixture = valid();
    fixture.image[0x100 + 0x40] = 2;
    let view = parse(&fixture);
    let mut output = vec![0u8; 0x500];
    assert_eq!(
        patch_fwsec_frts(&view, 0, 0, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::BadAppInterfaceHeader {
            version: 2,
            header_size: 4,
            entry_size: 8,
            entry_count: 2
        }
    );

    // entryCount < 2.
    let mut fixture = valid();
    fixture.image[0x100 + 0x40 + 3] = 1;
    let view = parse(&fixture);
    assert!(matches!(
        patch_fwsec_frts(&view, 0, 0, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::BadAppInterfaceHeader { .. }
    ));

    // No id-4 (DMEM mapper) entry.
    let mut fixture = valid();
    put_u32(&mut fixture.image, 0x100 + 0x40 + 4 + 8, 11);
    let view = parse(&fixture);
    assert_eq!(
        patch_fwsec_frts(&view, 0, 0, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::MissingDmemMapper
    );

    // Mapper signature corrupted.
    let mut fixture = valid();
    put_u32(&mut fixture.image, 0x100 + 0x100, 0xdead_beef);
    let view = parse(&fixture);
    assert!(matches!(
        patch_fwsec_frts(&view, 0, 0, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::BadDmemMapper { .. }
    ));

    // cmdInBufferSize < 48.
    let mut fixture = valid();
    put_u32(&mut fixture.image, 0x100 + 0x100 + 12, 47);
    let view = parse(&fixture);
    assert_eq!(
        patch_fwsec_frts(&view, 0, 0, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::CmdInBufferTooSmall { size: 47 }
    );
}

#[test]
fn patch_rejects_interface_beyond_dmem() {
    let mut fixture = valid();
    // Patch the descriptor after parsing: dmem stays 0x400 but interface
    // becomes 0x3fe, leaving 2 of the 4 header bytes outside the mapper check.
    put_u32(&mut fixture.descriptor, 12, 0x3fe);
    let view = parse(&fixture);
    let mut output = vec![0u8; 0x500];
    assert!(matches!(
        patch_fwsec_frts(&view, 0, 0, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::AppHeaderBeyondDmem { .. }
    ));
}

#[test]
fn patch_rejects_a_short_view_image() {
    let fixture = valid();
    let view = parse(&fixture);
    let mut short = nvgsp_fw::fwsec::FwsecView {
        image: &fixture.image[..0x400],
        ..view
    };
    let mut output = vec![0u8; 0x500];
    assert_eq!(
        patch_fwsec_frts(&short, 0, 0, &mut output, INIT_COMMAND_FRTS).unwrap_err(),
        FwsecPatchError::ImageTooShort {
            image: 0x400,
            stored: 0x500
        }
    );
    short.image = &fixture.image;
    assert!(patch_fwsec_frts(&short, 0, 0, &mut output, INIT_COMMAND_FRTS).is_ok());
}

#[test]
fn stage_checks_follow_the_staging_codes() {
    let fixture = valid();
    let view = parse(&fixture);
    let plan = stage_checks(&view, 0, false).expect("plan");
    assert_eq!(plan.dma_image_bytes, 0x500);
    assert_eq!(plan.allocation, 0x1000);
    assert_eq!(plan.imem_size, 0x100);
    assert_eq!(plan.dmem_size, 0x400);

    assert_eq!(
        stage_checks(&view, 0, true).unwrap_err(),
        FwsecStageFailure::NoStoredSize
    );
    assert_eq!(
        stage_checks(&view, 0x4ff, false).unwrap_err(),
        FwsecStageFailure::DmaImageInvalid
    );
    assert_eq!(
        stage_checks(&view, 0x501, false).unwrap_err(),
        FwsecStageFailure::DmaImageInvalid
    );
    let plan = stage_checks(&view, 0x2000, false).expect("plan");
    assert_eq!(plan.dma_image_bytes, 0x2000);
    assert_eq!(plan.allocation, 0x2000);
}
