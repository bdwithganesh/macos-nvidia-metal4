//! Container layout, function entries, tags and every rejection path.
//!
//! Fixtures are assembled byte by byte in `tests/common/mod.rs`; the numbers
//! are the constants from `metallib.c`, not copies of a real file.

mod common;

use common::{
    Spec, assemble, build, compute_specs, entries_end, entry, entry_positions, fake_module,
    find_tag, graphics_specs, read_u32, read_u64, tag, write_u32, write_u64,
};
use nvmtl_air::format::{
    BITCODE_LENGTH_FIELD, BITCODE_OFFSET_FIELD, FUNCTION_LIST_LENGTH_FIELD,
    FUNCTION_LIST_OFFSET_FIELD, HASH_BYTES, MAX_FUNCTIONS,
};
use nvmtl_air::{Error, FunctionType, Metallib};

fn parse_err(data: &[u8]) -> Error {
    Metallib::parse(data).expect_err("container should have been rejected")
}

#[test]
fn compute_container_with_fourteen_functions() {
    let specs = compute_specs();
    let modules: Vec<Vec<u8>> = specs.iter().map(|s| s.module.clone()).collect();
    let data = build(&specs);
    let lib = Metallib::parse(&data).expect("14-function compute container");

    assert_eq!(lib.len(), 14);
    assert!(!lib.is_empty());
    let mut expected_offset = 0u64;
    for (index, function) in lib.functions().iter().enumerate() {
        assert_eq!(function.name(), format!("k_c{index:02}"));
        assert_eq!(function.function_type(), 2);
        assert_eq!(function.type_kind(), FunctionType::Kernel);
        assert_eq!(function.hash(), &[index as u8 + 1; HASH_BYTES]);
        assert_eq!(function.module(), &modules[index][..]);
        assert_eq!(function.module_offset(), expected_offset);
        assert_eq!(function.module_size(), modules[index].len() as u64);
        expected_offset += modules[index].len() as u64;
    }

    let list = read_u64(&data, FUNCTION_LIST_OFFSET_FIELD) as usize;
    let list_len = read_u64(&data, FUNCTION_LIST_LENGTH_FIELD) as usize;
    let bitcode = read_u64(&data, BITCODE_OFFSET_FIELD) as usize;
    assert_eq!(list, 0x58);
    assert_eq!(bitcode, entries_end(&data));
    assert_eq!(bitcode, list + 4 + list_len);
    assert_eq!(
        read_u64(&data, BITCODE_LENGTH_FIELD) as usize,
        expected_offset as usize
    );
}

#[test]
fn graphics_container_with_five_functions() {
    let specs = graphics_specs();
    let data = build(&specs);
    let lib = Metallib::parse(&data).expect("5-function graphics container");

    assert_eq!(lib.len(), 5);
    let names: Vec<&str> = lib.functions().iter().map(|f| f.name()).collect();
    assert_eq!(names, ["v_s0", "v_s1", "v_s2", "f_s0", "f_s1"]);
    let kinds: Vec<FunctionType> = lib.functions().iter().map(|f| f.type_kind()).collect();
    assert_eq!(
        kinds,
        [
            FunctionType::Vertex,
            FunctionType::Vertex,
            FunctionType::Vertex,
            FunctionType::Fragment,
            FunctionType::Fragment,
        ]
    );
    for (index, function) in lib.functions().iter().enumerate() {
        assert_eq!(
            function.function_type(),
            specs[index].function_type.unwrap()
        );
        assert_eq!(function.hash(), &[200 + index as u8; HASH_BYTES]);
    }
    assert_eq!(lib.functions()[4].module(), &specs[4].module[..]);
}

#[test]
fn last_entry_ends_exactly_at_the_declared_region_boundary() {
    // The 0.9.25 fix: list_len counts the tagged entries and excludes the
    // four-byte count, so the last entry ends at list + 4 + list_len. The old
    // parser bounded it at list + list_len and rejected both real fixtures.
    for specs in [compute_specs(), graphics_specs()] {
        let data = build(&specs);
        let list = read_u64(&data, FUNCTION_LIST_OFFSET_FIELD) as usize;
        let list_len = read_u64(&data, FUNCTION_LIST_LENGTH_FIELD) as usize;
        assert_eq!(entries_end(&data), list + 4 + list_len);
        assert!(
            entries_end(&data) > list + list_len,
            "the pre-fix bound would cut the last entry"
        );
        Metallib::parse(&data).expect("last entry is inside the fixed region");
    }
}

#[test]
fn last_entry_one_byte_too_long_is_rejected() {
    let data = build(&graphics_specs());
    let positions = entry_positions(&data);
    let last = *positions.last().unwrap();
    let length = read_u32(&data, last);
    let mut patched = data.clone();
    write_u32(&mut patched, last, length + 1);

    match parse_err(&patched) {
        Error::FunctionEntryOutOfRange { index, entry, .. } => {
            assert_eq!(index, 4);
            assert_eq!(entry, length + 1);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn entry_claiming_the_whole_section_is_rejected() {
    let data = build(&graphics_specs());
    let list = read_u64(&data, FUNCTION_LIST_OFFSET_FIELD) as usize;
    let list_len = read_u64(&data, FUNCTION_LIST_LENGTH_FIELD) as u32;
    let positions = entry_positions(&data);
    let mut patched = data.clone();
    write_u32(&mut patched, positions[0], list_len + 1);
    write_u32(&mut patched, list, 5);

    match parse_err(&patched) {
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
fn entry_shorter_than_the_length_word_is_rejected() {
    for bad in [0u32, 1, 3] {
        let mut data = build(&[Spec::new("k", 2, fake_module(1, 16))]);
        let first = entry_positions(&data)[0];
        write_u32(&mut data, first, bad);
        match parse_err(&data) {
            Error::FunctionEntryOutOfRange {
                index: 0, entry, ..
            } => assert_eq!(entry, bad),
            other => panic!("unexpected error for {bad}: {other:?}"),
        }
    }
}

#[test]
fn count_above_the_hard_cap_is_rejected() {
    let data = build(&graphics_specs());
    let list = read_u64(&data, FUNCTION_LIST_OFFSET_FIELD) as usize;
    let mut patched = data.clone();
    write_u32(&mut patched, list, MAX_FUNCTIONS + 1);
    assert_eq!(
        parse_err(&patched),
        Error::FunctionCountTooLarge {
            count: MAX_FUNCTIONS + 1
        }
    );
}

#[test]
fn count_that_cannot_fit_the_entry_region_is_rejected() {
    let data = build(&graphics_specs());
    let list = read_u64(&data, FUNCTION_LIST_OFFSET_FIELD) as usize;
    let list_len = read_u64(&data, FUNCTION_LIST_LENGTH_FIELD);
    // One past `list_len / 4` is the first count the region check rejects.
    let too_many = (list_len / 4) as u32 + 1;
    for count in [too_many, 1000, MAX_FUNCTIONS] {
        let mut patched = data.clone();
        write_u32(&mut patched, list, count);
        match parse_err(&patched) {
            Error::FunctionCountExceedsEntryRegion {
                count: got,
                list_len: got_len,
            } => {
                assert_eq!(got, count);
                assert_eq!(got_len, list_len);
            }
            other => panic!("unexpected error for count {count}: {other:?}"),
        }
    }
}

#[test]
fn truncated_entry_region_is_rejected() {
    // One valid entry, count 2, declared region ends two bytes into the next
    // length word.
    let data = build(&[Spec::new("only", 2, fake_module(3, 16))]);
    let list = read_u64(&data, FUNCTION_LIST_OFFSET_FIELD) as usize;
    let positions = entry_positions(&data);
    let first_len = read_u32(&data, positions[0]) as u64;

    let mut patched = data.clone();
    write_u32(&mut patched, list, 2);
    write_u64(&mut patched, FUNCTION_LIST_LENGTH_FIELD, first_len + 2);

    match parse_err(&patched) {
        Error::FunctionListTruncated {
            index,
            position,
            list_end,
        } => {
            assert_eq!(index, 1);
            assert_eq!(position as usize, positions[0] + first_len as usize);
            assert_eq!(list_end as usize, list + 4 + first_len as usize + 2);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn section_and_bitcode_bounds_are_checked_with_checked_arithmetic() {
    let data = build(&compute_specs());
    for offset in [
        FUNCTION_LIST_OFFSET_FIELD,
        FUNCTION_LIST_LENGTH_FIELD,
        BITCODE_OFFSET_FIELD,
        BITCODE_LENGTH_FIELD,
    ] {
        let mut patched = data.clone();
        write_u64(&mut patched, offset, u64::MAX);
        assert!(
            matches!(parse_err(&patched), Error::SectionsOutOfRange { .. }),
            "header field at {offset:#x} must be rejected"
        );
    }

    // list points at the last two bytes: the four-byte count cannot fit.
    let mut patched = data.clone();
    write_u64(
        &mut patched,
        FUNCTION_LIST_OFFSET_FIELD,
        data.len() as u64 - 2,
    );
    assert!(matches!(
        parse_err(&patched),
        Error::SectionsOutOfRange { .. }
    ));

    // bitcode starts one byte past the end.
    let mut patched = data.clone();
    write_u64(&mut patched, BITCODE_OFFSET_FIELD, data.len() as u64 + 1);
    assert!(matches!(
        parse_err(&patched),
        Error::SectionsOutOfRange { .. }
    ));
}

#[test]
fn truncated_headers_are_rejected() {
    let data = build(&compute_specs());
    for size in [0usize, 1, 3, 4, 7, 8, 23, 0x30, 0x57] {
        assert_eq!(
            parse_err(&data[..size]),
            Error::TooShort {
                len: size,
                minimum: 0x58
            },
            "size {size}"
        );
    }
    // The full header alone points its sections past the end.
    assert!(matches!(
        parse_err(&data[..0x58]),
        Error::SectionsOutOfRange { .. }
    ));
}

#[test]
fn truncated_tail_is_rejected() {
    let data = build(&compute_specs());
    assert!(matches!(
        parse_err(&data[..data.len() - 1]),
        Error::SectionsOutOfRange { .. }
    ));
}

#[test]
fn bitcode_range_overflow_is_rejected() {
    let specs = compute_specs();
    let data = build(&specs);
    let bitcode_len = read_u64(&data, BITCODE_LENGTH_FIELD);
    let bc = read_u64(&data, BITCODE_OFFSET_FIELD);

    // MDSZ = u64::MAX
    let mut patched = data.clone();
    let mdsz = find_tag(&patched, b"MDSZ");
    write_u64(&mut patched, mdsz + 6, u64::MAX);
    match parse_err(&patched) {
        Error::BadBitcodeRange {
            index,
            name,
            size,
            section_len,
            ..
        } => {
            assert_eq!(index, 0);
            assert_eq!(name, "k_c00");
            assert_eq!(size, u64::MAX);
            assert_eq!(section_len, bitcode_len);
        }
        other => panic!("unexpected error: {other:?}"),
    }

    // OFFT third word = u64::MAX (the offset the parser reads).
    let mut patched = data.clone();
    let offt = find_tag(&patched, b"OFFT");
    write_u64(&mut patched, offt + 6 + 16, u64::MAX);
    assert!(matches!(
        parse_err(&patched),
        Error::BadBitcodeRange {
            offset: u64::MAX,
            ..
        }
    ));

    // OFFT = bitcode_len + 1
    let mut patched = data.clone();
    write_u64(&mut patched, offt + 6 + 16, bitcode_len + 1);
    assert!(matches!(parse_err(&patched), Error::BadBitcodeRange { .. }));
    assert!(bc + bitcode_len + 1 > data.len() as u64);

    // MDSZ = bitcode_len + 1 at offset 0
    let mut patched = data.clone();
    write_u64(&mut patched, mdsz + 6, bitcode_len + 1);
    assert!(matches!(parse_err(&patched), Error::BadBitcodeRange { .. }));
}

#[test]
fn missing_offt_is_rejected_with_the_decoded_name() {
    let data = build(&[Spec::new("no_offt", 2, fake_module(1, 16)).without_offt()]);
    match parse_err(&data) {
        Error::BadBitcodeRange {
            index,
            name,
            offset,
            size,
            ..
        } => {
            assert_eq!(name, "no_offt");
            assert_eq!(offset, u64::MAX);
            assert_eq!(size, 16);
            assert_eq!(index, 0);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn missing_mdsz_defaults_to_a_zero_length_module() {
    let data = build(&[Spec::new("no_size", 2, fake_module(1, 16)).without_mdsz()]);
    let lib = Metallib::parse(&data).expect("offset with a zero size is a valid empty module");
    assert_eq!(lib.functions()[0].module_size(), 0);
    assert!(lib.functions()[0].module().is_empty());
}

#[test]
fn zero_function_container_is_accepted() {
    let data = build(&[]);
    let lib = Metallib::parse(&data).expect("count 0");
    assert_eq!(lib.len(), 0);
    assert!(lib.is_empty());
    assert!(lib.into_functions().is_empty());
}

#[test]
fn module_range_at_the_end_of_the_bitcode_section_is_accepted() {
    let specs = [
        Spec::new("first", 2, fake_module(1, 16)),
        Spec::new("empty", 2, Vec::new()),
    ];
    let data = build(&specs);
    let lib = Metallib::parse(&data).unwrap();
    assert_eq!(lib.functions()[1].module_offset(), 16);
    assert_eq!(lib.functions()[1].module_size(), 0);
    assert!(lib.functions()[1].module().is_empty());
}

#[test]
fn name_follows_c_printf_rules() {
    let long = "x".repeat(300);
    let cases: Vec<(Vec<u8>, String)> = vec![
        (b"abc\0".to_vec(), "abc".to_string()),
        (b"ab\0cd".to_vec(), "ab".to_string()),
        (long.into_bytes(), "x".repeat(255)),
        (Vec::new(), String::new()),
        (b"a\xffb\0".to_vec(), "a\u{fffd}b".to_string()),
    ];
    for (payload, expected) in cases {
        let data = build(&[Spec::new("ignored", 2, fake_module(1, 8)).raw_name(payload)]);
        let lib = Metallib::parse(&data).unwrap();
        assert_eq!(lib.functions()[0].name(), expected);
    }
}

#[test]
fn duplicate_tags_take_the_last_value() {
    let data = build(&[Spec::new("first", 0, fake_module(1, 8))
        .with_extra_tag(tag(b"NAME", b"second\0"))
        .with_extra_tag(tag(b"TYPE", &[2]))]);
    let lib = Metallib::parse(&data).unwrap();
    assert_eq!(lib.functions()[0].name(), "second");
    assert_eq!(lib.functions()[0].function_type(), 2);
}

#[test]
fn type_tag_without_a_payload_is_ignored() {
    let data = build(&[Spec::new("k", 2, fake_module(1, 8))
        .without_type()
        .with_extra_tag(tag(b"TYPE", &[]))]);
    let lib = Metallib::parse(&data).unwrap();
    assert_eq!(lib.functions()[0].function_type(), 0);
    assert_eq!(lib.functions()[0].type_kind(), FunctionType::Vertex);
}

#[test]
fn hash_tag_shorter_than_32_bytes_is_ignored() {
    let short =
        build(&[Spec::new("k", 2, fake_module(1, 8)).with_extra_tag(tag(b"HASH", &[9u8; 31]))]);
    assert_eq!(
        Metallib::parse(&short).unwrap().functions()[0].hash(),
        &[0u8; HASH_BYTES]
    );

    let long =
        build(&[Spec::new("k", 2, fake_module(1, 8)).with_extra_tag(tag(b"HASH", &[7u8; 40]))]);
    assert_eq!(
        Metallib::parse(&long).unwrap().functions()[0].hash(),
        &[7u8; HASH_BYTES]
    );
}

#[test]
fn unknown_tags_and_a_missing_endt_are_tolerated() {
    let data = build(&[Spec::new("k", 2, fake_module(1, 8))
        .with_extra_tag(tag(b"ZZZZ", &[1, 2, 3]))
        .without_endt()]);
    let lib = Metallib::parse(&data).expect("unknown tags and no ENDT");
    assert_eq!(lib.len(), 1);
    assert_eq!(lib.functions()[0].module().len(), 8);
}

#[test]
fn a_truncated_tag_header_stops_the_scan() {
    // NAME then four bytes that look like a tag name but carry no length.
    let tags = vec![tag(b"NAME", b"k\0"), b"MDSZ".to_vec()];
    let data = assemble(&[entry(&tags, false)], &[], 1, None);
    match parse_err(&data) {
        Error::BadBitcodeRange { name, offset, .. } => {
            assert_eq!(name, "k");
            assert_eq!(offset, u64::MAX);
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn a_tag_payload_past_the_entry_stops_the_scan() {
    let mut oversized = tag(b"MDSZ", &[0u8; 8]);
    oversized[4..6].copy_from_slice(&100u16.to_le_bytes());
    let tags = vec![tag(b"NAME", b"n\0"), oversized];
    let data = assemble(&[entry(&tags, true)], &[], 1, None);
    assert!(matches!(parse_err(&data), Error::BadBitcodeRange { .. }));
}

#[test]
fn function_type_mapping_matches_the_mtl_fn_enum() {
    let expected = [
        FunctionType::Vertex,
        FunctionType::Fragment,
        FunctionType::Kernel,
        FunctionType::Unqualified,
        FunctionType::Visible,
        FunctionType::Extern,
        FunctionType::Intersection,
    ];
    for (raw, kind) in expected.iter().enumerate() {
        assert_eq!(FunctionType::from_raw(raw as u8), *kind);
        assert_eq!(kind.raw(), raw as u8);
    }
    assert_eq!(FunctionType::from_raw(7), FunctionType::Other(7));
    assert_eq!(FunctionType::Other(200).raw(), 200);
    assert_eq!(FunctionType::Kernel.as_str(), "kernel");
}

#[test]
fn error_messages_keep_the_c_strings() {
    let data = build(&[Spec::new("k", 2, fake_module(1, 16))]);
    let cases: Vec<(Error, &str)> = vec![
        (
            Error::TooShort {
                len: 0,
                minimum: 0x58,
            },
            "not a metallib",
        ),
        (Error::NotMetallib, "not a metallib"),
        (
            Error::UniversalWithoutAirSlice,
            "universal metallib without an AIR slice",
        ),
        (
            Error::SectionsOutOfRange {
                list: 0,
                list_len: 0,
                bitcode: 0,
                bitcode_len: 0,
                len: 0,
            },
            "metallib sections out of range",
        ),
        (
            Error::FunctionCountTooLarge { count: 1 },
            "function count 1 too large",
        ),
        (
            Error::FunctionCountExceedsEntryRegion {
                count: 2,
                list_len: 4,
            },
            "function count exceeds entry region",
        ),
        (
            Error::FunctionListTruncated {
                index: 0,
                position: 0,
                list_end: 0,
            },
            "function list truncated",
        ),
        (
            Error::FunctionEntryOutOfRange {
                index: 0,
                entry: 3,
                remaining: 8,
            },
            "function entry out of range",
        ),
        (
            Error::BadBitcodeRange {
                index: 0,
                name: "k".to_string(),
                offset: u64::MAX,
                size: 0,
                section_len: 0,
            },
            "k: bad bitcode range",
        ),
        (
            Error::WrapperOutOfRange {
                offset: 0,
                size: 0,
                len: 0,
            },
            "wrapper out of range",
        ),
        (Error::NotBitcode, "not LLVM bitcode"),
    ];
    for (error, expected) in cases {
        assert_eq!(error.to_string(), expected);
    }
    // And the real parser produces the same text for a real rejection.
    let mut bad = data.clone();
    let list = read_u64(&bad, FUNCTION_LIST_OFFSET_FIELD) as usize;
    write_u32(&mut bad, list, 500);
    assert_eq!(
        parse_err(&bad).to_string(),
        "function count exceeds entry region"
    );
}

#[test]
fn mutated_inputs_never_panic() {
    fn next(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let seeds = [build(&compute_specs()), build(&graphics_specs())];
    for _ in 0..3000 {
        let mut data = seeds[(next(&mut state) & 1) as usize].clone();
        for _ in 0..1 + (next(&mut state) % 4) {
            let at = (next(&mut state) as usize) % data.len();
            data[at] = (next(&mut state) & 0xff) as u8;
        }
        let _ = Metallib::parse(&data);
    }

    for len in 0..400usize {
        let mut data = vec![0u8; len];
        for byte in &mut data {
            *byte = (next(&mut state) & 0xff) as u8;
        }
        let _ = Metallib::parse(&data);
    }

    // Keep each recognised magic in place so the deep paths are exercised.
    for len in 0..400usize {
        let mut data = vec![0u8; len];
        for byte in &mut data {
            *byte = (next(&mut state) & 0xff) as u8;
        }
        if len >= 4 {
            let magic = if next(&mut state) & 1 == 0 {
                *b"MTLB"
            } else {
                [0xca, 0xfe, 0xba, 0xbe]
            };
            data[..4].copy_from_slice(&magic);
        }
        let _ = Metallib::parse(&data);
    }
}
