//! Package container validation and staging outcomes.

use nvgsp_userclient::package::{
    self, BOOT_DESCRIPTOR_BYTES, HEADER_BYTES, MIN_PACKAGE_BYTES, PACKAGE_CAPACITY, PACKAGE_MAGIC,
    PackageError, StageEnv, StageOutcome,
};

const MIB: u64 = 1 << 20;

/// Build a package whose payloads are laid out in type order.
fn build_with(sizes: [u64; 6], version: u32) -> Vec<u8> {
    let count: usize = if version == 1 { 5 } else { 6 };
    let mut offsets = [0u64; 6];
    let mut cursor = HEADER_BYTES + count as u64 * 32;
    for (index, offset) in offsets.iter_mut().enumerate().take(count) {
        cursor = (cursor + 7) & !7u64;
        *offset = cursor;
        cursor += sizes[index];
    }
    let total = cursor;
    let mut bytes = vec![0u8; total as usize];
    bytes[0..8].copy_from_slice(&PACKAGE_MAGIC);
    put_u32(&mut bytes, 8, version);
    put_u32(&mut bytes, 12, count as u32);
    put_u64(&mut bytes, 16, total);
    for index in 0..count {
        let at = (HEADER_BYTES as usize) + index * 32;
        put_u32(&mut bytes, at, (index + 1) as u32);
        put_u64(&mut bytes, at + 8, offsets[index]);
        put_u64(&mut bytes, at + 16, sizes[index]);
    }
    bytes
}

fn valid_v2() -> Vec<u8> {
    build_with([MIB, 4096, 0x1000, BOOT_DESCRIPTOR_BYTES, 64, 4096], 2)
}

fn valid_v1() -> Vec<u8> {
    build_with([MIB, 4096, 0x1000, BOOT_DESCRIPTOR_BYTES, 64, 0], 1)
}

fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

/// Absolute offset of entry `index`'s field (`0` type, `4` flags, `8` offset,
/// `16` size, `24` reserved).
fn entry_field(index: usize, field: usize) -> usize {
    HEADER_BYTES as usize + index * 32 + field
}

fn error_of(bytes: &[u8]) -> PackageError {
    package::parse(bytes, true).expect_err("expected a parse error")
}

#[test]
fn reference_package_parses() {
    let bytes = valid_v2();
    let layout = package::parse(&bytes, true).unwrap();
    assert_eq!(layout.version, 2);
    assert_eq!(
        layout.sizes,
        [MIB, 4096, 0x1000, BOOT_DESCRIPTOR_BYTES, 64, 4096]
    );
    assert!(layout.has_ucodes());
    assert_eq!(layout.size_of(1), Some(MIB));
    assert_eq!(layout.size_of(6), Some(4096));
    assert_eq!(layout.size_of(7), None);
    assert_eq!(layout.size_of(0), None);
}

#[test]
fn container_header_errors() {
    let mut bytes = valid_v2();
    bytes[0] = b'X';
    assert_eq!(error_of(&bytes), PackageError::Magic);

    let mut bytes = valid_v2();
    put_u32(&mut bytes, 8, 0);
    assert_eq!(error_of(&bytes), PackageError::Version);
    put_u32(&mut bytes, 8, 3);
    assert_eq!(error_of(&bytes), PackageError::Version);

    let mut bytes = valid_v2();
    put_u32(&mut bytes, 12, 5);
    assert_eq!(error_of(&bytes), PackageError::EntryCount);

    let mut bytes = valid_v2();
    let total = bytes.len() as u64;
    put_u64(&mut bytes, 16, total + 1);
    assert_eq!(error_of(&bytes), PackageError::TotalBytes);

    let mut bytes = valid_v2();
    put_u64(&mut bytes, 24, 1);
    assert_eq!(error_of(&bytes), PackageError::HeaderReserved);
}

#[test]
fn package_length_bounds() {
    let bytes = valid_v2();
    assert_eq!(
        error_of(&bytes[..(MIN_PACKAGE_BYTES - 1) as usize]),
        PackageError::TooShort
    );
    assert_eq!(
        error_of(&bytes[..HEADER_BYTES as usize]),
        PackageError::TooShort
    );
    // `parse` rejects anything above kPackageCapacity before reading it.
    let oversized = vec![0u8; (PACKAGE_CAPACITY + 1) as usize];
    assert_eq!(error_of(&oversized), PackageError::TooLong);
}

#[test]
fn entry_directory_errors() {
    let mut bytes = valid_v2();
    put_u32(&mut bytes, entry_field(0, 0), 0);
    assert_eq!(error_of(&bytes), PackageError::TypeOutOfRange);

    let mut bytes = valid_v2();
    put_u32(&mut bytes, entry_field(0, 0), 7);
    assert_eq!(error_of(&bytes), PackageError::TypeOutOfRange);

    let mut bytes = valid_v2();
    put_u32(&mut bytes, entry_field(0, 4), 1);
    assert_eq!(error_of(&bytes), PackageError::EntryFlags);

    let mut bytes = valid_v2();
    put_u64(&mut bytes, entry_field(0, 24), 1);
    assert_eq!(error_of(&bytes), PackageError::EntryReserved);

    // Entry 1 must start after entry 0's payload.
    let mut bytes = valid_v2();
    put_u64(&mut bytes, entry_field(1, 8), HEADER_BYTES);
    assert_eq!(error_of(&bytes), PackageError::EntryOrder);

    // ... and be 8-byte aligned.
    let mut bytes = valid_v2();
    let first_end = HEADER_BYTES + 6 * 32 + MIB;
    put_u64(&mut bytes, entry_field(1, 8), first_end + 1);
    assert_eq!(error_of(&bytes), PackageError::EntryAlignment);

    // A payload that runs past the buffer.
    let mut bytes = valid_v2();
    let total = bytes.len() as u64;
    put_u64(&mut bytes, entry_field(5, 16), total);
    assert_eq!(error_of(&bytes), PackageError::EntryOutOfBounds);

    let mut bytes = valid_v2();
    put_u64(&mut bytes, entry_field(0, 16), 0);
    assert_eq!(error_of(&bytes), PackageError::EntryEmpty);

    // Entry 1 claims type 1 again.
    let mut bytes = valid_v2();
    put_u32(&mut bytes, entry_field(1, 0), 1);
    assert_eq!(error_of(&bytes), PackageError::DuplicateType);
}

#[test]
fn fixed_payload_sizes() {
    let mut bytes = build_with([MIB, 4096, 0x1000, BOOT_DESCRIPTOR_BYTES, 64, 4095], 2);
    assert_eq!(error_of(&bytes), PackageError::UcodesSize);

    // 96 MiB + 1 is over the ucodes ceiling.
    bytes = build_with(
        [MIB, 4096, 0x1000, BOOT_DESCRIPTOR_BYTES, 64, (96 << 20) + 1],
        2,
    );
    assert_eq!(error_of(&bytes), PackageError::UcodesSize);

    let bytes = build_with([4096, 4096, 0x1000, BOOT_DESCRIPTOR_BYTES, 64, 4096], 2);
    assert_eq!(error_of(&bytes), PackageError::FwImageSize);

    // The 256 MiB firmware ceiling can never be reached inside a 128 MiB
    // package: the capacity check fires first, exactly like parsePackage().
    let bytes = build_with(
        [
            (256 << 20) + 1,
            4096,
            0x1000,
            BOOT_DESCRIPTOR_BYTES,
            64,
            4096,
        ],
        2,
    );
    assert_eq!(error_of(&bytes), PackageError::TooLong);
    // The largest image that still fits the package is accepted.
    let big = build_with(
        [127 << 20, 4096, 0x1000, BOOT_DESCRIPTOR_BYTES, 64, 4096],
        2,
    );
    assert!(package::parse(&big, true).is_ok());

    let bytes = build_with([MIB, 8192, 0x1000, BOOT_DESCRIPTOR_BYTES, 64, 4096], 2);
    assert_eq!(error_of(&bytes), PackageError::SignatureSize);

    let bytes = build_with([MIB, 4096, 0x800, BOOT_DESCRIPTOR_BYTES, 64, 4096], 2);
    assert_eq!(error_of(&bytes), PackageError::BootImageSize);

    let bytes = build_with(
        [MIB, 4096, (1 << 20) + 1, BOOT_DESCRIPTOR_BYTES, 64, 4096],
        2,
    );
    assert_eq!(error_of(&bytes), PackageError::BootImageSize);

    let bytes = build_with([MIB, 4096, 0x1000, 83, 64, 4096], 2);
    assert_eq!(error_of(&bytes), PackageError::BootDescriptorSize);

    let bytes = build_with([MIB, 4096, 0x1000, BOOT_DESCRIPTOR_BYTES, 1 << 20, 4096], 2);
    assert_eq!(error_of(&bytes), PackageError::BooterLoadSize);

    // The one check the crate cannot make itself: Booter Load parsing.
    assert_eq!(
        package::parse(&valid_v2(), false),
        Err(PackageError::BooterLoadInvalid)
    );
    assert!(package::parse(&valid_v2(), true).is_ok());
}

#[test]
fn version_one_parses_but_never_stages() {
    let bytes = valid_v1();
    let layout = package::parse(&bytes, true).unwrap();
    assert_eq!(layout.version, 1);
    assert!(!layout.has_ucodes());
    assert_eq!(layout.size_of(6), None);

    // parsePackage() is fine with v1; stagePackage() then refuses because the
    // ucodes view is still null.
    assert_eq!(
        package::stage(bytes.len() as u64, Ok(layout), &StageEnv::default()),
        StageOutcome::BadMedia
    );
}

#[test]
fn staging_outcomes() {
    let bytes = valid_v2();
    let length = bytes.len() as u64;
    let parsed = package::parse(&bytes, true);

    assert_eq!(
        package::stage(length, parsed, &StageEnv::default()),
        StageOutcome::Staged
    );

    assert_eq!(
        package::stage(
            length,
            parsed,
            &StageEnv {
                already_staged: true,
                ..StageEnv::default()
            }
        ),
        StageOutcome::ExclusiveAccess
    );

    assert_eq!(
        package::stage(
            length,
            parsed,
            &StageEnv {
                pci_present: false,
                ..StageEnv::default()
            }
        ),
        StageOutcome::BadArgument
    );
    assert_eq!(
        package::stage(0, parsed, &StageEnv::default()),
        StageOutcome::BadArgument
    );
    assert_eq!(
        package::stage(PACKAGE_CAPACITY + 1, parsed, &StageEnv::default()),
        StageOutcome::BadArgument
    );

    assert_eq!(
        package::stage(length, Err(PackageError::Magic), &StageEnv::default()),
        StageOutcome::BadMedia
    );

    assert_eq!(
        package::stage(
            length,
            parsed,
            &StageEnv {
                registers_ok: false,
                ..StageEnv::default()
            }
        ),
        StageOutcome::NotReady
    );
    assert_eq!(
        package::stage(
            length,
            parsed,
            &StageEnv {
                fb_size_mb: 0,
                ..StageEnv::default()
            }
        ),
        StageOutcome::NotReady
    );

    for env in [
        StageEnv {
            gsp_staged: false,
            ..StageEnv::default()
        },
        StageEnv {
            booter_staged: false,
            ..StageEnv::default()
        },
        StageEnv {
            init_staged: false,
            ..StageEnv::default()
        },
    ] {
        assert_eq!(package::stage(length, parsed, &env), StageOutcome::NoMemory);
    }

    // Every outcome carries the code the C++ returns.
    assert_eq!(StageOutcome::Staged.code().raw(), 0);
    assert_eq!(StageOutcome::BadArgument.code().raw(), 0xe000_02c2);
    assert_eq!(StageOutcome::ExclusiveAccess.code().raw(), 0xe000_02c5);
    assert_eq!(StageOutcome::BadMedia.code().raw(), 0xe000_02d1);
    assert_eq!(StageOutcome::NotReady.code().raw(), 0xe000_02d8);
    assert_eq!(StageOutcome::NoMemory.code().raw(), 0xe000_02bd);
}

#[test]
fn commit_and_stage_agree_on_the_container() {
    // `commit` only bounds the length; the container check happens in
    // stagePackage, so a 32-byte blob is accepted by the selector and rejected
    // with kIOReturnBadMedia afterwards.
    use nvgsp_userclient::{Call, IoReturn};
    let state = nvgsp_userclient::ClientState {
        package_mapped: true,
        ..nvgsp_userclient::ClientState::administrator()
    };
    let decision = state.evaluate(&Call::new(0).scalars(&[HEADER_BYTES]).unwrap());
    assert!(decision.is_allowed());

    let blob = vec![0u8; HEADER_BYTES as usize];
    let parsed = package::parse(&blob, true);
    assert_eq!(parsed, Err(PackageError::TooShort));
    assert_eq!(
        package::stage(HEADER_BYTES, parsed, &StageEnv::default()).code(),
        IoReturn::BadMedia
    );
}
