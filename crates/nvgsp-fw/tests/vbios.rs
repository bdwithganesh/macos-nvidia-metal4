//! VBIOS chain walk: PCI Data Structure / NPDE / BIT / Falcon table / FWSEC
//! descriptor, including a synthetic ROM with a non-zero expansion offset.

use nvgsp_fw::fwsec::FwsecDescV3;
use nvgsp_fw::vbios::{VbiosError, parse_vbios_fwsec};

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// One PCIR record at `at` (`NVGspVbios.hpp:35-46`).
fn pcir(rom: &mut [u8], at: usize, blocks: u16, code_type: u8, last: bool, ext_pointer: u16) {
    rom[at..at + 4].copy_from_slice(b"PCIR");
    put_u16(rom, at + 0x0a, ext_pointer);
    put_u16(rom, at + 0x10, blocks);
    rom[at + 0x14] = code_type;
    rom[at + 0x15] = if last { 0x80 } else { 0 };
}

const BIT: usize = 0x300;
const TOKEN: usize = BIT + 12;
const POINTER: usize = 0x320;
const TABLE: usize = 0x1800;
const ENTRY: usize = TABLE + 6;
const DESCRIPTOR: usize = 0x880;
const DESCRIPTOR_BYTES: usize = 44 + 2 * 384;
const IMAGE: usize = DESCRIPTOR + DESCRIPTOR_BYTES;

/// 0x2000-byte ROM:
///   0x0000 base image, 4 blocks, codeType 0, NPDE at 0x60 (revision 0x101)
///   0x0800 image 2, 4 blocks, codeType 0x70 (creates expansion = 0x800)
///   0x1000 extension image, 8 blocks, codeType 0xe0, last
///   0x0300 BIT header + one 0x70/v2 token pointing at 0x320
///   0x0320 u32 = 0x1000 -> Falcon table at expansion + 0x1000 = 0x1800
///   0x1800 Falcon table v1 (6/6) with one 0x85 entry -> descriptor 0x880
///   0x0880 FWSEC v3 descriptor (2 signatures) + 0x400-byte image at 0xbac
fn build_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x2000];
    put_u16(&mut rom, 0x18, 0x40);
    pcir(&mut rom, 0x40, 4, 0x00, false, 0x20);
    rom[0x60..0x64].copy_from_slice(b"NPDE");
    put_u16(&mut rom, 0x64, 0x101);
    put_u16(&mut rom, 0x66, 11);
    put_u16(&mut rom, 0x68, 4);
    rom[0x6a] = 0;

    put_u16(&mut rom, 0x818, 0x40);
    pcir(&mut rom, 0x840, 4, 0x70, false, 0);

    put_u16(&mut rom, 0x1018, 0x40);
    pcir(&mut rom, 0x1040, 8, 0xe0, true, 0);

    // BIT header: 12 bytes, one 8-byte token, zero header checksum.
    rom[BIT..BIT + 6].copy_from_slice(&[0xff, 0xb8, b'B', b'I', b'T', 0]);
    rom[BIT + 8] = 12;
    rom[BIT + 9] = 8;
    rom[BIT + 10] = 1;
    rom[BIT + 11] = 0x55;
    rom[TOKEN] = 0x70;
    rom[TOKEN + 1] = 2;
    put_u16(&mut rom, TOKEN + 2, 4);
    put_u32(&mut rom, TOKEN + 4, POINTER as u32);
    put_u32(&mut rom, POINTER, 0x1000);

    rom[TABLE] = 1;
    rom[TABLE + 1] = 6;
    rom[TABLE + 2] = 6;
    rom[TABLE + 3] = 1;
    rom[ENTRY] = 0x85;
    rom[ENTRY + 1] = 0x02;
    put_u32(&mut rom, ENTRY + 2, 0x80);

    let desc = FwsecDescV3 {
        vdesc: ((DESCRIPTOR_BYTES as u32) << 16) | (3 << 8),
        stored_size: 0x400,
        pkc_data_offset: 0x100,
        interface_offset: 0x40,
        imem_phys_base: 0,
        imem_load_size: 0x100,
        imem_virt_base: 0,
        dmem_phys_base: 0,
        dmem_load_size: 0x300,
        engine_id_mask: 0x3,
        ucode_id: 1,
        signature_count: 2,
        signature_versions: 0b11,
        reserved: 0,
    };
    assert!(desc.encode(&mut rom[DESCRIPTOR..]));
    for index in 0..2 * 384 {
        rom[DESCRIPTOR + 44 + index] = 0x33 ^ (index as u8);
    }
    rom
}

/// A chain of `count` 1-block images with the given code type; only the last
/// one honours `last`.
fn chain(count: usize, code_type: u8, last: bool) -> Vec<u8> {
    let mut rom = vec![0u8; count * 0x200];
    for index in 0..count {
        let at = index * 0x200;
        put_u16(&mut rom, at + 0x18, 0x20);
        pcir(
            &mut rom,
            at + 0x20,
            1,
            code_type,
            last && index + 1 == count,
            0,
        );
    }
    rom
}

#[test]
fn valid_rom_parse() {
    let rom = build_rom();
    let view = parse_vbios_fwsec(&rom).expect("valid rom");
    assert_eq!(view.bios_size, 0x2000);
    assert_eq!(view.expansion_offset, 0x800);
    assert_eq!(view.bit_offset, BIT as u32);
    assert_eq!(view.falcon_table_offset, TABLE as u32);
    assert_eq!(view.descriptor_offset, DESCRIPTOR as u32);
    assert_eq!(view.dma_image_size, 0x400);
    assert_eq!(view.target_id, 2);
    assert_eq!(view.fwsec.desc.stored_size, 0x400);
    assert_eq!(view.fwsec.desc.imem_load_size, 0x100);
    assert_eq!(view.fwsec.desc.dmem_load_size, 0x300);
    assert_eq!(view.fwsec.desc.signature_count, 2);
    assert_eq!(view.fwsec.desc.ucode_id, 1);
    assert_eq!(view.fwsec.signature_size, 384);
    assert_eq!(view.fwsec.signatures.len(), 768);
    assert_eq!(view.fwsec.image.len(), 0x400);
    assert_eq!(
        view.fwsec.image.as_ptr(),
        rom[IMAGE..].as_ptr(),
        "image aliases the ROM at descriptor + descriptorSize"
    );
}

#[test]
fn truncated_rom_is_rejected() {
    let rom = build_rom();
    for length in 0..512 {
        assert_eq!(
            parse_vbios_fwsec(&rom[..length]).unwrap_err(),
            VbiosError::RomTooSmall {
                bytes: length as u64
            }
        );
    }
    // A 512-byte ROM that is otherwise zero fails at the first PCIR.
    let short = vec![0u8; 512];
    assert_eq!(
        parse_vbios_fwsec(&short).unwrap_err(),
        VbiosError::BadPcirSignature { pcir: 0 }
    );
}

#[test]
fn bad_pcir_signature_is_rejected() {
    let mut rom = build_rom();
    rom[0x40] = b'X';
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::BadPcirSignature { pcir: 0x40 }
    );
}

#[test]
fn zero_block_image_is_rejected() {
    let mut rom = build_rom();
    // Both PCIR `imageBlocks` and the NPDE `subBlocks` feed the size; the
    // NPDE value wins when revision/length are accepted (`NVGspVbios.hpp:54`).
    put_u16(&mut rom, 0x50, 0);
    put_u16(&mut rom, 0x68, 0);
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::ImageOutOfRange {
            current: 0,
            size: 0,
            rom_size: 0x2000
        }
    );
}

#[test]
fn image_larger_than_rom_is_rejected() {
    let mut rom = build_rom();
    put_u16(&mut rom, 0x1050, 0xffff);
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::ImageOutOfRange {
            current: 0x1000,
            size: 0xffff * 512,
            rom_size: 0x2000
        }
    );
}

#[test]
fn chain_without_last_or_base_or_extension_is_rejected() {
    assert_eq!(
        parse_vbios_fwsec(&chain(32, 0x10, false)).unwrap_err(),
        VbiosError::NoLastImage
    );
    assert_eq!(
        parse_vbios_fwsec(&chain(32, 0x10, true)).unwrap_err(),
        VbiosError::NoBaseImage
    );
    assert_eq!(
        parse_vbios_fwsec(&chain(32, 0x00, true)).unwrap_err(),
        VbiosError::NoExtensionImage
    );
}

#[test]
fn bad_bit_header_checksum_is_rejected() {
    let mut rom = build_rom();
    rom[BIT + 11] ^= 1;
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::NoBitHeader
    );
}

/// Recompute the BIT header checksum over the whole `headerSize` byte region
/// (`NVGspVbios.hpp:81-83`), keeping the last byte as the checksum byte.
fn reseal_bit(rom: &mut [u8]) {
    let header_size = rom[BIT + 8] as usize;
    rom[BIT + header_size - 1] = 0;
    let sum: u8 = rom[BIT..BIT + header_size]
        .iter()
        .fold(0u8, |acc, byte| acc.wrapping_add(*byte));
    rom[BIT + header_size - 1] = sum.wrapping_neg();
}

#[test]
fn bit_token_rules_are_enforced() {
    let mut rom = build_rom();
    rom[BIT + 9] = 7;
    reseal_bit(&mut rom);
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::BadBitTokenSize { size: 7 }
    );

    let mut rom = build_rom();
    rom[TOKEN] = 0x71;
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::NoFalconDataToken
    );

    let mut rom = build_rom();
    rom[TOKEN + 1] = 1;
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::NoFalconDataToken
    );

    let mut rom = build_rom();
    put_u16(&mut rom, TOKEN + 2, 2);
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::NoFalconDataToken
    );
}

#[test]
fn falcon_table_rules_are_enforced() {
    let mut rom = build_rom();
    rom[TABLE] = 2;
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::BadFalconTable {
            version: 2,
            header_size: 6,
            entry_size: 6,
            count: 1
        }
    );

    let mut rom = build_rom();
    rom[TABLE + 1] = 5;
    assert!(matches!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::BadFalconTable { .. }
    ));

    let mut rom = build_rom();
    put_u32(&mut rom, POINTER, 0x1fff);
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::FalconTableOutOfRange { table: 0x27ff }
    );
}

#[test]
fn missing_or_mis_sized_descriptor_is_rejected() {
    let mut rom = build_rom();
    rom[ENTRY] = 0x86;
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::NoFwsecDescriptor
    );

    let mut rom = build_rom();
    put_u32(&mut rom, DESCRIPTOR, 0xffff_0300);
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::DescriptorSizeOutOfRange {
            descriptor: 0x880,
            size: 0xffff,
            bios_size: 0x2000
        }
    );

    // 0xffffff00 + 255 wraps to 0 in u32; the C++ rejects it.
    let mut rom = build_rom();
    put_u32(&mut rom, DESCRIPTOR + 4, 0xffff_ff80);
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::DmaImageRange {
            descriptor: 0x880,
            dma_image_size: 0,
            stored_size: 0xffff_ff80,
            bios_size: 0x2000
        }
    );
}

#[test]
fn descriptor_signature_table_is_validated_by_fwsec() {
    let mut rom = build_rom();
    rom[DESCRIPTOR + 39] = 3; // signatureCount while descriptorSize still says 2
    match parse_vbios_fwsec(&rom).unwrap_err() {
        VbiosError::Fwsec(nvgsp_fw::fwsec::FwsecParseError::SignatureTableSizeMismatch {
            expected,
            actual,
        }) => {
            assert_eq!(expected, 44 + 3 * 384);
            assert_eq!(actual, DESCRIPTOR_BYTES as u64);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn descriptor_is_bound_by_bios_size() {
    // descriptor = expansion + entry value; force it past biosSize.
    let mut rom = build_rom();
    put_u32(&mut rom, ENTRY + 2, 0xffff_f000);
    assert_eq!(
        parse_vbios_fwsec(&rom).unwrap_err(),
        VbiosError::NoFwsecDescriptor
    );
}
