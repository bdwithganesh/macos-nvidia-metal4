//! GMCAPI init encoder, response/MMU-notice decoders, NVKV writer and the
//! registry encoder.

use nvgsp_fw::gmc::{
    GMC_HEADER_BYTES, GMC_INIT_COMMAND, GMC_INIT_MAX_RESPONSE, GMC_INIT_SEQUENCE,
    GMC_MMU_FAULT_QUEUED_COMMAND, GMC_NVDM_HEADER, GMC_RESPONSE_FLAG, GSP_ELEMENT_HEADER_BYTES,
    GmcBuildError, GmcHeader, GmcParseError, GspQueueElementHeader, GspSystemInfoParameters,
    MCTP_HEADER, MCTP_MAGIC, NVKV_KEY_REGISTRY_NAME, NVKV_KEY_REGISTRY_U32, NvkvWriter,
    build_gmc_init, encode_registry, gmc_read32, hypervisor_type, parse_gmc_init_response,
    parse_gmc_mmu_notice615,
};

const PREFIX: usize = GSP_ELEMENT_HEADER_BYTES + GMC_HEADER_BYTES;

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn system() -> GspSystemInfoParameters {
    GspSystemInfoParameters {
        bar0: 0x9000_0000,
        bar1: 0xb000_0000,
        bar2: 0xd000_0000,
        domain_bus_device: 0x0000_0100,
        console_mem_size: 0x100000,
        max_user_va: 0x7fff_ffff_f000,
        pci_device_id: 0x2684,
        pci_sub_device_id: 0x0010_10de,
        pci_revision_id: 0xa1,
        pcie_link_cap: 0x0020_0000,
        gpu_behind_bridge: 1,
        flr_supported: 1,
        bar0_is_64_bit: 1,
        mnoc_available: 0,
        is_primary: 1,
        route_display_interrupts_to_cpu: 0,
        ..GspSystemInfoParameters::default()
    }
}

#[test]
fn abi_constants_match_the_cpp() {
    assert_eq!(GMC_INIT_COMMAND, 0x0001_0001);
    assert_eq!(GMC_INIT_SEQUENCE, 0x474d_4300_0000_0001);
    assert_eq!(GMC_RESPONSE_FLAG, 0x0100_0000);
    assert_eq!(GMC_NVDM_HEADER, 0x7e | (0x10de << 8) | (0x26 << 24));
    assert_eq!(GMC_NVDM_HEADER, 0x2610_de7e);
    assert_eq!(GMC_INIT_MAX_RESPONSE, 48 * 1024);
    assert_eq!(MCTP_MAGIC, 0x4d43_5450);
    assert_eq!(MCTP_HEADER, 0xc000_0001);
    assert_eq!(GMC_MMU_FAULT_QUEUED_COMMAND, 0x0004_0001);
    assert_eq!(GMC_HEADER_BYTES, 40);
    assert_eq!(GSP_ELEMENT_HEADER_BYTES, 24);
    assert_eq!(system().hypervisor_type, 4);
}

#[test]
fn nvkv_writer_words_and_padding() {
    let mut buffer = [0xaa_u8; 64];
    let mut kv = NvkvWriter::new(&mut buffer);
    assert!(kv.u32(0x12, 0x34));
    assert_eq!(kv.size(), 8);
    assert!(kv.u64(0x56, 0x1122_3344_5566_7788));
    assert_eq!(kv.size(), 24);
    assert!(kv.bytes(0x3070, b"abc"));
    // header + 8 padded bytes (5 real + 3 zero)
    assert_eq!(kv.size(), 40);
    assert_eq!(
        u64::from_le_bytes(buffer[0..8].try_into().unwrap()),
        0x34 << 32 | 0x12
    );
    assert_eq!(
        u64::from_le_bytes(buffer[8..16].try_into().unwrap()),
        (1u64 << 32) | (2u64 << 28) | 0x56
    );
    assert_eq!(
        u64::from_le_bytes(buffer[16..24].try_into().unwrap()),
        0x1122_3344_5566_7788
    );
    assert_eq!(
        u64::from_le_bytes(buffer[24..32].try_into().unwrap()),
        (3u64 << 32) | (3u64 << 28) | 0x3070
    );
    assert_eq!(&buffer[32..37], b"abc\0\0");

    // exactly 8 bytes left: the 8-byte header no longer fits
    let mut small = [0u8; 8];
    let mut kv = NvkvWriter::new(&mut small);
    assert!(kv.word(1));
    assert!(!kv.word(2));
    assert!(!kv.bytes(1, b"x"));
    assert_eq!(kv.size(), 8);
    // The tail of the buffer was filled with 0xaa, so the padding write is
    // observable: `bytes` must refuse before touching it.
    assert_eq!(small, 1u64.to_le_bytes());
}

#[test]
fn build_init_writes_the_exact_envelope_and_keys() {
    let mut record = [0u8; 4096];
    let bytes = build_gmc_init(&mut record, &system(), None).expect("build");
    assert_eq!(bytes, 408);
    assert_eq!(bytes as usize, PREFIX + 344);

    let envelope = GspQueueElementHeader::decode(&record).expect("envelope");
    assert_eq!(envelope.mctp_magic, MCTP_MAGIC);
    assert_eq!(envelope.mctp_header, MCTP_HEADER);
    assert_eq!(envelope.mctp_payload_size, bytes);
    assert_eq!(envelope.nvdm_header, GMC_NVDM_HEADER);
    assert_eq!(envelope.nvdm_payload_size, (GMC_HEADER_BYTES + 344) as u32);
    assert_eq!(envelope.reserved, 0);

    let gmc = GmcHeader::decode(&record[GSP_ELEMENT_HEADER_BYTES..]).expect("gmc");
    assert_eq!(gmc.command, GMC_INIT_COMMAND);
    assert_eq!(gmc.size, 344);
    assert_eq!(gmc.sequence, GMC_INIT_SEQUENCE);
    assert_eq!(gmc.status_or_max_response, GMC_INIT_MAX_RESPONSE);
    assert_eq!(gmc.reserved, [0; 5]);

    let kv = &record[PREFIX..PREFIX + 344];
    assert_eq!(
        u64::from_le_bytes(kv[0..8].try_into().unwrap()),
        (0x2684_u64 << 32) | 1
    );
    assert_eq!(
        u64::from_le_bytes(kv[8..16].try_into().unwrap()),
        (0x0010_10de_u64 << 32) | 2
    );
    assert_eq!(
        u64::from_le_bytes(kv[16..24].try_into().unwrap()),
        (0xa1_u64 << 32) | 3
    );
    assert_eq!(
        u64::from_le_bytes(kv[24..32].try_into().unwrap()),
        (0x88000_u64 << 32) | 0x10
    );
    assert_eq!(
        u64::from_le_bytes(kv[32..40].try_into().unwrap()),
        (0x1000_u64 << 32) | 0x11
    );
    assert_eq!(
        u64::from_le_bytes(kv[40..48].try_into().unwrap()),
        (4u64 << 32) | 0x40
    );
    // pcie key word then value: gpuBehindBridge | flrSupported<<1 | bar0Is64Bit<<2
    assert_eq!(
        u64::from_le_bytes(kv[88..96].try_into().unwrap()),
        (1u64 << 32) | (2u64 << 28) | 0x1000
    );
    assert_eq!(u64::from_le_bytes(kv[96..104].try_into().unwrap()), 0b111);
    // platformFlags: isPassthru<<1 | isPrimary<<2
    assert_eq!(
        u64::from_le_bytes(kv[104..112].try_into().unwrap()),
        (1u64 << 32) | (2u64 << 28) | 0x1001
    );
    assert_eq!(u64::from_le_bytes(kv[112..120].try_into().unwrap()), 0b100);
    // BAR values (keys at 0x1010/0x1011/0x1012).
    assert_eq!(
        u64::from_le_bytes(kv[160..168].try_into().unwrap()),
        0x9000_0000
    );
    assert_eq!(
        u64::from_le_bytes(kv[176..184].try_into().unwrap()),
        0xb000_0000
    );
    assert_eq!(
        u64::from_le_bytes(kv[192..200].try_into().unwrap()),
        0xd000_0000
    );
    // Driver name + version.
    assert_eq!(
        u64::from_le_bytes(kv[280..288].try_into().unwrap()),
        (13u64 << 32) | (3u64 << 28) | 0x1100
    );
    assert_eq!(&kv[288..301], b"NVGspControl\0");
    assert_eq!(
        u64::from_le_bytes(kv[304..312].try_into().unwrap()),
        (9u64 << 32) | (3u64 << 28) | 0x1101
    );
    assert_eq!(&kv[312..321], b"0.180.27\0");
    assert_eq!(
        u64::from_le_bytes(kv[336..344].try_into().unwrap()),
        (3u64 << 32) | 0x1110
    );
    // Everything after the message stays zeroed.
    assert!(record[PREFIX + 344..].iter().all(|byte| *byte == 0));
}

#[test]
fn build_init_rejects_bad_capacity_and_bars() {
    let mut small = [0u8; 63];
    assert_eq!(
        build_gmc_init(&mut small, &system(), None).unwrap_err(),
        GmcBuildError::CapacityTooSmall {
            capacity: 63,
            need: 64
        }
    );
    let mut huge = vec![0u8; 65537];
    assert_eq!(
        build_gmc_init(&mut huge, &system(), None).unwrap_err(),
        GmcBuildError::CapacityTooLarge { capacity: 65537 }
    );

    let mut record = [0u8; 4096];
    for bar in 0..3 {
        let mut info = system();
        match bar {
            0 => info.bar0 = 0,
            1 => info.bar1 = 0,
            _ => info.bar2 = 0,
        }
        assert_eq!(
            build_gmc_init(&mut record, &info, None).unwrap_err(),
            GmcBuildError::MissingBar { bar }
        );
    }
}

#[test]
fn registry_entries_are_encoded() {
    // One u32 entry: header (8) + entry (16) + name "Test\0" (5).
    let mut registry = vec![0u8; 29];
    put_u32(&mut registry, 0, 29);
    put_u32(&mut registry, 4, 1);
    put_u32(&mut registry, 8, 24); // name offset
    registry[12] = 1; // entry type
    put_u32(&mut registry, 16, 7); // value
    put_u32(&mut registry, 20, 4); // length
    registry[24..29].copy_from_slice(b"Test\0");

    let mut record = [0u8; 4096];
    let bytes = build_gmc_init(&mut record, &system(), Some(&registry)).expect("build");
    assert_eq!(bytes, 408 + 24);
    let kv = &record[PREFIX..PREFIX + 344 + 24];
    let name = &kv[344..352];
    assert_eq!(
        u64::from_le_bytes(name.try_into().unwrap()),
        (5u64 << 32) | (3u64 << 28) | u64::from(NVKV_KEY_REGISTRY_NAME)
    );
    assert_eq!(&kv[352..357], b"Test\0");
    let value = &kv[360..368];
    assert_eq!(
        u64::from_le_bytes(value.try_into().unwrap()),
        (7u64 << 32) | u64::from(NVKV_KEY_REGISTRY_U32)
    );
}

#[test]
fn registry_errors_match_the_cpp_checks() {
    let mut record = [0u8; 4096];
    assert_eq!(
        build_gmc_init(&mut record, &system(), Some(&[])).unwrap_err(),
        GmcBuildError::RegistryTooSmall { bytes: 0 }
    );

    let mut registry = vec![0u8; 16];
    put_u32(&mut registry, 0, 4);
    put_u32(&mut registry, 4, 0);
    assert_eq!(
        build_gmc_init(&mut record, &system(), Some(&registry)).unwrap_err(),
        GmcBuildError::RegistryCountInvalid { count: 0, size: 4 }
    );

    // count 33 > 32.
    let mut registry = vec![0u8; 8 + 33 * 16];
    let registry_bytes = registry.len() as u32;
    put_u32(&mut registry, 0, registry_bytes);
    put_u32(&mut registry, 4, 33);
    assert!(matches!(
        build_gmc_init(&mut record, &system(), Some(&registry)).unwrap_err(),
        GmcBuildError::RegistryCountInvalid { count: 33, .. }
    ));

    // name offset below the string table.
    let mut registry = vec![0u8; 8 + 16 + 8];
    let registry_bytes = registry.len() as u32;
    put_u32(&mut registry, 0, registry_bytes);
    put_u32(&mut registry, 4, 1);
    put_u32(&mut registry, 8, 4); // name < strings(24)
    registry[12] = 1;
    put_u32(&mut registry, 16, 0);
    put_u32(&mut registry, 20, 4);
    assert!(matches!(
        build_gmc_init(&mut record, &system(), Some(&registry)).unwrap_err(),
        GmcBuildError::RegistryEntryInvalid { index: 0, .. }
    ));

    // Unknown entry type.
    let mut registry = vec![0u8; 8 + 16 + 8];
    let registry_bytes = registry.len() as u32;
    put_u32(&mut registry, 0, registry_bytes);
    put_u32(&mut registry, 4, 1);
    put_u32(&mut registry, 8, 24);
    registry[12] = 4;
    put_u32(&mut registry, 16, 0);
    put_u32(&mut registry, 20, 4);
    registry[24..26].copy_from_slice(b"X\0");
    assert_eq!(
        build_gmc_init(&mut record, &system(), Some(&registry)).unwrap_err(),
        GmcBuildError::RegistryEntryTypeInvalid {
            index: 0,
            entry_type: 4
        }
    );

    // Type 1 must be length 4.
    registry[12] = 1;
    put_u32(&mut registry, 20, 2);
    assert_eq!(
        build_gmc_init(&mut record, &system(), Some(&registry)).unwrap_err(),
        GmcBuildError::RegistryScalarLengthInvalid {
            index: 0,
            length: 2
        }
    );

    // encode_registry can be called with a pre-made writer too.
    let mut buffer = [0u8; 64];
    let mut kv = NvkvWriter::new(&mut buffer);
    assert!(encode_registry(&mut kv, None).is_ok());
    assert_eq!(kv.size(), 0);
}

fn response_body(command: u32, size: u32, sequence: u64, status: u32) -> Vec<u8> {
    let total = PREFIX + size as usize;
    let mut record = vec![0u8; total];
    let envelope = GspQueueElementHeader {
        mctp_magic: MCTP_MAGIC,
        mctp_payload_size: total as u32,
        mctp_header: MCTP_HEADER,
        nvdm_header: GMC_NVDM_HEADER,
        nvdm_payload_size: (GMC_HEADER_BYTES as u32 + size) as u32,
        reserved: 0,
    };
    assert!(envelope.encode(&mut record[..GSP_ELEMENT_HEADER_BYTES]));
    let gmc = GmcHeader {
        command,
        size,
        sequence,
        status_or_max_response: status,
        reserved: [0; 5],
    };
    assert!(gmc.encode(&mut record[GSP_ELEMENT_HEADER_BYTES..PREFIX]));
    record
}

#[test]
fn init_response_decoding() {
    let record = response_body(
        GMC_INIT_COMMAND | GMC_RESPONSE_FLAG,
        0,
        GMC_INIT_SEQUENCE,
        0,
    );
    let header = parse_gmc_init_response(&record).expect("response");
    assert_eq!(header.command, 0x0101_0001);
    assert_eq!(header.size, 0);
    assert_eq!(header.sequence, GMC_INIT_SEQUENCE);

    let record = response_body(
        GMC_INIT_COMMAND | GMC_RESPONSE_FLAG,
        8,
        GMC_INIT_SEQUENCE,
        0,
    );
    assert_eq!(parse_gmc_init_response(&record).expect("response").size, 8);
}

#[test]
fn init_response_errors() {
    let good = response_body(
        GMC_INIT_COMMAND | GMC_RESPONSE_FLAG,
        0,
        GMC_INIT_SEQUENCE,
        0,
    );
    for length in 0..PREFIX {
        assert_eq!(
            parse_gmc_init_response(&good[..length]).unwrap_err(),
            GmcParseError::TooShort { bytes: length }
        );
    }
    let mut huge = vec![0u8; 65537];
    assert_eq!(
        parse_gmc_init_response(&huge).unwrap_err(),
        GmcParseError::TooLarge { bytes: 65537 }
    );
    huge.truncate(PREFIX);
    assert!(parse_gmc_init_response(&huge).is_err());

    let mut bad = good.clone();
    put_u32(&mut bad, 0, 0);
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::BadMctpMagic { value: 0 }
    );

    let mut bad = good.clone();
    put_u32(&mut bad, 8, 0);
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::BadMctpHeader { value: 0 }
    );

    let mut bad = good.clone();
    put_u32(&mut bad, 12, 0);
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::BadNvdmHeader { value: 0 }
    );

    let mut bad = good.clone();
    put_u32(&mut bad, 20, 1);
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::EnvelopeReservedNotZero { value: 1 }
    );

    let mut bad = good.clone();
    put_u32(&mut bad, 4, 63);
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::PayloadSizeOutOfRange {
            size: 63,
            bytes: 64
        }
    );

    let mut bad = good.clone();
    put_u32(&mut bad, 16, 39);
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::NvdmSizeMismatch {
            declared: 39,
            expected: 40
        }
    );

    let mut bad = good.clone();
    put_u32(&mut bad, 28, 4); // g.size
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::MessageSizeMismatch {
            declared: 4,
            expected: 0
        }
    );

    let bad = response_body(
        GMC_INIT_COMMAND | GMC_RESPONSE_FLAG,
        GMC_INIT_MAX_RESPONSE + 1,
        GMC_INIT_SEQUENCE,
        0,
    );
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::ResponseTooLarge {
            size: GMC_INIT_MAX_RESPONSE + 1
        }
    );

    let mut bad = good.clone();
    put_u32(&mut bad, 24, GMC_INIT_COMMAND);
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::BadCommand {
            value: GMC_INIT_COMMAND
        }
    );

    let mut bad = good.clone();
    put_u64(&mut bad, 32, 1);
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::BadSequence { value: 1 }
    );

    let mut bad = good.clone();
    put_u32(&mut bad, 56, 9); // gmc.reserved[3]
    assert_eq!(
        parse_gmc_init_response(&bad).unwrap_err(),
        GmcParseError::HeaderReservedNotZero { index: 3, value: 9 }
    );
}

#[test]
fn mmu_notice_decoding() {
    let mut packet = vec![0u8; PREFIX];
    let envelope = GspQueueElementHeader {
        mctp_magic: MCTP_MAGIC,
        mctp_payload_size: PREFIX as u32,
        mctp_header: MCTP_HEADER,
        nvdm_header: GMC_NVDM_HEADER,
        nvdm_payload_size: GMC_HEADER_BYTES as u32,
        reserved: 0,
    };
    assert!(envelope.encode(&mut packet[..GSP_ELEMENT_HEADER_BYTES]));
    let gmc = GmcHeader {
        command: GMC_MMU_FAULT_QUEUED_COMMAND,
        size: 0,
        sequence: 5,
        status_or_max_response: 0,
        reserved: [0; 5],
    };
    assert!(gmc.encode(&mut packet[GSP_ELEMENT_HEADER_BYTES..]));
    let header = parse_gmc_mmu_notice615(&packet).expect("notice");
    assert_eq!(header.sequence, 5);

    assert_eq!(
        parse_gmc_mmu_notice615(&packet[..63]).unwrap_err(),
        GmcParseError::NoticeLengthMismatch { bytes: 63 }
    );
    let mut too_long = packet.clone();
    too_long.push(0);
    assert_eq!(
        parse_gmc_mmu_notice615(&too_long).unwrap_err(),
        GmcParseError::NoticeLengthMismatch { bytes: 65 }
    );

    let mut bad = packet.clone();
    put_u32(&mut bad, GSP_ELEMENT_HEADER_BYTES, 0x40002);
    assert_eq!(
        parse_gmc_mmu_notice615(&bad).unwrap_err(),
        GmcParseError::BadNoticeCommand { value: 0x40002 }
    );

    let mut bad = packet.clone();
    put_u32(&mut bad, GSP_ELEMENT_HEADER_BYTES + 4, 1);
    assert_eq!(
        parse_gmc_mmu_notice615(&bad).unwrap_err(),
        GmcParseError::NoticeSizeNotZero { size: 1 }
    );

    let mut bad = packet.clone();
    put_u64(&mut bad, GSP_ELEMENT_HEADER_BYTES + 8, 0);
    assert_eq!(
        parse_gmc_mmu_notice615(&bad).unwrap_err(),
        GmcParseError::NoticeSequenceZero
    );

    let mut bad = packet.clone();
    put_u32(&mut bad, GSP_ELEMENT_HEADER_BYTES + 16, 1);
    assert_eq!(
        parse_gmc_mmu_notice615(&bad).unwrap_err(),
        GmcParseError::NoticeStatusNotZero { value: 1 }
    );
}

#[test]
fn hypervisor_vendor_strings() {
    let cpuid = |vendor: &[u8; 12]| -> (u32, u32, u32) {
        (
            u32::from_le_bytes(vendor[0..4].try_into().unwrap()),
            u32::from_le_bytes(vendor[4..8].try_into().unwrap()),
            u32::from_le_bytes(vendor[8..12].try_into().unwrap()),
        )
    };
    for (index, vendor) in [
        b"XenVMMXenVMM",
        b"VMwareVMware",
        b"Microsoft Hv",
        b"KVMKVMKVM\0\0\0",
    ]
    .into_iter()
    .enumerate()
    {
        let (ebx, ecx, edx) = cpuid(vendor);
        assert_eq!(hypervisor_type(ebx, ecx, edx), index as u32);
    }
    let (ebx, ecx, edx) = cpuid(b"NotAHypervis");
    assert_eq!(hypervisor_type(ebx, ecx, edx), 4);
    assert_eq!(gmc_read32(&[1, 2, 3, 4]), Some(0x0403_0201));
    assert_eq!(gmc_read32(&[1, 2]), None);
}
