//! Hand-built bitstreams: one per abbreviation form, BLOCKINFO inheritance,
//! exact limits, and malformed framing.

mod common;

use common::{
    AbbrevSpec, BC_MAGIC, BLOCK_BLOCKINFO, BLOCK_MODULE, BitWriter, bitcode, enter_block,
    wrap_bitcode, write_abbrev, write_abbrev_code, write_blob_operand, write_record,
};
use nvmtl_airir::{Error, bitstream::parse};

fn cause(error: &Error) -> &Error {
    error.cause().unwrap_or(error)
}

#[test]
fn every_abbreviation_form_expands() {
    let data = bitcode(|writer| {
        // Six abbreviations need codes 4..=9, so the block is four bits wide.
        enter_block(writer, 2, BLOCK_MODULE, 4, |writer| {
            write_abbrev(
                writer,
                4,
                &[AbbrevSpec::Literal(100), AbbrevSpec::Literal(7)],
            );
            write_abbrev(writer, 4, &[AbbrevSpec::Literal(101), AbbrevSpec::Fixed(8)]);
            write_abbrev(writer, 4, &[AbbrevSpec::Literal(102), AbbrevSpec::Vbr(6)]);
            write_abbrev(
                writer,
                4,
                &[
                    AbbrevSpec::Literal(103),
                    AbbrevSpec::Array,
                    AbbrevSpec::Fixed(8),
                ],
            );
            write_abbrev(writer, 4, &[AbbrevSpec::Literal(104), AbbrevSpec::Char6]);
            write_abbrev(writer, 4, &[AbbrevSpec::Literal(105), AbbrevSpec::Blob]);

            write_abbrev_code(writer, 0, 4);

            write_abbrev_code(writer, 1, 4);
            writer.write_bits(0xab, 8);

            write_abbrev_code(writer, 2, 4);
            writer.write_vbr(300, 6);

            write_abbrev_code(writer, 3, 4);
            writer.write_vbr(3, 6);
            writer.write_bits(1, 8);
            writer.write_bits(2, 8);
            writer.write_bits(3, 8);

            write_abbrev_code(writer, 4, 4);
            writer.write_bits(51, 6); // char6 51 = 'Z'

            write_abbrev_code(writer, 5, 4);
            write_blob_operand(writer, b"hello");
        });
    });

    let root = parse(&data).expect("all abbreviation forms");
    let module = root.find(BLOCK_MODULE).expect("module block");
    assert_eq!(module.records.len(), 6);

    assert_eq!(module.records[0].code, 100);
    assert_eq!(module.records[0].operands, [7]);

    assert_eq!(module.records[1].code, 101);
    assert_eq!(module.records[1].operands, [0xab]);

    assert_eq!(module.records[2].code, 102);
    assert_eq!(module.records[2].operands, [300]);

    assert_eq!(module.records[3].code, 103);
    assert_eq!(module.records[3].operands, [1, 2, 3]);

    assert_eq!(module.records[4].code, 104);
    assert_eq!(module.records[4].operands, [u64::from(b'Z')]);

    assert_eq!(module.records[5].code, 105);
    assert!(module.records[5].operands.is_empty());
    assert_eq!(module.records[5].blob, Some(&b"hello"[..]));
}

#[test]
fn blockinfo_abbreviations_are_inherited() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_BLOCKINFO, 2, |writer| {
            write_record(writer, 2, 1, &[u64::from(BLOCK_MODULE)]); // SETBID
            write_abbrev(writer, 2, &[AbbrevSpec::Literal(200), AbbrevSpec::Vbr(8)]);
        });
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(201), AbbrevSpec::Fixed(5)]);
            // code 4 selects the inherited abbreviation, code 5 the local one.
            write_abbrev_code(writer, 0, 3);
            writer.write_vbr(500, 8);
            write_abbrev_code(writer, 1, 3);
            writer.write_bits(9, 5);
        });
    });

    let root = parse(&data).expect("blockinfo abbreviations");
    let module = root.find(BLOCK_MODULE).expect("module block");
    assert_eq!(module.records[0].code, 200);
    assert_eq!(module.records[0].operands, [500]);
    assert_eq!(module.records[1].code, 201);
    assert_eq!(module.records[1].operands, [9]);
}

#[test]
fn local_abbreviation_index_follows_the_inherited_table() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_BLOCKINFO, 2, |writer| {
            write_record(writer, 2, 1, &[u64::from(BLOCK_MODULE)]);
            // Two inherited abbreviations.
            write_abbrev(writer, 2, &[AbbrevSpec::Literal(1)]);
            write_abbrev(writer, 2, &[AbbrevSpec::Literal(2)]);
        });
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(3)]);
            write_abbrev_code(writer, 2, 3); // third slot = local 0
        });
    });
    let root = parse(&data).expect("mixed table");
    assert_eq!(root.blocks[1].records[0].code, 3);
}

#[test]
fn vbr_overflow_is_rejected() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(1), AbbrevSpec::Vbr(2)]);
            write_abbrev_code(writer, 0, 3);
            for _ in 0..64 {
                writer.write_bits(3, 2); // continuation bit always set
            }
        });
    });
    let error = parse(&data).unwrap_err();
    assert!(
        matches!(cause(&error), Error::VbrOverflow { width: 2 }),
        "{error:?}"
    );
    assert!(matches!(error, Error::MalformedBlock { block: 8, .. }));
}

#[test]
fn vbr_width_one_terminates_but_cannot_overflow_forever() {
    let good = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(1), AbbrevSpec::Vbr(1)]);
            write_abbrev_code(writer, 0, 3);
            writer.write_bits(0, 1);
        });
    });
    let root = parse(&good).expect("VBR width 1 with a terminating chunk");
    assert_eq!(root.find(BLOCK_MODULE).unwrap().records[0].operands, [0]);

    let bad = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(1), AbbrevSpec::Vbr(1)]);
            write_abbrev_code(writer, 0, 3);
            for _ in 0..64 {
                writer.write_bits(1, 1);
            }
        });
    });
    let error = parse(&bad).unwrap_err();
    assert!(
        matches!(cause(&error), Error::VbrOverflow { width: 1 }),
        "{error:?}"
    );
}

#[test]
fn oversized_abbreviation_widths_are_typed() {
    let fixed = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(1), AbbrevSpec::Fixed(65)]);
            write_abbrev_code(writer, 0, 3);
        });
    });
    let error = parse(&fixed).unwrap_err();
    assert!(
        matches!(cause(&error), Error::AbbrevFixedWidth { width: 65 }),
        "{error:?}"
    );

    let vbr = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(1), AbbrevSpec::Vbr(33)]);
            write_abbrev_code(writer, 0, 3);
        });
    });
    let error = parse(&vbr).unwrap_err();
    assert!(
        matches!(cause(&error), Error::InvalidVbrWidth { width: 33 }),
        "{error:?}"
    );
}

#[test]
fn block_nesting_stops_at_32() {
    fn nest(writer: &mut BitWriter, levels: u32) {
        enter_block(writer, 2, BLOCK_MODULE, 2, |writer| {
            if levels > 0 {
                nest(writer, levels - 1);
            }
        });
    }

    let accepted = bitcode(|writer| nest(writer, 32));
    parse(&accepted).expect("depth 32 is accepted");

    let rejected = bitcode(|writer| nest(writer, 33));
    let error = parse(&rejected).unwrap_err();
    assert!(
        matches!(cause(&error), Error::BlockNestingTooDeep { depth: 33 }),
        "{error:?}"
    );
}

#[test]
fn unexpected_top_level_code_is_rejected() {
    let mut writer = BitWriter::new();
    writer.write_bytes(&BC_MAGIC);
    writer.write_bits(2, 2); // DEFINE_ABBREV is not allowed at top level
    writer.write_bits(0, 30);
    let data = writer.finish();
    assert!(matches!(
        parse(&data),
        Err(Error::UnexpectedTopLevelCode { code: 2, .. })
    ));
}

#[test]
fn invalid_abbreviation_opcode_is_rejected() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 2, |writer| {
            writer.write_bits(2, 2); // DEFINE_ABBREV
            writer.write_vbr(1, 5);
            writer.write_bits(0, 1); // not a literal
            writer.write_bits(0, 3); // encoding 0 is invalid
        });
    });
    let error = parse(&data).unwrap_err();
    assert!(
        matches!(cause(&error), Error::InvalidAbbrevOpcode { code: 0 }),
        "{error:?}"
    );
}

#[test]
fn array_without_an_element_is_rejected() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(1), AbbrevSpec::Array]);
            write_abbrev_code(writer, 0, 3);
        });
    });
    let error = parse(&data).unwrap_err();
    assert!(
        matches!(cause(&error), Error::ArrayWithoutElement),
        "{error:?}"
    );
}

#[test]
fn abbreviation_index_out_of_range_is_rejected() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev_code(writer, 0, 3);
        });
    });
    let error = parse(&data).unwrap_err();
    assert!(
        matches!(
            cause(&error),
            Error::AbbrevIndexOutOfRange {
                index: 0,
                block: 8,
                inherited: 0,
                local: 0
            }
        ),
        "{error:?}"
    );
}

#[test]
fn blockinfo_define_without_setbid_is_rejected() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_BLOCKINFO, 2, |writer| {
            write_abbrev(writer, 2, &[AbbrevSpec::Literal(1)]);
        });
    });
    let error = parse(&data).unwrap_err();
    assert!(
        matches!(cause(&error), Error::BlockInfoSetBidMissing),
        "{error:?}"
    );
}

#[test]
fn blob_out_of_range_is_rejected() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(1), AbbrevSpec::Blob]);
            write_abbrev_code(writer, 0, 3);
            writer.write_vbr(100, 6); // 100 bytes do not fit the block
        });
    });
    let error = parse(&data).unwrap_err();
    assert!(
        matches!(cause(&error), Error::BlobOutOfRange { length: 100, .. }),
        "{error:?}"
    );
}

#[test]
fn record_operand_count_limit_is_enforced() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 2, |writer| {
            writer.write_bits(3, 2); // UNABBREV_RECORD
            writer.write_vbr(1, 6);
            writer.write_vbr((1 << 20) + 1, 6);
        });
    });
    let error = parse(&data).unwrap_err();
    assert!(
        matches!(
            cause(&error),
            Error::RecordOperandCount {
                count,
                limit: 1_048_576
            } if *count == (1 << 20) + 1
        ),
        "{error:?}"
    );
}

#[test]
fn blockinfo_table_limit_is_typed() {
    // One SETBID + DEFINE_ABBREV pair per block id; the 4097th id exceeds
    // `MAX_BLOCKINFO_ENTRIES` and must be a rejection, not a push panic.
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_BLOCKINFO, 2, |writer| {
            for id in 0..=nvmtl_airir::format::MAX_BLOCKINFO_ENTRIES {
                write_record(writer, 2, 1, &[id as u64]); // SETBID
                write_abbrev(writer, 2, &[AbbrevSpec::Literal(1)]);
            }
        });
    });
    let error = parse(&data).unwrap_err();
    assert!(
        matches!(
            cause(&error),
            Error::BlockInfoTableFull {
                limit: nvmtl_airir::format::MAX_BLOCKINFO_ENTRIES
            }
        ),
        "{error:?}"
    );
}

#[test]
fn truncated_wrapper_prefixes_are_not_bitcode() {
    let mut wrapper = [0u8; nvmtl_airir::format::WRAPPER_HEADER_LEN];
    wrapper[..4].copy_from_slice(&[0xde, 0xc0, 0x17, 0x0b]);
    for length in 0..wrapper.len() {
        // Below the 20-byte header the wrapper branch is skipped; the prefix is
        // rejected as not-bitcode instead of being read as a wrapper.
        assert_eq!(parse(&wrapper[..length]).unwrap_err(), Error::NotBitcode);
    }
}

#[test]
fn bitcode_magic_and_wrapper_are_checked() {
    assert_eq!(parse(b"").unwrap_err(), Error::NotBitcode);
    assert_eq!(parse(b"BC\xc0\xde").unwrap().blocks.len(), 0);

    let mut wrapper = [0u8; 20];
    wrapper[..4].copy_from_slice(&[0xde, 0xc0, 0x17, 0x0b]);
    wrapper[8..12].copy_from_slice(&20u32.to_le_bytes());
    wrapper[12..16].copy_from_slice(&100u32.to_le_bytes());
    assert_eq!(
        parse(&wrapper).unwrap_err(),
        Error::WrapperOutOfRange {
            offset: 20,
            size: 100,
            len: 20
        }
    );

    let raw = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 2, |writer| {
            write_record(writer, 2, 1, &[2]);
        });
    });
    let wrapped = wrap_bitcode(&raw);
    assert_eq!(parse(&wrapped).unwrap(), parse(&raw).unwrap());
}

#[test]
fn truncated_hand_built_streams_never_panic() {
    let data = bitcode(|writer| {
        enter_block(writer, 2, BLOCK_MODULE, 3, |writer| {
            write_abbrev(writer, 3, &[AbbrevSpec::Literal(1), AbbrevSpec::Blob]);
            write_abbrev_code(writer, 0, 3);
            write_blob_operand(writer, b"payload");
        });
    });
    for length in 0..data.len() {
        let result = parse(&data[..length]);
        if let Ok(root) = result {
            // The four magic bytes alone (or with up to three padding bytes)
            // form a valid empty stream; dropping the final word may also leave
            // a complete tree because the top level ignores a short tail.
            assert!(
                length <= 8 || length + 4 >= data.len(),
                "prefix {length} of {} parsed",
                data.len()
            );
            assert!(root.blocks.len() <= 1);
        }
    }
    parse(&data).expect("full stream");
}
