//! Real project fixture: `gfx.metallib`, built from `tools/nvaccel/air/gfx.metal`.
//!
//! This is the container that exposed the list-length bug (README "During
//! offline AIR validation"): the header's list length (621) excludes the
//! four-byte count, so the last entry ends at `list + 4 + 621` = the bitcode
//! offset. The malformed cases below mirror `tests/test_metallib_parser.py`.

mod common;

use common::{fat_header, find_tag, hex, read_u32, read_u64, write_u32, write_u64};
use nvmtl_air::format::{
    BITCODE_LENGTH_FIELD, BITCODE_OFFSET_FIELD, BITCODE_WRAPPER_MAGIC, FUNCTION_LIST_LENGTH_FIELD,
    FUNCTION_LIST_OFFSET_FIELD, MAX_FUNCTIONS,
};
use nvmtl_air::{Error, FunctionType, Metallib, unwrap_bitcode};

const GFX: &[u8] = include_bytes!("data/gfx.metallib");

const NAMES: [&str; 5] = ["v_main", "v_pull", "v_depth", "f_main", "f_flat"];
const TYPES: [FunctionType; 5] = [
    FunctionType::Vertex,
    FunctionType::Vertex,
    FunctionType::Vertex,
    FunctionType::Fragment,
    FunctionType::Fragment,
];
const HASHES: [&str; 5] = [
    "cc33bbfc4f9dba3c2e31df84a020e91acef05aaa8ee646aaa139c51bc1210964",
    "f2290ab88923c6c94d6c6508a65ab72f65b28474632e1e53a045b4ff1741982d",
    "58e095086739ee1056d38169db4ab60fe904364c49cd599f23c012f30d208782",
    "8ea13215b32ff2590abf4ef630c48800ec20cc702302c2de0624ce5b59dd4981",
    "d20adc61b82927225ade295aa6ea0312e6c9bfac1e1322b2912cef1d1c3dd5d0",
];
const MODULE_SIZES: [u64; 5] = [0xcf0, 0xbc0, 0xb80, 0xca0, 0xb70];
const MODULE_OFFSETS: [u64; 5] = [0, 0xcf0, 0x18b0, 0x2430, 0x30d0];

#[test]
fn real_graphics_fixture_parses() {
    assert_eq!(GFX.len(), 16_253);
    let lib = Metallib::parse(GFX).expect("real gfx fixture");

    assert_eq!(lib.len(), 5);
    assert_eq!(read_u64(GFX, FUNCTION_LIST_OFFSET_FIELD), 0x58);
    assert_eq!(read_u64(GFX, FUNCTION_LIST_LENGTH_FIELD), 621);
    assert_eq!(read_u64(GFX, BITCODE_OFFSET_FIELD), 0x33d);
    assert_eq!(read_u64(GFX, BITCODE_LENGTH_FIELD), 0x3c40);

    let mut sum = 0u64;
    for (index, function) in lib.functions().iter().enumerate() {
        assert_eq!(function.name(), NAMES[index]);
        assert_eq!(function.type_kind(), TYPES[index]);
        assert_eq!(hex(function.hash()), HASHES[index]);
        assert_eq!(function.module_size(), MODULE_SIZES[index]);
        assert_eq!(function.module_offset(), MODULE_OFFSETS[index]);
        assert_eq!(function.module_offset(), sum);
        sum += function.module_size();
        assert!(function.module().starts_with(&BITCODE_WRAPPER_MAGIC));

        // The modules are wrapper images; the bitstream parser will see the
        // inner BC image, which starts with the plain magic.
        let inner = unwrap_bitcode(function.module()).expect("wrapper header");
        assert!(inner.starts_with(b"BC\xc0\xde"));
    }
    assert_eq!(sum, read_u64(GFX, BITCODE_LENGTH_FIELD));
}

#[test]
fn real_last_entry_ends_at_the_declared_region_boundary() {
    let list = read_u64(GFX, FUNCTION_LIST_OFFSET_FIELD) as usize;
    let list_len = read_u64(GFX, FUNCTION_LIST_LENGTH_FIELD) as usize;
    let bc = read_u64(GFX, BITCODE_OFFSET_FIELD) as usize;
    let mut position = list + 4;
    for _ in 0..5 {
        position += read_u32(GFX, position) as usize;
    }
    assert_eq!(position, list + 4 + list_len);
    // Real Apple files keep the module/section tables between the function
    // list and the bitcode section, so the bitcode starts later.
    assert!(position < bc);
    // The bound the old parser used would have cut the last entry.
    assert!(position > list + list_len);
}

#[test]
fn real_header_field_overflow_is_rejected() {
    for offset in [
        FUNCTION_LIST_OFFSET_FIELD,
        FUNCTION_LIST_LENGTH_FIELD,
        BITCODE_OFFSET_FIELD,
        BITCODE_LENGTH_FIELD,
    ] {
        let mut data = GFX.to_vec();
        write_u64(&mut data, offset, u64::MAX);
        assert!(
            matches!(
                Metallib::parse(&data),
                Err(Error::SectionsOutOfRange { .. })
            ),
            "header field at {offset:#x}"
        );
    }
}

#[test]
fn real_last_entry_cannot_cross_the_declared_region() {
    let mut data = GFX.to_vec();
    let list_len = read_u64(&data, FUNCTION_LIST_LENGTH_FIELD);
    write_u64(&mut data, FUNCTION_LIST_LENGTH_FIELD, list_len - 1);
    match Metallib::parse(&data).unwrap_err() {
        Error::FunctionEntryOutOfRange {
            index,
            entry,
            remaining,
        } => {
            assert_eq!(index, 4);
            assert_eq!(entry, 124);
            assert_eq!(remaining, 123);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn real_entry_cannot_claim_the_whole_section() {
    let mut data = GFX.to_vec();
    let list = read_u64(&data, FUNCTION_LIST_OFFSET_FIELD) as usize;
    let list_len = read_u64(&data, FUNCTION_LIST_LENGTH_FIELD) as u32;
    write_u32(&mut data, list + 4, list_len + 1);
    match Metallib::parse(&data).unwrap_err() {
        Error::FunctionEntryOutOfRange {
            index: 0,
            entry,
            remaining,
        } => {
            assert_eq!(entry, list_len + 1);
            assert_eq!(remaining, u64::from(list_len));
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn real_count_must_fit_the_entry_region() {
    for count in [1000u32, MAX_FUNCTIONS + 1] {
        let mut data = GFX.to_vec();
        let list = read_u64(&data, FUNCTION_LIST_OFFSET_FIELD) as usize;
        write_u32(&mut data, list, count);
        let expected = if count > MAX_FUNCTIONS {
            Error::FunctionCountTooLarge { count }
        } else {
            Error::FunctionCountExceedsEntryRegion {
                count,
                list_len: 621,
            }
        };
        assert_eq!(Metallib::parse(&data).unwrap_err(), expected);
    }
}

#[test]
fn real_bitcode_range_overflow_is_rejected() {
    let mut data = GFX.to_vec();
    let mdsz = find_tag(&data, b"MDSZ");
    write_u64(&mut data, mdsz + 6, u64::MAX);
    match Metallib::parse(&data).unwrap_err() {
        Error::BadBitcodeRange {
            index, name, size, ..
        } => {
            assert_eq!(index, 0);
            assert_eq!(name, "v_main");
            assert_eq!(size, u64::MAX);
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let mut data = GFX.to_vec();
    let offt = find_tag(&data, b"OFFT");
    write_u64(&mut data, offt + 6 + 16, u64::MAX);
    assert!(matches!(
        Metallib::parse(&data),
        Err(Error::BadBitcodeRange {
            offset: u64::MAX,
            ..
        })
    ));
}

#[test]
fn real_truncated_input_is_rejected() {
    assert_eq!(
        Metallib::parse(&GFX[..0]).unwrap_err(),
        Error::TooShort {
            len: 0,
            minimum: 0x58
        }
    );
    assert_eq!(
        Metallib::parse(&GFX[..87]).unwrap_err(),
        Error::TooShort {
            len: 87,
            minimum: 0x58
        }
    );
    assert!(matches!(
        Metallib::parse(&GFX[..GFX.len() - 1]),
        Err(Error::SectionsOutOfRange { .. })
    ));
}

#[test]
fn real_fixture_in_a_universal_wrapper() {
    let mut data = fat_header(1, &[(28, GFX.len() as u32)]);
    data.extend_from_slice(GFX);
    let lib = Metallib::parse(&data).expect("wrapped real fixture");
    assert_eq!(lib.len(), 5);
    assert_eq!(lib.functions()[0].name(), "v_main");
}
