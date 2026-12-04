//! Shared fixture builders. Test-only: they construct the same byte layouts
//! the C++ parsers consume, using the crate's own public encoders where one
//! exists so the fixtures cannot drift from the ported constants.

#![allow(dead_code)]

use nvgsp_fw::booter::{FalconLayout, FirmwareWrapperHeader, HsHeaderV2};
use nvgsp_fw::fwsec::{DMEM_MAPPER_SIGNATURE, DMEM_MAPPER_V3_BYTES, FwsecDescV3};

pub fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

pub fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn put_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

pub fn get_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

pub fn get_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

/// Offsets of every mutable field, so tests can corrupt one field at a time.
pub struct BooterFixture {
    pub bytes: Vec<u8>,
    pub image_offset: usize,
    pub image_size: u32,
    pub signature_count: u32,
    pub signatures_offset: usize,
    pub patch_location_offset: usize,
    pub patch_signature_offset: usize,
    pub metadata_offset: usize,
    pub signature_count_offset: usize,
    pub header_offset: usize,
}

/// Build a BooterLoad wrapper with `signature_count` 384-byte signatures.
pub fn build_booter_load(
    image_size: u32,
    signature_count: u32,
    fuse: u32,
    engine: u32,
    ucode: u32,
) -> BooterFixture {
    let signatures_offset = 24 + 36;
    let patch_location_offset = signatures_offset + signature_count as usize * 384;
    let patch_signature_offset = patch_location_offset + 4;
    let metadata_offset = patch_signature_offset + 4;
    let signature_count_offset = metadata_offset + 12;
    let header_offset = signature_count_offset + 4;
    let header_end = header_offset + 36;
    let image_offset = (header_end + 15) & !15;
    let total = image_offset + image_size as usize;
    let mut bytes = vec![0u8; total];

    let wrapper = FirmwareWrapperHeader {
        vendor: 0x10de,
        version: 1,
        total_size: total as u32,
        descriptor_offset: 24,
        image_offset: image_offset as u32,
        image_size,
    };
    assert!(wrapper.encode(&mut bytes[..24]));

    let hs = HsHeaderV2 {
        signatures_offset: signatures_offset as u32,
        signatures_size: signature_count * 384,
        patch_location_offset: patch_location_offset as u32,
        patch_signature_offset: patch_signature_offset as u32,
        metadata_offset: metadata_offset as u32,
        metadata_size: 12,
        signature_count_offset: signature_count_offset as u32,
        header_offset: header_offset as u32,
        header_size: 36,
    };
    assert!(hs.encode(&mut bytes[24..60]));

    // Distinct first byte per signature so `signatureForFuse` is observable.
    for index in 0..signature_count as usize {
        bytes[signatures_offset + index * 384] = 0xa0 + index as u8;
    }
    put_u32(&mut bytes, patch_location_offset, 0x100);
    put_u32(&mut bytes, patch_signature_offset, 0);
    put_u32(&mut bytes, metadata_offset, fuse);
    put_u32(&mut bytes, metadata_offset + 4, engine);
    put_u32(&mut bytes, metadata_offset + 8, ucode);
    put_u32(&mut bytes, signature_count_offset, signature_count);

    let layout = FalconLayout {
        os_code_offset: 0,
        os_code_size: 0x100,
        os_data_offset: 0x100,
        os_data_size: 0x100,
        app_count: 1,
        app_code_offset: 0x200,
        app_code_size: 0x100,
        app_data_offset: 0x300,
        app_data_size: 0x100,
    };
    assert!(layout.encode(&mut bytes[header_offset..header_offset + 36]));

    BooterFixture {
        bytes,
        image_offset,
        image_size,
        signature_count,
        signatures_offset,
        patch_location_offset,
        patch_signature_offset,
        metadata_offset,
        signature_count_offset,
        header_offset,
    }
}

pub struct FwsecFixture {
    pub descriptor: Vec<u8>,
    pub image: Vec<u8>,
    pub desc: FwsecDescV3,
}

/// Build a FWSEC v3 descriptor + image pair containing a valid app interface
/// with one DMEM-mapper entry (id 4), `NVGspFwsec.hpp:98-146`.
pub fn build_fwsec(signature_count: u8, signature_versions: u16) -> FwsecFixture {
    const IMEM: u32 = 0x100;
    const DMEM: u32 = 0x400;
    const PKC: u32 = 0x200;
    const INTERFACE: u32 = 0x40;
    const MAPPER: u32 = 0x100;
    const CMD_IN: u32 = 0x1c0;
    const CMD_IN_SIZE: u32 = 48;

    let descriptor_bytes = 44 + signature_count as usize * 384;
    let mut descriptor = vec![0u8; descriptor_bytes];
    let desc = FwsecDescV3 {
        vdesc: ((descriptor_bytes as u32) << 16) | (3 << 8),
        stored_size: IMEM + DMEM,
        pkc_data_offset: PKC,
        interface_offset: INTERFACE,
        imem_phys_base: 0x1000,
        imem_load_size: IMEM,
        imem_virt_base: 0x2000,
        dmem_phys_base: 0x3000,
        dmem_load_size: DMEM,
        engine_id_mask: 0x7,
        ucode_id: 1,
        signature_count,
        signature_versions,
        reserved: 0,
    };
    assert!(desc.encode(&mut descriptor[..44]));
    for index in 0..signature_count as usize * 384 {
        descriptor[44 + index] = 0x5a ^ (index as u8);
    }

    let mut image = vec![0u8; (IMEM + DMEM) as usize];
    let dmem = &mut image[IMEM as usize..];
    // FalconAppInterfaceHeaderV1 { version, headerSize, entrySize, entryCount }
    dmem[INTERFACE as usize..INTERFACE as usize + 4].copy_from_slice(&[1, 4, 8, 2]);
    let entries = INTERFACE as usize + 4;
    put_u32(dmem, entries, 10); // unrelated entry
    put_u32(dmem, entries + 4, 0);
    put_u32(dmem, entries + 8, 4); // id 4 = DMEM mapper
    put_u32(dmem, entries + 12, MAPPER);
    let mapper = MAPPER as usize;
    put_u32(dmem, mapper, DMEM_MAPPER_SIGNATURE);
    put_u16(dmem, mapper + 4, 3);
    put_u16(dmem, mapper + 6, DMEM_MAPPER_V3_BYTES as u16);
    put_u32(dmem, mapper + 8, CMD_IN);
    put_u32(dmem, mapper + 12, CMD_IN_SIZE);
    put_u32(dmem, mapper + 16, 0x280);
    put_u32(dmem, mapper + 20, 48);

    FwsecFixture {
        descriptor,
        image,
        desc,
    }
}

pub fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}
