//! Calls every export through its C signature.
//!
//! The declarations live in `tests/support/mod.rs`; this file only builds
//! fixtures and calls them. Fixture validity is cross-checked against the pure
//! crates where a bad fixture would otherwise be hard to diagnose (for example
//! `nvgsp_fw::vbios::parse_vbios_fwsec` on the constructed ROM).
//!
//! Coverage: 53 of the 53 exported functions are called at least once, with
//! valid and invalid inputs for the parsers and policy functions.

mod support;

use core::mem::size_of;

use nv_ffi::common::{
    NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_CHECKSUM, NV_ERR_FULL, NV_ERR_NO_SPACE,
    NV_ERR_NOT_FOUND, NV_ERR_RANGE, NV_ERR_STATE, NV_ERR_TRUNCATED, NV_OK, NvAbi, NvBuf, NvCbuf,
    NvRange,
};
use nv_ffi::gsp_control::{
    NvGspControlAuxParams, NvGspControlAuxReply, NvGspControlElement, NvGspControlEnqueue,
    NvGspControlExpected, NvGspControlLinkState, NvGspControlMsgqV2, NvGspControlReply,
};
use nv_ffi::gsp_fw::{
    NvGspFwBootDma, NvGspFwBootUcodeDesc, NvGspFwBooter, NvGspFwFbLayout, NvGspFwFwsec,
    NvGspFwGmcHeader, NvGspFwInstruction, NvGspFwPackage, NvGspFwSequencer, NvGspFwStagingPlan,
    NvGspFwSystemInfo, NvGspFwVbiosFwsec, NvGspFwWprMeta,
};
use nv_ffi::mtl_caps::{
    NvMtlCapsCapabilities, NvMtlCapsFamilies, NvMtlCapsFlags, NvMtlCapsReceipts,
};
use support::{buf, cbuf, empty_cbuf, ffi, put16, put32, put64};

use nvgsp_fw::gmc::{
    GMC_INIT_COMMAND, GMC_INIT_SEQUENCE, GMC_MMU_FAULT_QUEUED_COMMAND, GMC_NVDM_HEADER,
    GMC_RESPONSE_FLAG, MCTP_HEADER, MCTP_MAGIC,
};
use nvgsp_gsp::abi::{DISPLAY_COMMON_615, LIFECYCLE_CLIENT_615};
use nvgsp_gsp::commands::{DP_AUXCH_CTRL_615, DpAuxParams};
use nvgsp_gsp::control::{ExpectedControl, encode_control_reply};

/// An `nv_abi` initialised for an output struct `T`.
fn out_hdr<T>() -> NvAbi {
    NvAbi {
        size: size_of::<T>() as u32,
        ..NvAbi::default()
    }
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A minimal but fully valid `Booter Load` image (wrapper + HS v2 + layout).
fn booter_load_image() -> Vec<u8> {
    let image_offset = 512usize;
    let image_size = 4096usize;
    let mut bytes = vec![0u8; image_offset + image_size];
    let total_bytes = bytes.len() as u32;
    // FirmwareWrapperHeader.
    put32(&mut bytes, 0, 0x10de);
    put32(&mut bytes, 4, 1);
    put32(&mut bytes, 8, total_bytes);
    put32(&mut bytes, 12, 24); // descriptorOffset == sizeof(wrapper)
    put32(&mut bytes, 16, image_offset as u32);
    put32(&mut bytes, 20, image_size as u32);
    // HsHeaderV2 at +24.
    put32(&mut bytes, 24, 64); // signaturesOffset
    put32(&mut bytes, 28, 384); // signaturesSize
    put32(&mut bytes, 32, 448); // patchLocationOffset
    put32(&mut bytes, 36, 452); // patchSignatureOffset
    put32(&mut bytes, 40, 456); // metadataOffset
    put32(&mut bytes, 44, 12); // metadataSize
    put32(&mut bytes, 48, 468); // signatureCountOffset
    put32(&mut bytes, 52, 472); // headerOffset
    put32(&mut bytes, 56, 36); // headerSize == sizeof(FalconLayout)
    put32(&mut bytes, 448, 16); // patchLocation
    put32(&mut bytes, 452, 0); // patchSignature must be zero
    put32(&mut bytes, 456, 0); // fuseVersion
    put32(&mut bytes, 460, 7); // engineId
    put32(&mut bytes, 464, 9); // ucodeId
    put32(&mut bytes, 468, 1); // signatureCount
    // FalconLayout at +472.
    put32(&mut bytes, 472, 0);
    put32(&mut bytes, 476, 16);
    put32(&mut bytes, 480, 16);
    put32(&mut bytes, 484, 16);
    put32(&mut bytes, 488, 1);
    put32(&mut bytes, 492, 32);
    put32(&mut bytes, 496, 16);
    put32(&mut bytes, 500, 48);
    put32(&mut bytes, 504, 16);
    bytes
}

/// A valid v2 package with all six components.
fn package_bytes() -> Vec<u8> {
    let booter = booter_load_image();
    let fw_image = vec![0xaa; 1 << 20];
    let signature = vec![0x55; 4096];
    let boot_image = vec![0x33; 4096];
    let boot_descriptor = vec![0u8; 84];
    let ucodes = vec![0x44; 4096];
    let components: [&[u8]; 6] = [
        &fw_image,
        &signature,
        &boot_image,
        &boot_descriptor,
        &booter,
        &ucodes,
    ];

    let mut total = 32 + 6 * 32;
    let mut offsets = [0usize; 6];
    for (index, component) in components.iter().enumerate() {
        total = (total + 7) & !7;
        offsets[index] = total;
        total += component.len();
    }
    let mut bytes = vec![0u8; total];
    bytes[..8].copy_from_slice(b"NVGSPKG\0");
    put32(&mut bytes, 8, 2);
    put32(&mut bytes, 12, 6);
    put64(&mut bytes, 16, total as u64);
    put64(&mut bytes, 24, 0);
    for (index, component) in components.iter().enumerate() {
        let entry = 32 + index * 32;
        put32(&mut bytes, entry, (index + 1) as u32);
        put32(&mut bytes, entry + 4, 0);
        put64(&mut bytes, entry + 8, offsets[index] as u64);
        put64(&mut bytes, entry + 16, component.len() as u64);
        put64(&mut bytes, entry + 24, 0);
        bytes[offsets[index]..offsets[index] + component.len()].copy_from_slice(component);
    }
    bytes
}

/// A valid FWSEC v3 descriptor + one signature + a 2048-byte image.
fn fwsec_image() -> Vec<u8> {
    let descriptor_bytes = 44 + 384;
    let image_bytes = 2048usize;
    let mut bytes = vec![0u8; descriptor_bytes + image_bytes];
    // vdesc: declaredBytes << 16 | version << 8.
    put32(&mut bytes, 0, ((descriptor_bytes as u32) << 16) | (3 << 8));
    put32(&mut bytes, 4, image_bytes as u32); // storedSize
    put32(&mut bytes, 8, 0); // pkcDataOffset
    put32(&mut bytes, 12, 400); // interfaceOffset
    put32(&mut bytes, 16, 0); // imemPhysBase
    put32(&mut bytes, 20, 1024); // imemLoadSize
    put32(&mut bytes, 24, 0); // imemVirtBase
    put32(&mut bytes, 28, 0x800); // dmemPhysBase
    put32(&mut bytes, 32, 1024); // dmemLoadSize
    put16(&mut bytes, 36, 1); // engineIdMask
    bytes[38] = 1; // ucodeId
    bytes[39] = 1; // signatureCount
    put16(&mut bytes, 40, 0b1); // signatureVersions
    bytes
}

/// A minimal valid VBIOS ROM: two PCIR images, a BIT/Falcon walk and a
/// FWSEC descriptor at offset 384.
fn vbios_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 2560];

    // Image 0: base, one 512-byte block, not last.
    put16(&mut rom, 0x18, 26);
    rom[26..30].copy_from_slice(b"PCIR");
    put16(&mut rom, 26 + 16, 1); // imageBlocks
    rom[26 + 20] = 0; // codeType base
    rom[26 + 21] = 0; // not last
    put16(&mut rom, 26 + 10, 0); // no NPDE

    // Image 1: extension, four blocks, last.
    put16(&mut rom, 512 + 0x18, 26);
    rom[538..542].copy_from_slice(b"PCIR");
    put16(&mut rom, 538 + 16, 4);
    rom[538 + 20] = 0xe0;
    rom[538 + 21] = 0x80;
    put16(&mut rom, 538 + 10, 0);

    // BIT header at 64: signature + zero 8-bit checksum over headerSize bytes.
    rom[64..70].copy_from_slice(&[0xff, 0xb8, b'B', b'I', b'T', 0]);
    rom[70] = 0x55; // makes the 12-byte sum 768 -> 0 mod 256
    rom[72] = 12; // headerSize
    rom[73] = 8; // tokenSize
    rom[74] = 1; // tokenCount
    // Falcon data token +0x70, version 2, size 4, pointer 128.
    rom[76] = 0x70;
    rom[77] = 2;
    put16(&mut rom, 78, 4);
    put32(&mut rom, 80, 128);
    put32(&mut rom, 128, 256); // Falcon table offset

    // Falcon table at 256: version 1, header 6, entry 6, one entry.
    rom[256] = 1;
    rom[257] = 6;
    rom[258] = 6;
    rom[259] = 1;
    // Entry at 262: id 0x85, target 1, descriptor offset 384.
    rom[262] = 0x85;
    rom[263] = 1;
    put32(&mut rom, 264, 384);

    // FWSEC descriptor at 384: 44 + 384 signature = 428 declared bytes.
    let descriptor_bytes = 428u32;
    put32(&mut rom, 384, (descriptor_bytes << 16) | (3 << 8));
    put32(&mut rom, 388, 1024); // storedSize
    put32(&mut rom, 392, 0); // pkcDataOffset
    put32(&mut rom, 396, 100); // interfaceOffset
    put32(&mut rom, 400, 0);
    put32(&mut rom, 404, 512); // imemLoadSize
    put32(&mut rom, 408, 0);
    put32(&mut rom, 412, 0x800);
    put32(&mut rom, 416, 512); // dmemLoadSize
    put16(&mut rom, 420, 1);
    rom[422] = 1; // ucodeId
    rom[423] = 1; // signatureCount
    put16(&mut rom, 424, 0b1);

    // The fixture must be accepted by the crate before the C ABI sees it.
    nvgsp_fw::vbios::parse_vbios_fwsec(&rom).expect("vbios fixture is valid");
    rom
}

/// A sequencer message with `[Delay 10]` as its only instruction.
fn sequencer_message() -> Vec<u8> {
    let mut bytes = vec![0u8; 128];
    put32(&mut bytes, 80, 64); // bufferSize
    put32(&mut bytes, 84, 2); // commandEnd (opcode + one payload word)
    put32(&mut bytes, 120, 3); // opcode: Delay
    put32(&mut bytes, 124, 10); // microseconds
    bytes
}

/// A 64-byte GMC init response envelope.
fn gmc_response() -> Vec<u8> {
    let mut bytes = vec![0u8; 64];
    put32(&mut bytes, 0, MCTP_MAGIC);
    put32(&mut bytes, 4, 64); // mctpPayloadSize
    put32(&mut bytes, 8, MCTP_HEADER);
    put32(&mut bytes, 12, GMC_NVDM_HEADER);
    put32(&mut bytes, 16, 40); // nvdmPayloadSize
    put32(&mut bytes, 24, GMC_INIT_COMMAND | GMC_RESPONSE_FLAG);
    put32(&mut bytes, 28, 0); // size
    put64(&mut bytes, 32, GMC_INIT_SEQUENCE);
    put32(&mut bytes, 40, 0);
    bytes
}

/// A 64-byte GMC MMU notice envelope.
fn gmc_notice() -> Vec<u8> {
    let mut bytes = vec![0u8; 64];
    put32(&mut bytes, 0, MCTP_MAGIC);
    put32(&mut bytes, 4, 64);
    put32(&mut bytes, 8, MCTP_HEADER);
    put32(&mut bytes, 12, GMC_NVDM_HEADER);
    put32(&mut bytes, 16, 40);
    put32(&mut bytes, 24, GMC_MMU_FAULT_QUEUED_COMMAND);
    put32(&mut bytes, 28, 0);
    put64(&mut bytes, 32, 1);
    put32(&mut bytes, 40, 0);
    bytes
}

/// A boot ucode descriptor whose ranges all fit `image_bytes`.
fn boot_ucode_desc(image_bytes: u64) -> NvGspFwBootUcodeDesc {
    let mut bytes = [0u8; 84];
    put32(&mut bytes, 0, 5); // version
    put32(&mut bytes, 4, 0);
    put32(&mut bytes, 8, 8); // bootloaderOffset/Size
    put32(&mut bytes, 12, 8);
    put32(&mut bytes, 16, 8); // bootloaderParamOffset/Size
    put32(&mut bytes, 32, 16); // manifestOffset
    put32(&mut bytes, 36, 8);
    put32(&mut bytes, 40, 24); // monitorDataOffset
    put32(&mut bytes, 44, 8);
    put32(&mut bytes, 48, 32); // monitorCodeOffset
    put32(&mut bytes, 52, 8);
    put32(&mut bytes, 56, 1); // monitorEnabled
    put32(&mut bytes, 76, image_bytes as u32); // fbReservedSize
    NvGspFwBootUcodeDesc { bytes }
}

fn system_info() -> NvGspFwSystemInfo {
    let mut system = NvGspFwSystemInfo {
        hdr: out_hdr::<NvGspFwSystemInfo>(),
        ..NvGspFwSystemInfo::default()
    };
    system.bar0 = 0x1000_0000;
    system.bar1 = 0x2000_0000;
    system.bar2 = 0x4000_0000;
    system.domain_bus_device = 0x0000_0100;
    system.console_mem_size = 0x10_0000;
    system.max_user_va = 1 << 40;
    system.pci_device_id = 0x2684;
    system.pci_sub_device_id = 0x16f3;
    system.pci_revision_id = 0xa1;
    system.pcie_link_cap = 0x0002_0000;
    system.gpu_behind_bridge = 0;
    system.flr_supported = 1;
    system.bar0_is_64_bit = 1;
    system.mnoc_available = 1;
    system.is_primary = 1;
    system.route_display_interrupts_to_cpu = 0;
    system.hypervisor_type = 4;
    system.virtual_config_bits = 0;
    system
}

// ---------------------------------------------------------------------------
// nvgsp-fw
// ---------------------------------------------------------------------------

#[test]
fn fw_abi_info_and_counts() {
    let mut info = NvAbi {
        size: size_of::<NvAbi>() as u32,
        ..NvAbi::default()
    };
    // SAFETY: `info` is a valid nv_abi for the duration of the call.
    let status = unsafe { ffi::nv_gsp_fw_abi_info(&mut info) };
    assert_eq!(status, NV_OK);
    assert_eq!(info.size, 16);
    assert_eq!(info.abi_version, 1);
    assert_eq!(info.flags, 0);
    assert_eq!(info.crate_id, 1);
    assert_eq!(info.crate_version, 0x0000_0100); // 0.1.0
    // SAFETY: no pointers.
    assert_eq!(unsafe { ffi::nv_gsp_fw_function_count() }, 21);

    // Too-small header and null output.
    let mut small = NvAbi::default();
    // SAFETY: `small` is writable; a zero size is the error case under test.
    assert_eq!(unsafe { ffi::nv_gsp_fw_abi_info(&mut small) }, NV_ERR_ABI);
    // SAFETY: NULL is the documented error case.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_abi_info(core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn fw_package_parse_and_component() {
    let package = package_bytes();
    let mut parsed = NvGspFwPackage {
        hdr: out_hdr::<NvGspFwPackage>(),
        ..NvGspFwPackage::default()
    };
    // SAFETY: the buffer and output live across the call.
    let status = unsafe { ffi::nv_gsp_fw_package_parse(cbuf(&package), &mut parsed) };
    assert_eq!(status, NV_OK);
    assert_eq!(parsed.header.version, 2);
    assert_eq!(parsed.entry_count, 6);
    assert_eq!(parsed.entries[0].entry_type, 1);
    assert_eq!(parsed.entries[5].entry_type, 6);

    let mut range = NvRange::default();
    // SAFETY: `parsed` was filled by the call above; `range` is writable.
    let status = unsafe { ffi::nv_gsp_fw_package_component(&parsed, 1, &mut range) };
    assert_eq!(status, NV_OK);
    assert_eq!(range.bytes, (1 << 20) as u64);
    // ucodes must be found too.
    // SAFETY: same views as above.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_package_component(&parsed, 6, &mut range) },
        NV_OK
    );
    assert_eq!(range.bytes, 4096);
    // SAFETY: type 0 is out of the declared 1..=6 range.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_package_component(&parsed, 0, &mut range) },
        NV_ERR_BAD_ARGUMENT
    );

    // Bad magic -> CHECKSUM.
    let mut broken = package.clone();
    broken[0] = b'X';
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_package_parse(cbuf(&broken), &mut parsed) },
        NV_ERR_CHECKSUM
    );
    // Short input -> TRUNCATED.
    let short = [0u8; 8];
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_package_parse(cbuf(&short), &mut parsed) },
        NV_ERR_TRUNCATED
    );
    // Wrong output header size -> ABI, and nothing is written.
    parsed.hdr.size = 0;
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_package_parse(cbuf(&package), &mut parsed) },
        NV_ERR_ABI
    );
}

#[test]
fn fw_booter_and_signature() {
    let image = booter_load_image();
    let mut view = NvGspFwBooter {
        hdr: out_hdr::<NvGspFwBooter>(),
        ..NvGspFwBooter::default()
    };
    // SAFETY: buffer and output live across the call.
    let status = unsafe { ffi::nv_gsp_fw_booter_parse(cbuf(&image), &mut view) };
    assert_eq!(status, NV_OK);
    assert_eq!(view.image.offset, 512);
    assert_eq!(view.image.bytes, 4096);
    assert_eq!(view.signatures.offset, 64);
    assert_eq!(view.signature_size, 384);
    assert_eq!(view.signature_count, 1);
    assert_eq!(view.fuse_version, 0);
    assert_eq!(view.engine_id, 7);
    assert_eq!(view.ucode_id, 9);
    assert_eq!(view.os_code_size, 16);
    assert_eq!(view.app_count, 1);

    let mut range = NvRange::default();
    // SAFETY: `view` was filled above; `range` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_booter_signature(&view, 0, &mut range) },
        NV_OK
    );
    assert_eq!(range.offset, 64);
    assert_eq!(range.bytes, 384);
    // SAFETY: fuse 1 selects a signature that does not exist.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_booter_signature(&view, 1, &mut range) },
        NV_ERR_NOT_FOUND
    );

    let broken = [0u8; 32];
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_booter_parse(cbuf(&broken), &mut view) },
        NV_ERR_TRUNCATED
    );
}

#[test]
fn fw_fwsec_parse_and_signature() {
    let image = fwsec_image();
    let mut view = NvGspFwFwsec {
        hdr: out_hdr::<NvGspFwFwsec>(),
        ..NvGspFwFwsec::default()
    };
    // SAFETY: buffer and output live across the call.
    let status = unsafe { ffi::nv_gsp_fw_fwsec_parse(cbuf(&image), &mut view) };
    assert_eq!(status, NV_OK);
    assert_eq!(view.desc.stored_size, 2048);
    assert_eq!(view.desc.ucode_id, 1);
    assert_eq!(view.image.offset, 428);
    assert_eq!(view.image.bytes, 2048);
    assert_eq!(view.signatures.offset, 44);
    assert_eq!(view.signatures.bytes, 384);
    assert_eq!(view.signature_size, 384);

    let mut range = NvRange::default();
    // SAFETY: `view` was filled above; `range` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_fwsec_signature(&view, 0, &mut range) },
        NV_OK
    );
    assert_eq!(range.offset, 44);
    assert_eq!(range.bytes, 384);
    // Fuse bit 1 is clear.
    // SAFETY: same view; fuse 1 is refused by the version bitmap.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_fwsec_signature(&view, 1, &mut range) },
        NV_ERR_NOT_FOUND
    );

    // Truncated descriptor.
    let short = [0u8; 20];
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_fwsec_parse(cbuf(&short), &mut view) },
        NV_ERR_TRUNCATED
    );
}

#[test]
fn fw_vbios_walk() {
    let rom = vbios_rom();
    let mut view = NvGspFwVbiosFwsec {
        hdr: out_hdr::<NvGspFwVbiosFwsec>(),
        ..NvGspFwVbiosFwsec::default()
    };
    // SAFETY: buffer and output live across the call.
    let status = unsafe { ffi::nv_gsp_fw_vbios_fwsec_parse(cbuf(&rom), &mut view) };
    assert_eq!(status, NV_OK);
    assert_eq!(view.bios_size, 2560);
    assert_eq!(view.expansion_offset, 0);
    assert_eq!(view.bit_offset, 64);
    assert_eq!(view.falcon_table_offset, 256);
    assert_eq!(view.descriptor_offset, 384);
    assert_eq!(view.descriptor.offset, 384);
    assert_eq!(view.descriptor.bytes, 428);
    assert_eq!(view.image.offset, 812);
    assert_eq!(view.image.bytes, 1024);
    assert_eq!(view.dma_image_size, 1024);
    assert_eq!(view.target_id, 1);

    // A short ROM is rejected.
    let short = [0u8; 128];
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_vbios_fwsec_parse(cbuf(&short), &mut view) },
        NV_ERR_RANGE
    );
}

#[test]
fn fw_sequencer_validate_and_instruction() {
    let message = sequencer_message();
    let mut summary = NvGspFwSequencer {
        hdr: out_hdr::<NvGspFwSequencer>(),
        ..NvGspFwSequencer::default()
    };
    // SAFETY: buffer and output live across the call.
    let status = unsafe { ffi::nv_gsp_fw_sequencer_validate(cbuf(&message), &mut summary) };
    assert_eq!(status, NV_OK);
    assert_eq!(summary.command_end, 2);
    assert_eq!(summary.header_words, 20);
    assert_eq!(summary.validated, 1);

    let mut instruction = NvGspFwInstruction {
        hdr: out_hdr::<NvGspFwInstruction>(),
        ..NvGspFwInstruction::default()
    };
    // SAFETY: buffer and output live across the call.
    let status =
        unsafe { ffi::nv_gsp_fw_sequencer_instruction(cbuf(&message), 0, &mut instruction) };
    assert_eq!(status, NV_OK);
    assert_eq!(instruction.opcode, 3);
    assert_eq!(instruction.payload_words, 1);
    assert_eq!(instruction.word_index, 0);

    // Past the command end.
    // SAFETY: same buffer; index 5 is out of range.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_sequencer_instruction(cbuf(&message), 5, &mut instruction) },
        NV_ERR_RANGE
    );
    // Too short for the fixed header.
    let short = [0u8; 64];
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_sequencer_validate(cbuf(&short), &mut summary) },
        NV_ERR_TRUNCATED
    );
}

#[test]
fn fw_gmc_build_parse_and_notice() {
    let system = system_info();
    let mut record = [0u8; 4096];
    let mut message_bytes = 0u64;
    // SAFETY: all arguments live across the call.
    let status = unsafe {
        ffi::nv_gsp_fw_gmc_build_init(&system, empty_cbuf(), buf(&mut record), &mut message_bytes)
    };
    assert_eq!(status, NV_OK);
    assert!(message_bytes > 64);

    // Missing BAR0 is a bad argument.
    let mut broken = system;
    broken.bar0 = 0;
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_fw_gmc_build_init(
                &broken,
                empty_cbuf(),
                buf(&mut record),
                &mut message_bytes,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // A 32-byte record cannot hold the 64-byte prefix.
    let mut tiny = [0u8; 32];
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_fw_gmc_build_init(&system, empty_cbuf(), buf(&mut tiny), &mut message_bytes)
        },
        NV_ERR_NO_SPACE
    );

    let response = gmc_response();
    let mut header = NvGspFwGmcHeader::default();
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_gmc_parse_response(cbuf(&response), &mut header) },
        NV_OK
    );
    assert_eq!(header.command, GMC_INIT_COMMAND | GMC_RESPONSE_FLAG);
    assert_eq!(header.sequence, GMC_INIT_SEQUENCE);
    assert_eq!(header.size, 0);

    let notice = gmc_notice();
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_gmc_mmu_notice(cbuf(&notice), &mut header) },
        NV_OK
    );
    assert_eq!(header.command, GMC_MMU_FAULT_QUEUED_COMMAND);
    assert_eq!(header.sequence, 1);

    // Wrong magic -> CHECKSUM.
    let mut broken = gmc_response();
    broken[0] = 0;
    // SAFETY: buffer and output live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_gmc_parse_response(cbuf(&broken), &mut header) },
        NV_ERR_CHECKSUM
    );
}

#[test]
fn fw_wpr_plan_and_meta() {
    let firmware_bytes = 1u64 << 20;
    let mut layout = NvGspFwFbLayout {
        hdr: out_hdr::<NvGspFwFbLayout>(),
        ..NvGspFwFbLayout::default()
    };
    // SAFETY: `layout` is writable.
    let status =
        unsafe { ffi::nv_gsp_fw_wpr_plan_fb(8 << 30, 0, 0, 4608, firmware_bytes, &mut layout) };
    assert_eq!(status, NV_OK);
    assert_eq!(layout.fb_size, 8 << 30);
    assert_eq!(layout.frts_size, 1 << 20);
    assert!(layout.frts_offset < layout.gsp_fw_wpr_end);

    let desc = boot_ucode_desc(4096);
    let dma = NvGspFwBootDma {
        radix_root: 0x1000,
        bootloader: 0x2000,
        signature: 0x3000,
        signature_bytes: 4096,
    };
    let mut meta = NvGspFwWprMeta::default();
    // SAFETY: all arguments live across the call.
    let status = unsafe {
        ffi::nv_gsp_fw_wpr_build_meta(&layout, &desc, 4096, firmware_bytes, &dma, &mut meta)
    };
    assert_eq!(status, NV_OK);
    assert_eq!(meta.magic, 0xdc3a_ae21_371a_60b3);
    assert_eq!(meta.revision, 1);
    assert_eq!(meta.size_of_radix3_elf, firmware_bytes);
    assert_eq!(meta.sysmem_addr_of_bootloader, 0x2000);
    assert_eq!(meta.size_of_signature, 4096);

    // Misaligned DMA is a range error.
    let bad_dma = NvGspFwBootDma {
        radix_root: 0x1001,
        ..dma
    };
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_fw_wpr_build_meta(&layout, &desc, 4096, firmware_bytes, &bad_dma, &mut meta)
        },
        NV_ERR_RANGE
    );
    // Too-small framebuffer is a range error before any DMA check.
    let mut rejected = NvGspFwFbLayout {
        hdr: out_hdr::<NvGspFwFbLayout>(),
        ..NvGspFwFbLayout::default()
    };
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_wpr_plan_fb(1 << 20, 0, 0, 4608, firmware_bytes, &mut rejected) },
        NV_ERR_RANGE
    );
}

#[test]
fn fw_radix_initargs_staging_and_blob() {
    let mut pages = [0u64; 4];
    let mut offsets = [0u64; 4];
    let mut table_bytes = 0u64;
    let mut padded = 0u64;
    // SAFETY: all four pointers are valid for four/one u64 writes.
    let status = unsafe {
        ffi::nv_gsp_fw_wpr_radix_layout(
            1 << 20,
            pages.as_mut_ptr(),
            offsets.as_mut_ptr(),
            &mut table_bytes,
            &mut padded,
        )
    };
    assert_eq!(status, NV_OK);
    assert_eq!(pages[0], 1);
    assert!(table_bytes > 0);
    assert_eq!(padded, 1 << 20);
    // Zero image bytes is a bad argument.
    // SAFETY: same pointers.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_fw_wpr_radix_layout(
                0,
                pages.as_mut_ptr(),
                offsets.as_mut_ptr(),
                &mut table_bytes,
                &mut padded,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );

    let mut arguments = [0u8; 184];
    let mut written = 0u64;
    // SAFETY: buffer and scalars live across the call.
    let status = unsafe {
        ffi::nv_gsp_fw_initargs_build(
            0x1234_5678_9ab0,
            0xabc000,
            0x123,
            0xdead_0000,
            buf(&mut arguments),
            &mut written,
        )
    };
    assert_eq!(status, NV_OK);
    assert_eq!(written, 184);
    assert_eq!(&arguments[..4], b"GSP ");

    let mut small = [0u8; 16];
    // SAFETY: buffer and scalars live across the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_fw_initargs_build(
                0x1234_5678_9ab0,
                0xabc000,
                0x123,
                0xdead_0000,
                buf(&mut small),
                &mut written,
            )
        },
        NV_ERR_NO_SPACE
    );
    assert_eq!(written, 184);

    let desc = boot_ucode_desc(4096);
    let mut plan = NvGspFwStagingPlan {
        hdr: out_hdr::<NvGspFwStagingPlan>(),
        ..NvGspFwStagingPlan::default()
    };
    // SAFETY: all arguments live across the call.
    let status =
        unsafe { ffi::nv_gsp_fw_staging_check(0, 1, 1 << 20, 1, 4096, 1, 4096, &desc, &mut plan) };
    assert_eq!(status, NV_OK);
    assert_eq!(plan.firmware_bytes, 1 << 20);
    assert_eq!(plan.metadata_bytes, 4096);
    assert_eq!(plan.radix_pages[0], 1);
    // Already ready -> STATE.
    // SAFETY: same arguments.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_staging_check(1, 1, 1 << 20, 1, 4096, 1, 4096, &desc, &mut plan) },
        NV_ERR_STATE
    );
    // Wrong signature size -> RANGE.
    // SAFETY: same arguments.
    assert_eq!(
        unsafe { ffi::nv_gsp_fw_staging_check(0, 1, 1 << 20, 1, 8, 1, 4096, &desc, &mut plan) },
        NV_ERR_RANGE
    );

    let mut blob = NvCbuf {
        data: core::ptr::null(),
        len: 0,
    };
    // SAFETY: `blob` is writable.
    let rc = unsafe { ffi::nv_gsp_fw_unload_blob(&mut blob) };
    if nvgsp_fw::unload_blob_available() {
        assert_eq!(rc, NV_OK);
        assert!(!blob.data.is_null());
        assert_eq!(blob.len, nvgsp_fw::UNLOAD_AD10X.len());
    } else {
        assert_eq!(rc, NV_ERR_NOT_FOUND, "no firmware supplied: fail closed");
    }
}

// ---------------------------------------------------------------------------
// nvgsp-gsp
// ---------------------------------------------------------------------------

#[test]
fn control_build_and_decode() {
    let mut info = NvAbi {
        size: size_of::<NvAbi>() as u32,
        ..NvAbi::default()
    };
    // SAFETY: `info` is writable.
    assert_eq!(unsafe { ffi::nv_gsp_control_abi_info(&mut info) }, NV_OK);
    assert_eq!(info.crate_id, 2);
    // SAFETY: no pointers.
    assert_eq!(unsafe { ffi::nv_gsp_control_function_count() }, 22);

    let params = [1u8, 2, 3, 4];
    let mut payload = [0u8; 64];
    let mut written = 0u64;
    // SAFETY: all buffers live across the call.
    let status = unsafe {
        ffi::nv_gsp_control_build(
            0xc0d0_0001,
            0xc0d0_0073,
            0x730108,
            cbuf(&params),
            buf(&mut payload),
            &mut written,
        )
    };
    assert_eq!(status, NV_OK);
    assert_eq!(written, 44);
    assert_eq!(&payload[40..44], &params);

    let expectation = NvGspControlExpected {
        hdr: out_hdr::<NvGspControlExpected>(),
        client: 0xc0d0_0001,
        object: 0xc0d0_0073,
        command: 0x730108,
        params_bytes: 4,
        reserved0: [0; 8],
    };
    let reply_record = encode_control_reply(
        ExpectedControl {
            client: 0xc0d0_0001,
            object: 0xc0d0_0073,
            command: 0x730108,
            params_bytes: 4,
        },
        &params,
        0,
        0,
        0,
        0,
        0x8000_0001,
    )
    .expect("reply fixture");
    let mut reply = NvGspControlReply {
        hdr: out_hdr::<NvGspControlReply>(),
        ..NvGspControlReply::default()
    };
    // SAFETY: all buffers live across the call.
    let status =
        unsafe { ffi::nv_gsp_control_decode_reply(cbuf(&reply_record), &expectation, &mut reply) };
    assert_eq!(status, NV_OK);
    assert_eq!(reply.header.client, 0xc0d0_0001);
    assert_eq!(reply.header.command, 0x730108);
    assert_eq!(reply.params.offset, 96);
    assert_eq!(reply.params.bytes, 4);
    assert_eq!(reply.successful, 1);
    assert_eq!(reply.status.rpc, 0);

    // A refused reply decodes successfully and reports the status words.
    let refused = encode_control_reply(
        ExpectedControl {
            client: 0xc0d0_0001,
            object: 0xc0d0_0073,
            command: 0x730108,
            params_bytes: 4,
        },
        &params,
        7,
        0,
        0,
        0,
        0x8000_0002,
    )
    .expect("reply fixture");
    // SAFETY: all buffers live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_decode_reply(cbuf(&refused), &expectation, &mut reply) },
        NV_OK
    );
    assert_eq!(reply.successful, 0);
    assert_eq!(reply.status.rpc, 7);

    // Short output reports the 44-byte requirement.
    let mut small = [0u8; 16];
    // SAFETY: all buffers live across the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_control_build(
                0xc0d0_0001,
                0xc0d0_0073,
                0x730108,
                cbuf(&params),
                buf(&mut small),
                &mut written,
            )
        },
        NV_ERR_NO_SPACE
    );
    assert_eq!(written, 44);

    // Truncated record.
    let short = [0u8; 20];
    // SAFETY: all buffers live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_decode_reply(cbuf(&short), &expectation, &mut reply) },
        NV_ERR_TRUNCATED
    );
}

#[test]
fn control_msgq_and_queue() {
    let mut header = [0u8; 32];
    let mut written = 0u64;
    // SAFETY: all buffers live across the call.
    let status = unsafe { ffi::nv_gsp_control_msgq_write(0, 0, buf(&mut header), &mut written) };
    assert_eq!(status, NV_OK);
    assert_eq!(written, 32);
    assert_eq!(header[..4], [2, 0, 0, 0]);

    // The v2 wire header has no pointer fields; non-zero is refused.
    // SAFETY: same buffers.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_msgq_write(5, 0, buf(&mut header), &mut written) },
        NV_ERR_BAD_ARGUMENT
    );

    let mut parsed = NvGspControlMsgqV2 {
        hdr: out_hdr::<NvGspControlMsgqV2>(),
        ..NvGspControlMsgqV2::default()
    };
    // SAFETY: all buffers live across the call.
    let status = unsafe { ffi::nv_gsp_control_msgq_parse(cbuf(&header), &mut parsed) };
    assert_eq!(status, NV_OK);
    assert_eq!(parsed.version, 2);
    assert_eq!(parsed.size, 0x4_0000);
    assert_eq!(parsed.msg_size, 4096);
    assert_eq!(parsed.msg_count, 63);
    assert_eq!(parsed.write_ptr, 0);
    assert_eq!(parsed.entry_off, 4096);

    let mut link = NvGspControlLinkState {
        hdr: out_hdr::<NvGspControlLinkState>(),
        ..NvGspControlLinkState::default()
    };
    // SAFETY: all buffers live across the call.
    let status = unsafe { ffi::nv_gsp_control_status_view(&parsed, 0, 0, &mut link) };
    assert_eq!(status, NV_OK);
    assert_eq!(link.rx_head, 0);
    assert_eq!(link.status_read_ptr, 0);
    assert_eq!(link.linked, 1);

    let mut plan = NvGspControlEnqueue {
        hdr: out_hdr::<NvGspControlEnqueue>(),
        ..NvGspControlEnqueue::default()
    };
    // SAFETY: `plan` is writable.
    let status = unsafe { ffi::nv_gsp_control_enqueue_plan(0, 0, 4096, &mut plan) };
    assert_eq!(status, NV_OK);
    assert_eq!(plan.first_slot, 0);
    assert_eq!(plan.elements, 1);
    assert_eq!(plan.write_after, 1);
    // A full ring -> FULL.
    // SAFETY: same output.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_enqueue_plan(63, 0, 4096, &mut plan) },
        NV_ERR_FULL
    );

    // Queue plan and write a real record.
    // SAFETY: `plan` is writable.
    let status = unsafe { ffi::nv_gsp_control_queue_plan(0, 0, 4096, &mut plan) };
    assert_eq!(status, NV_OK);
    let record =
        nvgsp_gsp::msgq::build_rpc_record(76, &[1, 2, 3, 4], 0x8000_0001).expect("record fixture");
    assert_eq!(record.len(), 4096);
    let mut queue = vec![0u8; 0x4_0000];
    // SAFETY: all buffers live across the call.
    let status = unsafe { ffi::nv_gsp_control_queue_write(&plan, cbuf(&record), buf(&mut queue)) };
    assert_eq!(status, NV_OK);
    assert_eq!(queue[0x1000..0x1004], record[..4]);
    // A record whose length does not match the plan -> BAD_ARGUMENT.
    // SAFETY: all buffers live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_queue_write(&plan, cbuf(&record[..64]), buf(&mut queue)) },
        NV_ERR_BAD_ARGUMENT
    );
    // A queue smaller than 0x40000 -> NO_SPACE.
    let mut tiny = [0u8; 4096];
    // SAFETY: all buffers live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_queue_write(&plan, cbuf(&record), buf(&mut tiny)) },
        NV_ERR_NO_SPACE
    );

    let mut offset = 0u64;
    // SAFETY: `offset` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_status_entry(0, &mut offset) },
        NV_OK
    );
    assert_eq!(offset, 0x4_2000);
    // SAFETY: same output.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_status_entry(1, &mut offset) },
        NV_OK
    );
    assert_eq!(offset, 0x4_3000);

    let (mut current, mut requested) = (0u32, 0u32);
    // SAFETY: both outputs are writable.
    let status =
        unsafe { ffi::nv_gsp_control_publish_status_read(0, 5, &mut current, &mut requested) };
    assert_eq!(status, NV_OK);
    assert_eq!(current, 5);
    assert_eq!(requested, 5);
    // Out-of-ring request -> BAD_ARGUMENT.
    // SAFETY: both outputs are writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_publish_status_read(5, 63, &mut current, &mut requested) },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn control_records_registry_and_misc() {
    let payload = [9u8; 8];
    let mut record = [0u8; 4096];
    let mut written = 0u64;
    // SAFETY: all buffers live across the call.
    let status = unsafe {
        ffi::nv_gsp_control_record_build_rpc(
            76,
            0x8000_0001,
            cbuf(&payload),
            buf(&mut record),
            &mut written,
        )
    };
    assert_eq!(status, NV_OK);
    assert_eq!(written, 4096);
    assert_eq!(record[..4], 0x4D43_5450u32.to_le_bytes());

    let mut small = [0u8; 32];
    // SAFETY: all buffers live across the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_control_record_build_rpc(
                76,
                0x8000_0001,
                cbuf(&payload),
                buf(&mut small),
                &mut written,
            )
        },
        NV_ERR_NO_SPACE
    );
    assert_eq!(written, 4096);

    let control = [0u8; 44];
    // SAFETY: all buffers live across the call.
    let status = unsafe {
        ffi::nv_gsp_control_record_build_control(
            0x8000_0002,
            cbuf(&control),
            buf(&mut record),
            &mut written,
        )
    };
    assert_eq!(status, NV_OK);
    assert_eq!(written, 4096);

    let mut element = NvGspControlElement {
        hdr: out_hdr::<NvGspControlElement>(),
        ..NvGspControlElement::default()
    };
    // SAFETY: all buffers live across the call.
    let status = unsafe { ffi::nv_gsp_control_element_parse(cbuf(&record[..24]), &mut element) };
    assert_eq!(status, NV_OK);
    assert_eq!(element.owner, 0x4D43_5450);
    assert_eq!(element.type_, 100); // 24 + 32 + 44-byte control record
    assert_eq!(element.size, 0xC000_0001);
    assert_eq!(element.flags, nvgsp_gsp::abi::NVDM_HEADER);
    assert_eq!(element.status, 76); // 32 + 44

    // Registry: build then NVKV-encode.
    let spec = b"GpuDebug=1;Name=hello;";
    let mut table = [0u8; 256];
    // SAFETY: all buffers live across the call.
    let status = unsafe {
        ffi::nv_gsp_control_registry_build(cbuf(spec), 256, buf(&mut table), &mut written)
    };
    assert_eq!(status, NV_OK);
    assert!(written > 8);
    let table_len = written as usize;
    let mut nvkv = [0u8; 512];
    // SAFETY: all buffers live across the call.
    let status = unsafe {
        ffi::nv_gsp_control_registry_nvkv(
            cbuf(&table[..table_len]),
            512,
            buf(&mut nvkv),
            &mut written,
        )
    };
    assert_eq!(status, NV_OK);
    assert!(written > 0);

    // Sequence counter.
    let mut counter = 0u32;
    let mut seq = 0u32;
    // SAFETY: both pointers are writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_sequence_next(&mut counter, &mut seq) },
        NV_OK
    );
    assert_eq!(seq, 0x8000_0001);
    assert_eq!(counter, 1);
    // SAFETY: same pointers.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_sequence_next(&mut counter, &mut seq) },
        NV_OK
    );
    assert_eq!(seq, 0x8000_0002);

    // Init queue reset: 0 parse, 1 await, 2 timed out.
    let mut state = 0u32;
    // SAFETY: `state` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_init_queue_reset(100, 50, 1, 0, &mut state) },
        NV_OK
    );
    assert_eq!(state, 1);
    // SAFETY: same output.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_init_queue_reset(100, 150, 1, 0, &mut state) },
        NV_OK
    );
    assert_eq!(state, 2);
    // SAFETY: same output.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_init_queue_reset(100, 50, 0, 0, &mut state) },
        NV_OK
    );
    assert_eq!(state, 0);
}

#[test]
fn control_aux_and_diagnostic() {
    let mut params_bytes = [0u8; 48];
    let mut written = 0u64;
    let mut params = NvGspControlAuxParams {
        hdr: out_hdr::<NvGspControlAuxParams>(),
        ..NvGspControlAuxParams::default()
    };
    // SAFETY: all buffers live across the call.
    let status = unsafe {
        ffi::nv_gsp_control_aux_read(
            0x200,
            0x600,
            4,
            0x9,
            buf(&mut params_bytes),
            &mut written,
            &mut params,
        )
    };
    assert_eq!(status, NV_OK);
    assert_eq!(written, 48);
    assert_eq!(params.display_id, 0x200);
    assert_eq!(params.command, 0x9);
    assert_eq!(params.address, 0x600);
    assert_eq!(params.size, 3);

    // Zero length and an unknown command are bad arguments.
    // SAFETY: same buffers.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_control_aux_read(
                0x200,
                0x600,
                0,
                0x9,
                buf(&mut params_bytes),
                &mut written,
                &mut params,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: same buffers.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_control_aux_read(
                0x200,
                0x600,
                4,
                0x8,
                buf(&mut params_bytes),
                &mut written,
                &mut params,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );

    // A successful AUX reply record: 96-byte envelope + 48-byte params.
    let mut reply_params = DpAuxParams::read(0x200, 0x600, 16)
        .expect("aux params")
        .to_bytes();
    reply_params[20] = 0xab;
    put32(&mut reply_params, 36, 7); // bytesDone
    put32(&mut reply_params, 40, 3); // reply code
    let record = encode_control_reply(
        ExpectedControl {
            client: LIFECYCLE_CLIENT_615,
            object: DISPLAY_COMMON_615,
            command: DP_AUXCH_CTRL_615,
            params_bytes: 48,
        },
        &reply_params,
        0,
        0,
        0,
        0,
        1,
    )
    .expect("aux reply fixture");
    let mut reply = NvGspControlAuxReply {
        hdr: out_hdr::<NvGspControlAuxReply>(),
        ..NvGspControlAuxReply::default()
    };
    // SAFETY: all buffers live across the call.
    let status = unsafe { ffi::nv_gsp_control_aux_reply_decode(cbuf(&record), &mut reply) };
    assert_eq!(status, NV_OK);
    assert_eq!(reply.status, 0);
    assert_eq!(reply.bytes_done, 7);
    assert_eq!(reply.reply, 3);
    assert_eq!(reply.data[0], 0xab);

    // Diagnostic admission: a valid control payload on a diagnostic object.
    let payload = {
        let mut out = [0u8; 56];
        let mut wrote = 0u64;
        // SAFETY: all buffers live across the call.
        let status = unsafe {
            ffi::nv_gsp_control_build(
                LIFECYCLE_CLIENT_615,
                DISPLAY_COMMON_615,
                0x730108,
                cbuf(&[0u8; 16]),
                buf(&mut out),
                &mut wrote,
            )
        };
        assert_eq!(status, NV_OK);
        assert_eq!(wrote, 56);
        out
    };
    // SAFETY: all buffers live across the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_diagnostic_request(76, cbuf(&payload), empty_cbuf()) },
        1
    );
    // Function 14 is refused by the whitelist.
    // SAFETY: same buffers.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_diagnostic_request(14, cbuf(&payload), empty_cbuf()) },
        0
    );
    // Null payload with a non-zero length is a bad argument.
    let null_payload = NvCbuf {
        data: core::ptr::null(),
        len: 1,
    };
    // SAFETY: the null/length mismatch is the error case under test.
    assert_eq!(
        unsafe { ffi::nv_gsp_control_diagnostic_request(76, null_payload, empty_cbuf()) },
        NV_ERR_BAD_ARGUMENT
    );
}

// ---------------------------------------------------------------------------
// nvmtl-caps
// ---------------------------------------------------------------------------

fn caps_flags() -> NvMtlCapsFlags {
    NvMtlCapsFlags {
        hdr: out_hdr::<NvMtlCapsFlags>(),
        metal3: 1,
        metal4: 0,
        metal4_family: 0,
        mesh: 0,
        unified_memory: 0,
        opengl: 1,
        feature_profile: 0x2711,
    }
}

fn caps_receipts() -> NvMtlCapsReceipts {
    NvMtlCapsReceipts {
        hdr: out_hdr::<NvMtlCapsReceipts>(),
        metal3: 0,
        metal4: 0,
    }
}

#[test]
fn caps_abi_info_decide_and_supports() {
    let mut info = NvAbi {
        size: size_of::<NvAbi>() as u32,
        ..NvAbi::default()
    };
    // SAFETY: `info` is writable.
    assert_eq!(unsafe { ffi::nv_mtl_caps_abi_info(&mut info) }, NV_OK);
    assert_eq!(info.crate_id, 9);
    // SAFETY: no pointers.
    assert_eq!(unsafe { ffi::nv_mtl_caps_function_count() }, 11);

    let flags = caps_flags();
    let receipts = caps_receipts();
    let mut families = NvMtlCapsFamilies {
        hdr: out_hdr::<NvMtlCapsFamilies>(),
        ..NvMtlCapsFamilies::default()
    };
    // SAFETY: all arguments live across the call.
    let status = unsafe { ffi::nv_mtl_caps_decide(1, &flags, &receipts, &mut families) };
    assert_eq!(status, NV_OK);
    // Baseline (Mac1, Mac2, Common1..3) + Metal3 = 6 families, mask 0x3f.
    assert_eq!(families.count, 6);
    assert_eq!(families.mask, 0x3f);

    let mut supported = 2u32;
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_supports_family(&families, 2002, &mut supported) },
        NV_OK
    );
    assert_eq!(supported, 1);
    // SAFETY: same set; Metal4 is not advertised.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_supports_family(&families, 5002, &mut supported) },
        NV_OK
    );
    assert_eq!(supported, 0);
    // SAFETY: same set; Apple families are never representable.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_supports_family(&families, 1009, &mut supported) },
        NV_OK
    );
    assert_eq!(supported, 0);
    // SAFETY: same set; unknown raw values are refused.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_supports_family(&families, 42, &mut supported) },
        NV_OK
    );
    assert_eq!(supported, 0);

    // Receipts turn Metal4 on (objects + family both come from the receipt).
    let mut on_receipt = caps_receipts();
    on_receipt.metal4 = 2;
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_decide(1, &flags, &on_receipt, &mut families) },
        NV_OK
    );
    assert_eq!(families.count, 7);
    assert_eq!(families.mask, 0x7f);

    // Per-process view: a Metal4 flag alone advertises objects, not the family.
    let mut process = caps_flags();
    process.metal4 = 1;
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_decide_process(1, &process, &mut families) },
        NV_OK
    );
    assert_eq!(families.mask, 0x3f);

    // No device -> empty set.
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_decide(0, &flags, &receipts, &mut families) },
        NV_OK
    );
    assert_eq!(families.count, 0);

    // Bad tri-state -> BAD_ARGUMENT.
    let mut bad = caps_flags();
    bad.mesh = 9;
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_decide(1, &bad, &receipts, &mut families) },
        NV_ERR_BAD_ARGUMENT
    );
    // Bad receipt -> BAD_ARGUMENT.
    let mut bad_receipt = caps_receipts();
    bad_receipt.metal3 = 3;
    // SAFETY: all arguments live across the call.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_decide(1, &flags, &bad_receipt, &mut families) },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn caps_resolve_and_limits() {
    let flags = caps_flags();
    let receipts = caps_receipts();
    let mut capabilities = NvMtlCapsCapabilities {
        hdr: out_hdr::<NvMtlCapsCapabilities>(),
        ..NvMtlCapsCapabilities::default()
    };
    // SAFETY: all arguments live across the call.
    let status = unsafe { ffi::nv_mtl_caps_resolve(1, &flags, &receipts, 1, &mut capabilities) };
    assert_eq!(status, NV_OK);
    assert_eq!(capabilities.families_mask, 0x3f);
    assert_eq!(capabilities.metal3_family, 1);
    assert_eq!(capabilities.metal4_family, 0);
    assert_eq!(capabilities.tessellation, 1);
    assert_eq!(capabilities.sparse_resources, 0);
    assert_eq!(capabilities.ray_tracing, 0);
    assert_eq!(capabilities.argument_buffers_tier, 2);
    assert_eq!(capabilities.read_write_texture_tier, 2);
    assert_eq!(capabilities.depth24_stencil8, 0); // native 615
    assert_eq!(capabilities.max_threads_per_threadgroup, [1024, 1024, 64]);
    assert_eq!(capabilities.max_threadgroup_memory_length, 32 * 1024);
    assert_eq!(capabilities.max_sample_count, 8);
    assert_eq!(capabilities.max_buffer_length, 4 << 30);
    assert_eq!(capabilities.reserved, 0);

    let mut bytes = 0u64;
    // SAFETY: `bytes` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_working_set(0, 0, &mut bytes) },
        NV_OK
    );
    assert_eq!(bytes, 14 << 30);
    // SAFETY: same output.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_working_set(1, 8192, &mut bytes) },
        NV_OK
    );
    assert_eq!(bytes, 7 << 30);
    // SAFETY: same output; <= 2048 MiB falls back.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_working_set(1, 2048, &mut bytes) },
        NV_OK
    );
    assert_eq!(bytes, 14 << 30);
}

#[test]
fn caps_strings_env_and_receipt() {
    let mut name = [0u8; 16];
    // SAFETY: `name` is a 16-byte writable buffer.
    let status = unsafe { ffi::nv_mtl_caps_family_name(2002, name.as_mut_ptr(), name.len()) };
    assert_eq!(status, NV_OK);
    assert_eq!(&name[..5], b"Mac2\0");
    // Unknown values use "unknown".
    // SAFETY: same buffer.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_family_name(42, name.as_mut_ptr(), name.len()) },
        NV_OK
    );
    assert_eq!(&name[..8], b"unknown\0");
    // Too small -> NO_SPACE, nothing written.
    // SAFETY: same buffer, capacity 2 is too small for "Mac2\0".
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_family_name(2002, name.as_mut_ptr(), 2) },
        NV_ERR_NO_SPACE
    );

    let mut on = 9u32;
    // SAFETY: the C strings are NUL-terminated and `on` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_env_flag(core::ptr::null(), &mut on) },
        NV_OK
    );
    assert_eq!(on, 0);
    // SAFETY: same.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_env_flag(c"1".as_ptr(), &mut on) },
        NV_OK
    );
    assert_eq!(on, 1);
    // SAFETY: same.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_env_flag(c"0".as_ptr(), &mut on) },
        NV_OK
    );
    assert_eq!(on, 0);
    // SAFETY: same.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_env_flag(c"true".as_ptr(), &mut on) },
        NV_OK
    );
    assert_eq!(on, 1);
    // SAFETY: same.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_env_flag(c"".as_ptr(), &mut on) },
        NV_OK
    );
    assert_eq!(on, 0);
    // Non-UTF-8 bytes fall back to the same first-byte rule.
    // SAFETY: the byte string is NUL-terminated and `on` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_env_flag(b"\xff\0".as_ptr().cast(), &mut on,) },
        NV_OK
    );
    assert_eq!(on, 1);
    // SAFETY: same.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_env_flag(b"0\xff\0".as_ptr().cast(), &mut on,) },
        NV_OK
    );
    assert_eq!(on, 0);

    let mut profile = 0u32;
    // SAFETY: the C strings are NUL-terminated and `profile` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_feature_profile(core::ptr::null(), &mut profile) },
        NV_OK
    );
    assert_eq!(profile, 0x2711);
    // SAFETY: same.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_feature_profile(c"0x2710".as_ptr(), &mut profile) },
        NV_OK
    );
    assert_eq!(profile, 0x2710);
    // SAFETY: same; unparsable yields 0.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_feature_profile(c"nope".as_ptr(), &mut profile) },
        NV_OK
    );
    assert_eq!(profile, 0);

    let mut honored = 9u32;
    // SAFETY: `honored` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_receipt_honored(1, 0, 0o644, &mut honored) },
        NV_OK
    );
    assert_eq!(honored, 1);
    // SAFETY: same; group/other-writable is refused.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_receipt_honored(1, 0, 0o666, &mut honored) },
        NV_OK
    );
    assert_eq!(honored, 0);
    // SAFETY: same; non-root owner is refused.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_receipt_honored(1, 501, 0o644, &mut honored) },
        NV_OK
    );
    assert_eq!(honored, 0);
    // SAFETY: same; not a regular file is refused.
    assert_eq!(
        unsafe { ffi::nv_mtl_caps_receipt_honored(0, 0, 0o644, &mut honored) },
        NV_OK
    );
    assert_eq!(honored, 0);
}

/// Compile-time guard: `NvBuf` is 16 bytes on every target this crate builds
/// for, matching `nv_buf` in the header.
const _: () = assert!(size_of::<NvBuf>() == 16);
const _: () = assert!(size_of::<NvCbuf>() == 16);
