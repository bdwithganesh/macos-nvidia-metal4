//! AIR module builder: a hand-built minimal module, every constant record,
//! type-table edges, and each C rejection path.

mod common;

use common::{
    BLOCK_MODULE, IrBuilder, MODULE_FUNCTION, MODULE_GLOBALVAR, TYPE_FLOAT, TYPE_FUNCTION,
    TYPE_INTEGER, TYPE_POINTER, TYPE_VOID, metadata_strings_blob, raw_chunks, wrap_bitcode,
};
use nvmtl_airir::{Error, Metadata, Module, NO_TYPE, TypeKind, ValueKind};

/// A module with one global, one function, one constant, one body and named
/// metadata.
fn minimal_module() -> Vec<u8> {
    let mut builder = IrBuilder::new();
    builder.strtab = Some(b"f\0g\0".to_vec());
    builder.types = vec![
        (TYPE_VOID, vec![]),
        (TYPE_FLOAT, vec![]),
        (TYPE_INTEGER, vec![32]),
        (TYPE_FUNCTION, vec![0, 0]),
        (TYPE_POINTER, vec![2, 1]),
        (TYPE_FUNCTION, vec![0, 2]),
    ];
    builder.module_records = vec![
        (MODULE_GLOBALVAR, vec![0, 1, 4, 0, 0]),
        (MODULE_FUNCTION, vec![2, 1, 5, 0, 0]),
    ];
    builder.constants = vec![(1, vec![2]), (4, vec![84])];
    builder.bodies = vec![vec![(1, vec![1]), (10, vec![1])]];
    builder.metadata = vec![
        (
            1,
            b"air.version".iter().map(|byte| u64::from(*byte)).collect(),
        ),
        (3, vec![1, 0]),
        (
            4,
            b"air.version".iter().map(|byte| u64::from(*byte)).collect(),
        ),
        (10, vec![1]),
    ];
    builder.build()
}

#[test]
fn minimal_module_fields_and_helpers() {
    let module = Module::parse(&minimal_module()).expect("minimal module");
    assert_eq!(module.version, 2);
    assert_eq!(module.globals.len(), 1);
    assert_eq!(module.functions.len(), 1);
    assert_eq!(module.values.len(), 3);

    let global = &module.globals[0];
    assert_eq!(global.name, "f");
    assert_eq!(global.ty, 4);
    assert_eq!(global.value_type, 2);
    assert_eq!(global.addr_space, 1);
    assert_eq!(global.init, 0);
    assert!(!global.is_const);
    assert_eq!(module.types[4].kind, TypeKind::Ptr);
    assert_eq!(module.types[4].elem, 2);

    let function = &module.functions[0];
    assert_eq!(function.name, "g");
    assert_eq!(function.ty, 5);
    assert!(!function.is_proto);
    assert_eq!(function.value, 1);
    assert_eq!(function.nargs, 0);
    assert_eq!(function.first_arg, 3);
    assert_eq!(function.nblocks, 1);
    assert_eq!(function.insts.len(), 1);
    assert_eq!(function.values.len(), 3);
    assert_eq!(function.insts[0].op, nvmtl_airir::InstOp::Ret);
    assert_eq!(function.insts[0].ops, [2]);
    assert_eq!(function.insts[0].ty, NO_TYPE);
    assert_eq!(function.insts[0].value, NO_TYPE);

    assert_eq!(module.values[0].kind, ValueKind::Global);
    assert_eq!(module.values[1].kind, ValueKind::Function);
    assert_eq!(module.values[1].ival, 0);
    assert_eq!(module.values[2].kind, ValueKind::CInt);
    assert_eq!(module.values[2].ival, 42);

    assert_eq!(module.metadata.len(), 2);
    assert_eq!(module.metadata_string(0), Some("air.version"));
    assert_eq!(module.metadata_string(1), None);
    assert!(matches!(module.metadata[1], Metadata::Node(ref ops) if ops == &[0, -1]));
    let named = module
        .named_metadata("air.version")
        .expect("named metadata");
    assert_eq!(named.ops, [1]);
    assert!(module.function_by_value(1).is_some());
    assert!(module.function_by_value(0).is_none());

    // A wrapper image parses identically.
    let wrapped = wrap_bitcode(&minimal_module());
    assert_eq!(Module::parse(&wrapped).unwrap(), module);
}

#[test]
fn every_constant_record_is_modelled() {
    let mut builder = IrBuilder::new();
    builder.types = vec![
        (TYPE_VOID, vec![]),
        (TYPE_INTEGER, vec![32]),
        (TYPE_FLOAT, vec![]),
        (TYPE_POINTER, vec![1, 0]),
    ];
    builder.constants = vec![
        (1, vec![1]),              // SETTYPE i32
        (2, vec![]),               // NULL
        (3, vec![]),               // UNDEF
        (26, vec![]),              // POISON
        (4, vec![4]),              // INTEGER -> +2
        (5, vec![5]),              // WIDE_INTEGER -> -2
        (6, vec![0x3f80_0000]),    // FLOAT raw bits
        (7, vec![0, 1]),           // AGGREGATE
        (8, vec![65, 66]),         // STRING
        (9, vec![67]),             // CSTRING
        (22, vec![1, 2, 3]),       // DATA
        (11, vec![11, 99, 0]),     // CE_CAST: opcode, opty, opval
        (10, vec![0, 0, 1]),       // CE_BINOP
        (12, vec![2, 0, 3, 1, 4]), // CE_GEP: pointee, (ty,val)x2
        (99, vec![]),              // unknown -> AV_BAD
    ];
    let module = Module::parse(&builder.build()).expect("constants");
    assert_eq!(module.values.len(), 14);

    assert_eq!(module.values[0].kind, ValueKind::CNull);
    assert_eq!(module.values[0].ty, 1);
    assert_eq!(module.values[1].kind, ValueKind::CUndef);
    assert_eq!(module.values[2].kind, ValueKind::CUndef);
    assert_eq!(module.values[3].kind, ValueKind::CInt);
    assert_eq!(module.values[3].ival as i64, 2);
    assert_eq!(module.values[4].kind, ValueKind::CInt);
    assert_eq!(module.values[4].ival as i64, -2);
    assert_eq!(module.values[5].kind, ValueKind::CFloat);
    assert_eq!(module.values[5].ival, 0x3f80_0000);
    assert_eq!(module.values[6].kind, ValueKind::CAggregate);
    assert_eq!(module.values[6].elts, [0, 1]);
    assert_eq!(module.values[7].kind, ValueKind::CData);
    assert_eq!(module.values[7].data, [65, 66]);
    assert_eq!(module.values[8].kind, ValueKind::CData);
    assert_eq!(module.values[8].data, [67, 0], "CSTRING appends a NUL");
    assert_eq!(module.values[9].kind, ValueKind::CData);
    assert_eq!(module.values[9].data, [1, 2, 3]);
    assert_eq!(module.values[10].kind, ValueKind::CExpr);
    assert_eq!(module.values[10].sub, 1);
    assert_eq!(module.values[10].sub2, 11);
    assert_eq!(module.values[10].elts, [0]);
    assert_eq!(module.values[11].sub, 2);
    assert_eq!(module.values[11].sub2, 0);
    assert_eq!(module.values[11].elts, [0, 1]);
    assert_eq!(module.values[12].sub, 3);
    assert_eq!(module.values[12].sub2, 2);
    assert_eq!(module.values[12].elts, [3, 4]);
    assert_eq!(module.values[13].kind, ValueKind::Bad);
    assert_eq!(module.values[13].sub, 99);
}

#[test]
fn named_struct_and_opaque_types_keep_the_pending_name() {
    let mut builder = IrBuilder::new();
    builder.types = vec![
        (TYPE_VOID, vec![]),
        // STRUCT_NAME "S" then an anonymous struct: the name is not consumed.
        (19, b"S".iter().map(|byte| u64::from(*byte)).collect()),
        (18, vec![1, 0]),
        // STRUCT_NAME "T" then a named struct.
        (19, b"T".iter().map(|byte| u64::from(*byte)).collect()),
        (20, vec![1, 0]),
        // STRUCT_NAME "O" then opaque.
        (19, b"O".iter().map(|byte| u64::from(*byte)).collect()),
        (6, vec![]),
    ];
    let module = Module::parse(&builder.build()).expect("named types");
    assert_eq!(module.types[1].name, None);
    assert!(module.types[1].packed);
    assert_eq!(module.types[2].name.as_deref(), Some("T"));
    assert_eq!(module.types[3].name.as_deref(), Some("O"));
}

#[test]
fn metadata_strings_blob_is_decoded() {
    let (blob, offset) = metadata_strings_blob(&["hello", "air.arg_name"]);
    let mut builder = IrBuilder::new();
    builder.types = vec![(TYPE_VOID, vec![])];
    builder.metadata_blob = Some((2, offset, blob));
    let module = Module::parse(&builder.build()).expect("metadata strings");
    assert_eq!(module.metadata.len(), 2);
    assert_eq!(module.metadata_string(0), Some("hello"));
    assert_eq!(module.metadata_string(1), Some("air.arg_name"));
    assert_eq!(module.metadata_int(1), None);
}

#[test]
fn module_level_rejections() {
    let mut no_module = IrBuilder::new();
    no_module.include_module = false;
    assert_eq!(
        Module::parse(&no_module.build()).unwrap_err(),
        Error::NoModuleBlock
    );

    let mut no_types = IrBuilder::new();
    no_types.types.clear();
    assert_eq!(
        Module::parse(&no_types.build()).unwrap_err(),
        Error::NoTypeTable
    );

    let mut unknown_type = IrBuilder::new();
    unknown_type.types = vec![(99, vec![])];
    assert_eq!(
        Module::parse(&unknown_type.build()).unwrap_err(),
        Error::UnsupportedTypeRecord { code: 99 }
    );

    for (code, operands, expected) in [
        (TYPE_INTEGER, vec![], Error::ShortIntegerType),
        (TYPE_POINTER, vec![], Error::ShortPointerType),
        (11, vec![1], Error::ShortArrayVectorType { code: 11 }),
        (TYPE_FUNCTION, vec![0], Error::ShortFunctionType),
    ] {
        let mut builder = IrBuilder::new();
        builder.types = vec![(code, operands)];
        assert_eq!(Module::parse(&builder.build()).unwrap_err(), expected);
    }

    let mut short_version = IrBuilder::new();
    short_version.version = Some(vec![]);
    short_version.types = vec![(TYPE_VOID, vec![])];
    assert_eq!(
        Module::parse(&short_version.build()).unwrap_err(),
        Error::ShortModuleVersion
    );

    let mut short_record = IrBuilder::new();
    short_record.types = vec![(TYPE_VOID, vec![])];
    short_record.module_records = vec![(MODULE_FUNCTION, vec![0, 1, 2, 3])];
    assert_eq!(
        Module::parse(&short_record.build()).unwrap_err(),
        Error::ShortModuleRecord
    );

    let mut old = IrBuilder::new();
    old.version = Some(vec![1]);
    old.types = vec![(TYPE_VOID, vec![])];
    old.module_records = vec![(MODULE_FUNCTION, vec![0, 1, 2, 0, 0])];
    assert_eq!(Module::parse(&old.build()).unwrap_err(), Error::OldBitcode);

    let mut no_strings = IrBuilder::new();
    no_strings.strtab = None;
    no_strings.types = vec![(TYPE_VOID, vec![])];
    no_strings.module_records = vec![(MODULE_FUNCTION, vec![0, 1, 2, 0, 0])];
    assert_eq!(
        Module::parse(&no_strings.build()).unwrap_err(),
        Error::OldBitcode
    );

    let mut extra_body = IrBuilder::new();
    extra_body.types = vec![(TYPE_VOID, vec![])];
    extra_body.bodies = vec![vec![]];
    assert_eq!(
        Module::parse(&extra_body.build()).unwrap_err(),
        Error::MoreBodiesThanFunctions
    );
}

/// A builder with one function of type index 1 (`void ()`) and the given body.
fn function_module(body: Vec<(u32, Vec<u64>)>) -> Vec<u8> {
    let mut builder = IrBuilder::new();
    builder.types = vec![(TYPE_VOID, vec![]), (TYPE_FUNCTION, vec![0, 0])];
    builder.module_records = vec![(MODULE_FUNCTION, vec![0, 0, 1, 0, 0])];
    builder.bodies = vec![body];
    builder.build()
}

#[test]
fn function_guard_rejections() {
    // A pointer type whose pointee is out of range: the module keeps the
    // pointee as the function type, and the body guard rejects it.
    let out_of_range = {
        let mut builder = IrBuilder::new();
        builder.types = vec![(TYPE_VOID, vec![]), (TYPE_POINTER, vec![99, 0])];
        builder.module_records = vec![(MODULE_FUNCTION, vec![0, 0, 1, 0, 0])];
        builder.bodies = vec![vec![]];
        builder.build()
    };
    assert_eq!(
        Module::parse(&out_of_range).unwrap_err(),
        Error::FunctionTypeOutOfRange { ty: 99, ntypes: 2 }
    );

    let not_function = {
        let mut builder = IrBuilder::new();
        builder.types = vec![(TYPE_VOID, vec![])];
        builder.module_records = vec![(MODULE_FUNCTION, vec![0, 0, 0, 0, 0])];
        builder.bodies = vec![vec![]];
        builder.build()
    };
    assert_eq!(
        Module::parse(&not_function).unwrap_err(),
        Error::FunctionTypeNotFunction { ty: 0 }
    );

    let mut parameters = vec![0u64, 0u64];
    parameters.resize(2 + 1025, 0);
    let mut too_many = IrBuilder::new();
    too_many.types = vec![(TYPE_VOID, vec![]), (TYPE_FUNCTION, parameters)];
    too_many.module_records = vec![(MODULE_FUNCTION, vec![0, 0, 1, 0, 0])];
    too_many.bodies = vec![vec![]];
    assert_eq!(
        Module::parse(&too_many.build()).unwrap_err(),
        Error::FunctionTooManyParameters {
            count: 1025,
            limit: 1024
        }
    );
}

#[test]
fn instruction_rejections() {
    let unsupported = function_module(vec![(13, vec![])]);
    assert!(matches!(
        Module::parse(&unsupported).unwrap_err(),
        Error::UnsupportedInstructionRecord { code: 13, .. }
    ));

    let truncated = function_module(vec![(2, vec![0])]);
    assert!(matches!(
        Module::parse(&truncated).unwrap_err(),
        Error::TruncatedInstructionRecord { code: 2, .. }
    ));

    let short = function_module(vec![(20, vec![0, 0, 0])]);
    assert!(matches!(
        Module::parse(&short).unwrap_err(),
        Error::ShortInstructionRecord {
            code: 20,
            min_ops: 4,
            nops: 3,
            ..
        }
    ));

    let gep = function_module(vec![(43, vec![0, 0])]);
    assert!(matches!(
        Module::parse(&gep).unwrap_err(),
        Error::GepWithoutIndices { .. }
    ));

    let switch = function_module(vec![(12, vec![0])]);
    assert!(matches!(
        Module::parse(&switch).unwrap_err(),
        Error::SwitchTooFewOperands { nops: 1, .. }
    ));

    // CAST: forward value 0 with explicit type 0, result type 99.
    let cast = function_module(vec![(3, vec![0, 0, 99, 0])]);
    assert_eq!(
        Module::parse(&cast).unwrap_err(),
        Error::TypeIndexOutOfRange {
            index: 99,
            ntypes: 3
        }
    );

    // Relative id 0x8000_0001 from inst_num 1 wraps to 0x8000_0000.
    let huge = function_module(vec![(2, vec![0x8000_0001, 0])]);
    assert!(matches!(
        Module::parse(&huge).unwrap_err(),
        Error::ValueIndexTooLarge {
            id: 0x8000_0000,
            ..
        }
    ));
}

#[test]
fn struct_member_index_is_checked() {
    let mut builder = IrBuilder::new();
    builder.types = vec![
        (TYPE_VOID, vec![]),
        (TYPE_INTEGER, vec![32]),
        (18, vec![0, 1, 1]), // anonymous struct {i32, i32}
    ];
    builder.module_records = vec![(MODULE_FUNCTION, vec![0, 0, 3, 0, 0])];
    builder.bodies = vec![vec![(26, vec![0, 2, 5])]];
    // Function type is index 3, so append it after the struct.
    builder.types.push((TYPE_FUNCTION, vec![0, 0]));
    assert_eq!(
        Module::parse(&builder.build()).unwrap_err(),
        Error::StructMemberOutOfRange {
            ty: 2,
            member: 5,
            count: 2
        }
    );
}

#[test]
fn metadata_rejections() {
    let mut short = IrBuilder::new();
    short.types = vec![(TYPE_VOID, vec![])];
    short.metadata = vec![(35, vec![1])];
    assert_eq!(
        Module::parse(&short.build()).unwrap_err(),
        Error::ShortMetadataStrings
    );

    let mut bad_offset = IrBuilder::new();
    bad_offset.types = vec![(TYPE_VOID, vec![])];
    bad_offset.metadata_blob = Some((1, 63, b"abc".to_vec()));
    assert!(matches!(
        Module::parse(&bad_offset.build()).unwrap_err(),
        Error::BadMetadataStrings { offset: 63, .. }
    ));

    let mut out_of_range = IrBuilder::new();
    out_of_range.types = vec![(TYPE_VOID, vec![])];
    out_of_range.metadata_blob = Some((1, 1, vec![0xff]));
    assert!(matches!(
        Module::parse(&out_of_range.build()).unwrap_err(),
        Error::MetadataStringLengthOutOfRange { .. }
    ));

    let mut overflow = IrBuilder::new();
    overflow.types = vec![(TYPE_VOID, vec![])];
    overflow.metadata_blob = Some((1, 12, raw_chunks(0x3f, 13)));
    assert_eq!(
        Module::parse(&overflow.build()).unwrap_err(),
        Error::MetadataStringLengthOverflow
    );

    let mut string_range = IrBuilder::new();
    string_range.types = vec![(TYPE_VOID, vec![])];
    let mut blob = raw_chunks(10, 1);
    blob.extend_from_slice(b"ab");
    string_range.metadata_blob = Some((1, 4, blob));
    assert!(matches!(
        Module::parse(&string_range.build()).unwrap_err(),
        Error::MetadataStringOutOfRange { len: 10, .. }
    ));

    let mut short_value = IrBuilder::new();
    short_value.types = vec![(TYPE_VOID, vec![])];
    short_value.metadata = vec![(2, vec![1])];
    assert_eq!(
        Module::parse(&short_value.build()).unwrap_err(),
        Error::ShortMetadataValue
    );
}

/// A function exercising the instruction forms the real fixtures do not.
fn synthetic_all_ops() -> Vec<u8> {
    // Function `void ()` at type 2, i32 at 1, pointer-to-i32 at 3.
    let mut builder = IrBuilder::new();
    builder.types = vec![
        (TYPE_VOID, vec![]),
        (TYPE_INTEGER, vec![32]),
        (TYPE_FUNCTION, vec![0, 0]),
        (TYPE_POINTER, vec![1, 0]),
    ];
    builder.module_records = vec![(MODULE_FUNCTION, vec![0, 0, 2, 0, 0])];
    builder.constants = vec![(1, vec![1]), (4, vec![2])]; // i32 1
    builder.bodies = vec![vec![
        (1, vec![1]),              // DECLAREBLOCKS 1
        (58, vec![1]),             // FREEZE value 1
        (56, vec![1, 7]),          // UNOP sub 7 on the freeze result
        (12, vec![1, 1, 0, 0, 1]), // SWITCH i32 %3 -> default 0, [0 -> 1]
        (15, vec![]),              // UNREACHABLE
        // ATOMICRMW: forward value 4 as ptr, then i32, operation 0.
        (59, vec![0, 3, 0, 1, 0]),
        // CMPXCHG: forward value 5 as ptr, cmp i32, new i32.
        (46, vec![0, 3, 0, 1, 0]),
        (36, vec![0]),       // FENCE
        (34, vec![0, 0, 6]), // CALL void() with callee value 0
    ]];
    builder.build()
}

#[test]
fn remaining_instruction_forms_are_modelled() {
    let module = Module::parse(&synthetic_all_ops()).expect("remaining instructions");
    let function = &module.functions[0];
    let ops: Vec<_> = function.insts.iter().map(|inst| inst.op).collect();
    assert_eq!(
        ops,
        [
            nvmtl_airir::InstOp::Freeze,
            nvmtl_airir::InstOp::UnOp,
            nvmtl_airir::InstOp::Switch,
            nvmtl_airir::InstOp::Unreachable,
            nvmtl_airir::InstOp::AtomicRmw,
            nvmtl_airir::InstOp::CmpXchg,
            nvmtl_airir::InstOp::Fence,
            nvmtl_airir::InstOp::Call,
        ]
    );
    assert_eq!(function.insts[0].value, 2);
    assert_eq!(function.insts[1].value, 3);
    assert_eq!(function.insts[2].ops, [3, 0]);
    assert_eq!(function.insts[2].blocks, [0, 1]);
    assert_eq!(function.insts[3].bb, 1);
    assert_eq!(function.insts[4].value, 4);
    assert_eq!(function.insts[5].value, 5);
    assert_eq!(function.insts[6].value, NO_TYPE);
    assert_eq!(function.insts[7].ops, [0]);
    assert_eq!(function.insts[7].callee_type, 2);
    assert_eq!(function.values.len(), 6);
}

#[test]
fn truncated_prefixes_of_a_hand_built_module_are_rejected() {
    let data = minimal_module();
    for length in 0..data.len() {
        let result = Module::parse(&data[..length]);
        if length + 4 <= data.len() {
            assert!(result.is_err(), "prefix {length} of {} parsed", data.len());
        } else {
            // The last word is END_BLOCK plus 32-bit padding; dropping it may
            // leave a complete block tree, exactly as the C top-level loop
            // tolerates a short tail.
            let _ = result;
        }
    }
    Module::parse(&data).expect("full module");
}

#[test]
fn the_hand_built_module_block_id_is_the_c_one() {
    let data = minimal_module();
    let root = nvmtl_airir::parse_bitstream(&data).expect("tree");
    assert!(root.find(BLOCK_MODULE).is_some());
}
