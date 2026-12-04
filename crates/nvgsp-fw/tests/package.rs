//! Firmware package v1/v2: magic, entry table, range/overlap/overflow checks
//! and the per-component size policy.

#[path = "support/fixtures.rs"]
mod fixtures;

use fixtures::{build_booter_load, put_u32, put_u64};
use nvgsp_fw::package::{
    PACKAGE_CAPACITY, PACKAGE_ENTRIES, PACKAGE_ENTRIES_V1, PACKAGE_ENTRY_BYTES,
    PACKAGE_HEADER_BYTES, PACKAGE_MAGIC, PACKAGE_TYPE_BOOTER_LOAD, PACKAGE_TYPE_FW_IMAGE,
    PACKAGE_TYPE_UCODES, PACKAGE_VERSION, PackageError, PackageHeader, parse_package,
};

const FW_IMAGE: usize = 1 << 20;
const SIGNATURE: usize = 4096;
const BOOT_IMAGE: usize = 0x1000;
const DESCRIPTOR: usize = 84;
const UCODES: usize = 4096;

/// Build a package in component order (1..=count). Returns the bytes and the
/// offset of every entry record.
fn build(version: u32, sizes: &[usize]) -> (Vec<u8>, Vec<usize>) {
    let count = sizes.len();
    assert_eq!(count as u32, if version == 1 { 5 } else { 6 });
    let payload_start = PACKAGE_HEADER_BYTES + count * PACKAGE_ENTRY_BYTES;
    let mut offsets = Vec::with_capacity(count);
    let mut cursor = payload_start;
    for size in sizes {
        offsets.push(cursor);
        cursor = (cursor + size + 7) & !7;
    }
    let total = cursor;
    let mut bytes = vec![0u8; total];
    let header = PackageHeader {
        magic: PACKAGE_MAGIC,
        version,
        entry_count: count as u32,
        total_bytes: total as u64,
        reserved: 0,
    };
    assert!(header.encode(&mut bytes[..PACKAGE_HEADER_BYTES]));

    let booter = build_booter_load(0x400, 1, 0, 1, 3);
    for (index, size) in sizes.iter().enumerate() {
        let entry_offset = PACKAGE_HEADER_BYTES + index * PACKAGE_ENTRY_BYTES;
        let entry = nvgsp_fw::package::PackageEntry {
            entry_type: index as u32 + 1,
            flags: 0,
            offset: offsets[index] as u64,
            size: *size as u64,
            reserved: 0,
        };
        assert!(entry.encode(&mut bytes[entry_offset..entry_offset + PACKAGE_ENTRY_BYTES]));
        if index as u32 + 1 == PACKAGE_TYPE_BOOTER_LOAD {
            let start = offsets[index];
            let copy = booter.bytes.len().min(*size);
            bytes[start..start + copy].copy_from_slice(&booter.bytes[..copy]);
        }
    }
    (bytes, offsets)
}

fn valid_v2() -> (Vec<u8>, Vec<usize>) {
    build(
        PACKAGE_VERSION,
        &[FW_IMAGE, SIGNATURE, BOOT_IMAGE, DESCRIPTOR, 0x600, UCODES],
    )
}

fn entry_field(bytes: &mut [u8], index: usize, field: usize, value: u64) {
    let offset = PACKAGE_HEADER_BYTES + index * PACKAGE_ENTRY_BYTES + field;
    match field {
        0 | 4 => put_u32(bytes, offset, value as u32),
        8 | 16 | 24 => put_u64(bytes, offset, value),
        _ => unreachable!(),
    }
}

#[test]
fn valid_v2_parse() {
    let (bytes, offsets) = valid_v2();
    let package = parse_package(&bytes).expect("valid v2");
    assert_eq!(package.version, 2);
    assert_eq!(package.total_bytes as usize, bytes.len());
    assert_eq!(package.fw_image.len(), FW_IMAGE);
    assert_eq!(package.signature.len(), SIGNATURE);
    assert_eq!(package.boot_image.len(), BOOT_IMAGE);
    assert_eq!(package.boot_descriptor.len(), DESCRIPTOR);
    assert_eq!(package.booter_load.len(), 0x600);
    assert_eq!(package.ucodes.expect("ucodes").len(), UCODES);
    assert_eq!(package.get(PACKAGE_TYPE_FW_IMAGE).unwrap().len(), FW_IMAGE);
    assert_eq!(package.get(PACKAGE_TYPE_UCODES).unwrap().len(), UCODES);
    assert_eq!(package.get(7), None);
    assert_eq!(
        &bytes[offsets[1]..offsets[1] + SIGNATURE],
        package.signature
    );
}

#[test]
fn valid_v1_parse_has_no_ucodes() {
    let (bytes, _) = build(1, &[FW_IMAGE, SIGNATURE, BOOT_IMAGE, DESCRIPTOR, 0x600]);
    let package = parse_package(&bytes).expect("valid v1");
    assert_eq!(package.version, 1);
    assert!(package.ucodes.is_none());
    assert_eq!(PACKAGE_ENTRIES_V1, 5);
    assert_eq!(PACKAGE_ENTRIES, 6);
}

#[test]
fn truncated_input_is_rejected() {
    let (bytes, _) = valid_v2();
    for length in 0..192 {
        assert_eq!(
            parse_package(&bytes[..length]).unwrap_err(),
            PackageError::TooShort {
                bytes: length,
                need: 192
            }
        );
    }
    // Header-only v2: the entry table must follow.
    assert_eq!(
        parse_package(&bytes[..192]).unwrap_err(),
        PackageError::TooShortForEntries {
            bytes: 192,
            need: 224
        }
    );
}

#[test]
fn bad_magic_is_rejected() {
    let (mut bytes, _) = valid_v2();
    bytes[0] = b'X';
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::BadMagic {
            magic: [b'X', b'V', b'G', b'S', b'P', b'K', b'G', 0]
        }
    );
}

#[test]
fn header_fields_are_checked() {
    let (mut bytes, _) = valid_v2();
    put_u32(&mut bytes, 8, 3);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::UnsupportedVersion { version: 3 }
    );

    let (mut bytes, _) = valid_v2();
    put_u32(&mut bytes, 12, 5);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntryCountMismatch {
            declared: 5,
            expected: 6
        }
    );

    let (mut bytes, _) = valid_v2();
    let length = bytes.len() as u64;
    put_u64(&mut bytes, 16, length - 8);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::TotalBytesMismatch {
            declared: length - 8,
            actual: length
        }
    );

    let (mut bytes, _) = valid_v2();
    put_u64(&mut bytes, 24, 1);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::HeaderReservedNotZero { reserved: 1 }
    );
}

#[test]
fn too_large_package_is_rejected() {
    let bytes = vec![0u8; PACKAGE_CAPACITY as usize + 1];
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::TooLarge {
            bytes: PACKAGE_CAPACITY + 1,
            capacity: PACKAGE_CAPACITY
        }
    );
    assert_eq!(PACKAGE_CAPACITY, 128 << 20);
}

#[test]
fn entry_type_flags_and_reserved_are_checked() {
    let (mut bytes, _) = valid_v2();
    entry_field(&mut bytes, 0, 0, 0);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntryTypeOutOfRange {
            index: 0,
            entry_type: 0,
            count: 6
        }
    );

    let (mut bytes, _) = valid_v2();
    entry_field(&mut bytes, 5, 0, 7);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntryTypeOutOfRange {
            index: 5,
            entry_type: 7,
            count: 6
        }
    );

    let (mut bytes, _) = valid_v2();
    entry_field(&mut bytes, 1, 4, 1);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntryFlagsNotZero { index: 1, flags: 1 }
    );

    let (mut bytes, _) = valid_v2();
    entry_field(&mut bytes, 2, 24, 0x8000_0000);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntryReservedNotZero {
            index: 2,
            reserved: 0x8000_0000
        }
    );
}

#[test]
fn entry_offsets_must_be_aligned_and_ordered() {
    let (mut bytes, offsets) = valid_v2();
    entry_field(&mut bytes, 0, 8, offsets[0] as u64 + 4);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntryOffsetUnaligned {
            index: 0,
            offset: offsets[0] as u64 + 4
        }
    );

    // Overlap: second component starts inside the first.
    let (mut bytes, offsets) = valid_v2();
    entry_field(&mut bytes, 1, 8, offsets[1] as u64 - 8);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntryOverlapsPrevious {
            index: 1,
            offset: offsets[1] as u64 - 8,
            previous_end: (offsets[0] + FW_IMAGE) as u64
        }
    );

    let (mut bytes, _) = valid_v2();
    let length = bytes.len() as u64;
    entry_field(&mut bytes, 0, 8, length + 8);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntryOffsetBeyondLength {
            index: 0,
            offset: length + 8,
            length
        }
    );
}

#[test]
fn entry_sizes_must_be_nonzero_and_fit() {
    let (mut bytes, _) = valid_v2();
    entry_field(&mut bytes, 0, 16, 0);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntrySizeZero { index: 0 }
    );

    // u64 size overflow: `entry.size > length - entry.offset`.
    let (mut bytes, offsets) = valid_v2();
    let length = bytes.len() as u64;
    entry_field(&mut bytes, 0, 16, u64::MAX);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntrySizeBeyondLength {
            index: 0,
            size: u64::MAX,
            offset: offsets[0] as u64,
            length
        }
    );

    // One byte past the end of the buffer.
    let (mut bytes, offsets) = valid_v2();
    let length = bytes.len() as u64;
    let available = length - offsets[1] as u64;
    entry_field(&mut bytes, 1, 16, available + 1);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::EntrySizeBeyondLength {
            index: 1,
            size: available + 1,
            offset: offsets[1] as u64,
            length
        }
    );
}

#[test]
fn duplicate_components_are_rejected() {
    let (mut bytes, _) = valid_v2();
    entry_field(&mut bytes, 1, 0, PACKAGE_TYPE_FW_IMAGE as u64);
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::DuplicateComponent {
            entry_type: PACKAGE_TYPE_FW_IMAGE
        }
    );
}

#[test]
fn component_size_policy_is_enforced() {
    let (bytes, _) = build(
        PACKAGE_VERSION,
        &[FW_IMAGE, SIGNATURE, BOOT_IMAGE, DESCRIPTOR, 0x600, 100],
    );
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::UcodesSizeOutOfRange { size: 100 }
    );

    let (bytes, _) = build(
        PACKAGE_VERSION,
        &[
            FW_IMAGE - 1,
            SIGNATURE,
            BOOT_IMAGE,
            DESCRIPTOR,
            0x600,
            UCODES,
        ],
    );
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::FwImageSizeOutOfRange {
            size: (FW_IMAGE - 1) as u64
        }
    );

    let (bytes, _) = build(
        PACKAGE_VERSION,
        &[
            FW_IMAGE,
            SIGNATURE - 1,
            BOOT_IMAGE,
            DESCRIPTOR,
            0x600,
            UCODES,
        ],
    );
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::SignatureSizeMismatch {
            size: (SIGNATURE - 1) as u64
        }
    );

    let (bytes, _) = build(
        PACKAGE_VERSION,
        &[
            FW_IMAGE,
            SIGNATURE,
            BOOT_IMAGE - 1,
            DESCRIPTOR,
            0x600,
            UCODES,
        ],
    );
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::BootImageSizeOutOfRange {
            size: (BOOT_IMAGE - 1) as u64
        }
    );

    let (bytes, _) = build(
        PACKAGE_VERSION,
        &[
            FW_IMAGE,
            SIGNATURE,
            BOOT_IMAGE,
            DESCRIPTOR - 1,
            0x600,
            UCODES,
        ],
    );
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::BootDescriptorSizeMismatch {
            size: (DESCRIPTOR - 1) as u64
        }
    );
}

#[test]
fn booter_load_component_is_parsed() {
    let (mut bytes, offsets) = valid_v2();
    // Corrupt the wrapper vendor inside the BooterLoad component.
    let start = offsets[4];
    put_u32(&mut bytes, start, 0x1002);
    let error = parse_package(&bytes).unwrap_err();
    assert_eq!(
        error,
        PackageError::BooterLoadInvalid(nvgsp_fw::booter::BooterParseError::BadVendor {
            vendor: 0x1002
        })
    );
}

#[test]
fn booter_load_upper_bound_is_enforced() {
    // 1 MiB is rejected before parsing (`NVGspPackage.hpp:84` is `<`, not `<=`).
    let (bytes, _) = build(
        PACKAGE_VERSION,
        &[FW_IMAGE, SIGNATURE, BOOT_IMAGE, DESCRIPTOR, 1 << 20, UCODES],
    );
    assert_eq!(
        parse_package(&bytes).unwrap_err(),
        PackageError::BooterLoadTooLarge { size: 1 << 20 }
    );
}
