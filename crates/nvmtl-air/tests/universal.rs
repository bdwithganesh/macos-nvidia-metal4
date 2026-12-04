//! Universal (fat) container handling: slice selection, nesting and the
//! malformed-table paths.

mod common;

use common::{build, compute_specs, fat_header, graphics_specs, read_u64, wrap};
use nvmtl_air::format::{BITCODE_OFFSET_FIELD, BITCODE_WRAPPER_MAGIC};
use nvmtl_air::{Error, Metallib};

#[test]
fn universal_wrapping_an_air_container_selects_it() {
    let air = build(&compute_specs());
    let data = wrap(&[&air]);
    let lib = Metallib::parse(&data).expect("fat container with one AIR slice");
    assert_eq!(lib.len(), 14);
    assert_eq!(lib.functions()[0].name(), "k_c00");
}

#[test]
fn universal_skips_a_slice_whose_modules_are_not_bitcode() {
    // First slice is a valid container, but its first module is machine code
    // (the copy of a Metal GPU slice); the parser must move to the next one.
    let mut machine = build(&graphics_specs());
    let bc = read_u64(&machine, BITCODE_OFFSET_FIELD) as usize;
    machine[bc..bc + 4].copy_from_slice(&[0, 0, 0, 0]);
    let air = build(&compute_specs());

    let data = wrap(&[&machine, &air]);
    let lib = Metallib::parse(&data).expect("AIR slice is second");
    assert_eq!(lib.len(), 14);
    assert_eq!(lib.functions()[0].name(), "k_c00");
}

#[test]
fn universal_without_an_air_slice_is_rejected() {
    let mut machine = build(&graphics_specs());
    let bc = read_u64(&machine, BITCODE_OFFSET_FIELD) as usize;
    machine[bc..bc + 4].copy_from_slice(&[0, 0, 0, 0]);
    assert_eq!(
        Metallib::parse(&wrap(&[&machine])).unwrap_err(),
        Error::UniversalWithoutAirSlice
    );
}

#[test]
fn universal_takes_the_first_air_slice() {
    let first = build(&compute_specs());
    let second = build(&graphics_specs());
    let data = wrap(&[&first, &second]);
    let lib = Metallib::parse(&data).unwrap();
    assert_eq!(lib.len(), 14);
    assert_eq!(lib.functions()[0].name(), "k_c00");
}

#[test]
fn universal_accepts_the_bitcode_wrapper_magic() {
    let mut air = build(&graphics_specs());
    let bc = read_u64(&air, BITCODE_OFFSET_FIELD) as usize;
    air[bc..bc + 4].copy_from_slice(&BITCODE_WRAPPER_MAGIC);
    let data = wrap(&[&air]);
    let lib = Metallib::parse(&data).expect("0x0b17c0de modules are AIR");
    assert_eq!(lib.len(), 5);
}

#[test]
fn universal_skips_a_slice_with_zero_functions() {
    let empty = build(&[]);
    assert_eq!(
        Metallib::parse(&wrap(&[&empty])).unwrap_err(),
        Error::UniversalWithoutAirSlice
    );
}

#[test]
fn universal_with_zero_arches_is_rejected() {
    let data = fat_header(0, &[]);
    assert_eq!(data.len(), 8);
    assert_eq!(
        Metallib::parse(&data).unwrap_err(),
        Error::UniversalWithoutAirSlice
    );
}

#[test]
fn universal_invalid_slice_bounds_are_skipped() {
    let air = build(&compute_specs());
    let header_len = 8 + 2 * 20;
    let data = {
        let mut bytes = fat_header(
            2,
            &[(0xffff, 0xffff), (header_len as u32, air.len() as u32)],
        );
        bytes.extend_from_slice(&air);
        bytes
    };
    assert_eq!(Metallib::parse(&data).unwrap().len(), 14);
}

#[test]
fn universal_table_truncation_is_rejected() {
    // Claims two architecture entries but only carries the first.
    let data = fat_header(2, &[(0, 0)]);
    match Metallib::parse(&data).unwrap_err() {
        Error::UniversalTableTruncated {
            index,
            claimed,
            offset,
            len,
        } => {
            assert_eq!(index, 1);
            assert_eq!(claimed, 2);
            assert_eq!(offset, 28);
            assert_eq!(len, 28);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn universal_self_reference_is_rejected_instead_of_recursing_forever() {
    // A one-entry fat file whose slice is the whole file. The C parser
    // recurses until the stack is gone; the port stops at the depth cap.
    let data = fat_header(1, &[(0, 28)]);
    assert_eq!(data.len(), 28);
    assert_eq!(
        Metallib::parse(&data).unwrap_err(),
        Error::UniversalNestingTooDeep { depth: 8 }
    );
}

#[test]
fn universal_nested_twice_is_accepted() {
    let air = build(&graphics_specs());
    let inner = wrap(&[&air]);
    let outer = wrap(&[&inner]);
    assert_eq!(Metallib::parse(&outer).unwrap().len(), 5);
}

#[test]
fn sixty_four_bit_fat_magic_is_not_accepted() {
    // The C parser only knows 0xcafebabe (32-bit architecture fields);
    // 0xcafebabf falls through to the plain path and is too short.
    let mut data = vec![0xca, 0xfe, 0xba, 0xbf];
    data.extend_from_slice(&[0u8; 24]);
    assert_eq!(
        Metallib::parse(&data).unwrap_err(),
        Error::TooShort {
            len: 28,
            minimum: 0x58
        }
    );
}
