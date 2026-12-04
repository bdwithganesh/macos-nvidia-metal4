# PORT — nvmtl-airir

Rust port of Apple AIR reading as `NVMTLDriver` does it:

* the LLVM bitstream container reader (`NVMTLDriver/air/bitstream.c`,
  `bitstream.h`);
* the AIR module builder (`NVMTLDriver/air/airir.c`, `airir.h`).

This closes the two dependencies that `docs/PORT-nvmtl-air.md` deferred.

* Crate: `crates/nvmtl-airir`
* Sources (read-only): `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVMTLDriver\air\`
* Status: host-tested on Windows (x86_64-pc-windows-msvc, Rust 1.100.0);
  `cargo test -p nvmtl-airir` passes 34 tests. No GPU, Metal runtime, `nakc`
  or hardware path is involved.

## 1. Sources read

| File | Lines | Read | Ported | Notes |
|---|---:|---|---:|---|
| `air/bitstream.c` | 306 | full | 306 | every reader primitive and bound |
| `air/bitstream.h` | 45 | full | 45 | block/record tree, block ids |
| `air/airir.c` | 827 | full | 827 | types, values, functions, metadata |
| `air/airir.h` | 117 | full | 117 | `air_type`, `air_inst`, `air_function`, `air_module` |
| `NVMTLCompiler.m` | 1546 | targeted | 0 | only the `air_read` call sites: 1243–1253, 1275–1282 |

`NVMTLCompiler.m` is the only consumer. It calls `air_read` to validate cached
`.air` modules and compares `m.functions[j].name` with the wanted linked
function. `air_named`, `air_md_int`, `air_md_string` and
`air_function_by_value` are compiled but not called by the shipped driver; they
are ported because they are part of the C API.

## 2. Source map

### Bitstream container (`bitstream.c`, `bitstream.h`)

| C | Rust |
|---|---|
| `rd`, `fixed`, `vbr`, `align32` (6–31) | `bitstream::Reader::{read_fixed, read_vbr, align32}` |
| `abbrev_op`/`abbrev`/`abbrev_list` (33–36) | `AbbrevOp`, `Abbrev`, `Vec<Abbrev>` |
| `info_entry`/`blockinfo` (38–40) | `BlockInfo` |
| `info_for` (42–52) | `BlockInfo::{get, get_or_create}` |
| `push_abbrev` (54–65) | `push_abbrev` |
| `read_abbrev` (67–89) | `Reader::read_abbrev` |
| `scalar` (91–102) | `Reader::read_scalar` |
| `u64vec`/`u64push` (104–115) | `Record::operands`, `push_operand` |
| `read_record` (117–164) | `Reader::read_record` |
| `add_order` (166–173) | `push_order`, `Order::{Record, Block}` |
| `read_block` (175–238) | `read_block` |
| `bc_parse` (240–292) | `unwrap_bitcode` + `parse` |
| `bc_free` (294–301) | `Drop` on `Vec`/`String`; no function |
| `bc_find` (303–306) | `Root::find`, `Block::find` |

### AIR IR (`airir.c`, `airir.h`)

| C | Rust |
|---|---|
| record-code `enum` (7–24) | `format` constants |
| `FAIL` (26) | `Error` + `Result` |
| `dupn`, `ops_str` (28–40) | `bytes_to_string`, `string_from_operands` |
| `add_type` (42–49) | `push_type`, `add_type` |
| `air_type_ptr/vec/int` (51–77) | `add_type_ptr`, `add_type_vec`, `add_type_int` |
| `read_types` (79–134) | `read_types` |
| `push_value`, `sext_vbr` (136–145) | `Vec<Value>`, `sext_vbr` |
| `read_constants` (148–213) | `read_constants` |
| `fnrd`, `op`, `ensure_value`, `fnstate`, `get_vt`, `get_v`, `value_type`, `new_inst`, `set_ops` (216–281) | `FnReader`, `ensure_value`, `Inst::new`, `Vec` operands |
| `gep_result` (283–306) | `gep_result` |
| `read_function` (308–611) | `read_function` |
| `add_md` (614–621) | `push_metadata` |
| `read_metadata` (623–690) | `read_metadata`, `read_metadata_strings`, `BlobBits` |
| `air_read` (692–782) | `Module::parse` |
| `air_free` (784–803) | `Drop`; no function |
| `air_named` (805–808) | `Module::named_metadata` |
| `air_function_by_value` (810–813) | `Module::function_by_value` |
| `air_md_string` (815–817) | `Module::metadata_string` |
| `air_md_int` (819–827) | `Module::metadata_int` |
| `air_type` (h:14–23) | `ir::Type` |
| `air_value` (h:52–60) | `ir::Value` |
| `air_inst` (h:38–50) | `ir::Inst` |
| `air_function` (h:62–74) | `ir::Function` |
| `air_global` (h:76–81) | `ir::Global` |
| `air_md` (h:84–91) | `ir::Metadata` |
| `air_named_md` (h:93) | `ir::NamedMetadata` |
| `air_module` (h:95–109) | `ir::Module` |

## 3. Constants and their sources

Every number below is read from the C enum or from the LLVM public header the C
comments cite. "C line" is the line in `airir.c` unless prefixed with `B`
(`bitstream.c`), `H` (`bitstream.h`), or `A` (`airir.c`). The LLVM name is the
enumerator in `llvm/Bitcode/LLVMBitCodes.h` or
`llvm/Bitstream/BitCodeEnums.h`; the Rust constant keeps the C spelling.

### Framing (`B:33-35`, `B:120`, `B:183-217`)

| Rust | Value | C line | LLVM enum |
|---|---:|---|---|
| `END_BLOCK` | 0 | B:183 | `END_BLOCK` |
| `ENTER_SUBBLOCK` | 1 | B:189 | `ENTER_SUBBLOCK` |
| `DEFINE_ABBREV` | 2 | B:206 | `DEFINE_ABBREV` |
| `UNABBREV_RECORD` | 3 | B:120 | `UNABBREV_RECORD` |
| `FIRST_ABBREV_CODE` | 4 | B:217 | first abbreviation-defined id |

### Wrapper and magic (`B:244-256`)

| Rust | Value | C line |
|---|---|---|
| `BITCODE_MAGIC` | `42 43 c0 de` (`BC\xc0\xde`) | B:253 |
| `BITCODE_WRAPPER_MAGIC` | `de c0 17 0b` | B:244 |
| `WRAPPER_HEADER_LEN` | 20 | B:244 |
| `WRAPPER_OFFSET_FIELD` | 8 | B:245-246 |
| `WRAPPER_SIZE_FIELD` | 12 | B:247-248 |

### Block ids (`H:37-44`, LLVM `BlockIDs`)

| Rust | Value | C line | LLVM enum |
|---|---:|---|---|
| `BLOCK_BLOCKINFO` | 0 | H:38 | `BLOCKINFO_BLOCK_ID` |
| `BLOCK_MODULE` | 8 | H:38 | `MODULE_BLOCK_ID` |
| `BLOCK_PARAMATTR` | 9 | H:38 | `PARAMATTR_BLOCK_ID` |
| `BLOCK_PARAMATTR_GROUP` | 10 | H:38 | `PARAMATTR_GROUP_BLOCK_ID` |
| `BLOCK_CONSTANTS` | 11 | H:39 | `CONSTANTS_BLOCK_ID` |
| `BLOCK_FUNCTION` | 12 | H:39 | `FUNCTION_BLOCK_ID` |
| `BLOCK_IDENTIFICATION` | 13 | H:39 | `IDENTIFICATION_BLOCK_ID` |
| `BLOCK_VALUE_SYMTAB` | 14 | H:39 | `VALUE_SYMTAB_BLOCK_ID` |
| `BLOCK_METADATA` | 15 | H:40 | `METADATA_BLOCK_ID` |
| `BLOCK_METADATA_ATTACHMENT` | 16 | H:40 | `METADATA_ATTACHMENT_ID` |
| `BLOCK_TYPE` | 17 | H:40 | `TYPE_BLOCK_ID_NEW` |
| `BLOCK_USELIST` | 18 | H:41 | `USELIST_BLOCK_ID` |
| `BLOCK_MODULE_STRTAB` | 19 | H:41 | `MODULE_STRTAB_BLOCK_ID` |
| `BLOCK_GLOBALVAL_SUMMARY` | 20 | H:41 | `GLOBALVAL_SUMMARY_BLOCK_ID` |
| `BLOCK_OPERAND_BUNDLE_TAGS` | 21 | H:41 | `OPERAND_BUNDLE_TAGS_BLOCK_ID` |
| `BLOCK_METADATA_KIND` | 22 | H:42 | `METADATA_KIND_BLOCK_ID` |
| `BLOCK_STRTAB` | 23 | H:42 | `STRTAB_BLOCK_ID` |
| `BLOCK_FULL_LTO_GLOBALVAL_SUMMARY` | 24 | H:42 | `FULL_LTO_GLOBALVAL_SUMMARY_BLOCK_ID` |
| `BLOCK_SYMTAB` | 25 | H:42 | `SYMTAB_BLOCK_ID` |
| `BLOCK_SYNC_SCOPE_NAMES` | 26 | H:43 | `SYNC_SCOPE_NAMES_BLOCK_ID` |

### Module records (`A:7-8`, LLVM `ModuleCodes`)

| Rust | Value | C line | LLVM enum |
|---|---:|---|---|
| `MODULE_VERSION` | 1 | A:8 | `MODULE_CODE_VERSION` |
| `MODULE_GLOBALVAR` | 7 | A:8 | `MODULE_CODE_GLOBALVAR` |
| `MODULE_FUNCTION` | 8 | A:8 | `MODULE_CODE_FUNCTION` |

### Type records (`A:9-12`, LLVM `TypeCodes`)

| Rust | Value | C line | LLVM enum |
|---|---:|---|---|
| `TYPE_NUMENTRY` | 1 | A:9 | `TYPE_CODE_NUMENTRY` |
| `TYPE_VOID` | 2 | A:9 | `TYPE_CODE_VOID` |
| `TYPE_FLOAT` | 3 | A:9 | `TYPE_CODE_FLOAT` |
| `TYPE_DOUBLE` | 4 | A:9 | `TYPE_CODE_DOUBLE` |
| `TYPE_LABEL` | 5 | A:9 | `TYPE_CODE_LABEL` |
| `TYPE_OPAQUE` | 6 | A:9 | `TYPE_CODE_OPAQUE` |
| `TYPE_INTEGER` | 7 | A:10 | `TYPE_CODE_INTEGER` |
| `TYPE_POINTER` | 8 | A:10 | `TYPE_CODE_POINTER` |
| `TYPE_HALF` | 10 | A:10 | `TYPE_CODE_HALF` |
| `TYPE_ARRAY` | 11 | A:10 | `TYPE_CODE_ARRAY` |
| `TYPE_VECTOR` | 12 | A:10 | `TYPE_CODE_VECTOR` |
| `TYPE_METADATA` | 16 | A:10 | `TYPE_CODE_METADATA` |
| `TYPE_STRUCT_ANON` | 18 | A:11 | `TYPE_CODE_STRUCT_ANON` |
| `TYPE_STRUCT_NAME` | 19 | A:11 | `TYPE_CODE_STRUCT_NAME` |
| `TYPE_STRUCT_NAMED` | 20 | A:11 | `TYPE_CODE_STRUCT_NAMED` |
| `TYPE_FUNCTION` | 21 | A:11 | `TYPE_CODE_FUNCTION` |
| `TYPE_BFLOAT` | 23 | A:12 | `TYPE_CODE_BFLOAT` |
| `TYPE_OPAQUE_POINTER` | 25 | A:12 | `TYPE_CODE_OPAQUE_POINTER` |

`TYPE_CODE_X86_FP80` (13), `FP128` (14), `PPC_FP128` (15), `X86_MMX` (17),
`TOKEN` (22), `X86_AMX` (24), `TARGET_TYPE` (26) and `BYTE` (27) are **not**
accepted because the C switch rejects them (`A:127-128`); the port rejects them
with `UnsupportedTypeRecord`.

### Constants records (`A:13-15`, LLVM `ConstantsCodes`)

| Rust | Value | C line | LLVM enum |
|---|---:|---|---|
| `CONST_SETTYPE` | 1 | A:13 | `CST_CODE_SETTYPE` |
| `CONST_NULL` | 2 | A:13 | `CST_CODE_NULL` |
| `CONST_UNDEF` | 3 | A:13 | `CST_CODE_UNDEF` |
| `CONST_INTEGER` | 4 | A:13 | `CST_CODE_INTEGER` |
| `CONST_WIDE_INTEGER` | 5 | A:13 | `CST_CODE_WIDE_INTEGER` |
| `CONST_FLOAT` | 6 | A:13 | `CST_CODE_FLOAT` |
| `CONST_AGGREGATE` | 7 | A:13 | `CST_CODE_AGGREGATE` |
| `CONST_STRING` | 8 | A:14 | `CST_CODE_STRING` |
| `CONST_CSTRING` | 9 | A:14 | `CST_CODE_CSTRING` |
| `CONST_CE_BINOP` | 10 | A:14 | `CST_CODE_CE_BINOP` |
| `CONST_CE_CAST` | 11 | A:14 | `CST_CODE_CE_CAST` |
| `CONST_CE_GEP` | 12 | A:14 | `CST_CODE_CE_GEP` |
| `CONST_CE_INBOUNDS_GEP` | 20 | A:15 | `CST_CODE_CE_INBOUNDS_GEP` |
| `CONST_DATA` | 22 | A:15 | `CST_CODE_DATA` |
| `CONST_POISON` | 26 | A:15 | `CST_CODE_POISON` |

All other constant codes become `ValueKind::Bad` with `sub = code`, exactly as
`A:202-204`; they are not errors.

### Function records (`A:16-20`, LLVM `FunctionCodes`)

| Rust | Value | C line | LLVM enum |
|---|---:|---|---|
| `FUNC_DECLAREBLOCKS` | 1 | A:16 | `FUNC_CODE_DECLAREBLOCKS` |
| `FUNC_BINOP` | 2 | A:16 | `FUNC_CODE_INST_BINOP` |
| `FUNC_CAST` | 3 | A:16 | `FUNC_CODE_INST_CAST` |
| `FUNC_EXTRACTELT` | 6 | A:16 | `FUNC_CODE_INST_EXTRACTELT` |
| `FUNC_INSERTELT` | 7 | A:16 | `FUNC_CODE_INST_INSERTELT` |
| `FUNC_SHUFFLEVEC` | 8 | A:16 | `FUNC_CODE_INST_SHUFFLEVEC` |
| `FUNC_RET` | 10 | A:16 | `FUNC_CODE_INST_RET` |
| `FUNC_BR` | 11 | A:17 | `FUNC_CODE_INST_BR` |
| `FUNC_SWITCH` | 12 | A:17 | `FUNC_CODE_INST_SWITCH` |
| `FUNC_UNREACHABLE` | 15 | A:17 | `FUNC_CODE_INST_UNREACHABLE` |
| `FUNC_PHI` | 16 | A:17 | `FUNC_CODE_INST_PHI` |
| `FUNC_ALLOCA` | 19 | A:17 | `FUNC_CODE_INST_ALLOCA` |
| `FUNC_LOAD` | 20 | A:18 | `FUNC_CODE_INST_LOAD` |
| `FUNC_EXTRACTVAL` | 26 | A:18 | `FUNC_CODE_INST_EXTRACTVAL` |
| `FUNC_INSERTVAL` | 27 | A:18 | `FUNC_CODE_INST_INSERTVAL` |
| `FUNC_CMP2` | 28 | A:18 | `FUNC_CODE_INST_CMP2` |
| `FUNC_VSELECT` | 29 | A:18 | `FUNC_CODE_INST_VSELECT` |
| `FUNC_CALL` | 34 | A:19 | `FUNC_CODE_INST_CALL` |
| `FUNC_FENCE` | 36 | A:19 | `FUNC_CODE_INST_FENCE` |
| `FUNC_ATOMICRMW_OLD` | 38 | A:19 | `FUNC_CODE_INST_ATOMICRMW_OLD` |
| `FUNC_GEP` | 43 | A:19 | `FUNC_CODE_INST_GEP` |
| `FUNC_STORE` | 44 | A:19 | `FUNC_CODE_INST_STORE` |
| `FUNC_CMPXCHG` | 46 | A:19 | `FUNC_CODE_INST_CMPXCHG` |
| `FUNC_UNOP` | 56 | A:20 | `FUNC_CODE_INST_UNOP` |
| `FUNC_FREEZE` | 58 | A:20 | `FUNC_CODE_INST_FREEZE` |
| `FUNC_ATOMICRMW` | 59 | A:20 | `FUNC_CODE_INST_ATOMICRMW` |
| `FUNC_DEBUG_LOC_AGAIN` | 33 | A:589 | `FUNC_CODE_DEBUG_LOC_AGAIN` |
| `FUNC_DEBUG_LOC` | 35 | A:589 | `FUNC_CODE_DEBUG_LOC` |

### Metadata records (`A:21-23`, LLVM `MetadataCodes`)

| Rust | Value | C line | LLVM enum |
|---|---:|---|---|
| `MD_STRING_OLD` | 1 | A:21 | `METADATA_STRING_OLD` |
| `MD_VALUE` | 2 | A:21 | `METADATA_VALUE` |
| `MD_NODE` | 3 | A:21 | `METADATA_NODE` |
| `MD_NAME` | 4 | A:21 | `METADATA_NAME` |
| `MD_DISTINCT_NODE` | 5 | A:21 | `METADATA_DISTINCT_NODE` |
| `MD_KIND` | 6 | A:21 | `METADATA_KIND` |
| `MD_NAMED_NODE` | 10 | A:22 | `METADATA_NAMED_NODE` |
| `MD_ATTACHMENT` | 11 | A:22 | `METADATA_ATTACHMENT` |
| `MD_STRINGS` | 35 | A:22 | `METADATA_STRINGS` |
| `MD_GLOBAL_DECL_ATTACHMENT` | 36 | A:23 | `METADATA_GLOBAL_DECL_ATTACHMENT` |
| `MD_INDEX_OFFSET` | 38 | A:23 | `METADATA_INDEX_OFFSET` |
| `MD_INDEX` | 39 | A:23 | `METADATA_INDEX` |

`STRTAB_BLOB` is 1 (`LLVM StrtabCodes`). `airir` does not test the code; it
takes record 0 of the STRTAB block as a blob (`A:700-703`), and so does the port.

### Limits

| Rust | Value | C line | Meaning |
|---|---:|---|---|
| `MAX_BLOCK_DEPTH` | 32 | B:176 | `depth > 32` rejected |
| `MAX_ABBREV_OPERANDS` | 2^16 | B:69 | abbreviation operand count |
| `MAX_BLOCKINFO_ENTRIES` | 4096 | B:45 | distinct BLOCKINFO targets |
| `MAX_ABBREV_TABLE` | 2^20 | B:58 | abbreviations per block |
| `MAX_RECORD_OPERANDS` | 2^20 | B:123, B:134 | declared UNABBREV/ARRAY count |
| `MAX_RECORD_OPERANDS_TOTAL` | 2^22 | B:108 | expanded record operands |
| `MAX_BLOCK_ORDER` | 2^24 | B:167 | records + sub-blocks per block |
| `MAX_TYPES` | 2^20 | A:43 | type table |
| `MAX_METADATA` | 2^20 | A:615 | metadata entries |
| `MAX_METADATA_STRINGS` | 2^20 | A:632 | `MD_STRINGS` count |
| `MAX_FUNCTION_PARAMS` | 1024 | A:310 | function type parameters |
| `MAX_GEP_INDICES` | 64 | A:396 | GEP index collection |
| `MAX_CALL_OPERANDS` | 63 | A:557-558 | call argument collection |
| `MAX_FUNCTION_VALUES` | 2^20 | safety | C's `ensure_value` is unbounded |

## 4. Errors

One variant per C rejection. `Display` prints the C text where C has one.

| C condition | C text | Rust variant |
|---|---|---|
| wrapper `offset + size > len` | `wrapper out of range` | `WrapperOutOfRange` |
| no `BC c0 de` | `not LLVM bitcode` | `NotBitcode` |
| top-level code ≠ 1 | `unexpected top-level code %u at bit %zu` | `UnexpectedTopLevelCode` |
| `read_block` failure | `malformed block %u near bit %zu` | `MalformedBlock { block, bit, cause }` |
| `depth > 32` | — (silent -1) | `BlockNestingTooDeep` |
| read past end (sticky `bad`) | — | `UnexpectedEnd` |
| VBR width 0 or >32 | — | `InvalidVbrWidth` |
| VBR continuation after 64 chunks | — | `VbrOverflow` |
| abbreviation operands > 2^16 | — | `AbbrevOperandCount` |
| abbreviation encoding 0/6/7 | — | `InvalidAbbrevOpcode` |
| `Fixed` width > 64 | — (C UB) | `AbbrevFixedWidth` |
| abbreviation table full | — | `AbbrevTableFull` |
| BLOCKINFO registry full | — | `BlockInfoTableFull` |
| `DEFINE_ABBREV` before `SETBID` | — | `BlockInfoSetBidMissing` |
| `ARRAY` as last operand | — | `ArrayWithoutElement` |
| abbreviation index past tables | — | `AbbrevIndexOutOfRange` |
| UNABBREV/ARRAY count > 2^20 | — | `RecordOperandCount` |
| expanded > 2^22 operands | — | `RecordOperandsTooMany` |
| blob past the stream | — | `BlobOutOfRange` |
| order table > 2^24 | — | `OrderTableTooLarge` |
| no MODULE block | `no module block` | `NoModuleBlock` |
| no TYPE block | `no type table` | `NoTypeTable` |
| unknown type code | `unknown type record %u` | `UnsupportedTypeRecord` |
| short INTEGER | `short integer type record` | `ShortIntegerType` |
| short POINTER | `short pointer type record` | `ShortPointerType` |
| short ARRAY/VECTOR | `short array/vector type record` | `ShortArrayVectorType` |
| short FUNCTION | `short function type record` | `ShortFunctionType` |
| type table > 2^20 | — (ignored in C) | `TooManyTypes` |
| short SETTYPE | `short SETTYPE constant record` | `ShortSetType` |
| short INTEGER constant | `short integer constant record` | `ShortIntegerConstant` |
| short WIDE_INTEGER | `short wide-integer constant record` | `ShortWideIntegerConstant` |
| short FLOAT | `short float constant record` | `ShortFloatConstant` |
| short CE_CAST | `short CE cast record` | `ShortCeCast` |
| short CE_BINOP | `short CE binop record` | `ShortCeBinop` |
| function type out of range | — (guard) | `FunctionTypeOutOfRange` |
| function type not `AT_FUNC` | — (guard) | `FunctionTypeNotFunction` |
| >1024 parameters | — (guard) | `FunctionTooManyParameters` |
| record below `minOps` | `%s: truncated instruction record %u` | `ShortInstructionRecord` |
| unknown instruction code | `%s: unsupported instruction record %u` | `UnsupportedInstructionRecord` |
| variable part ran out | `%s: truncated record %u` | `TruncatedInstructionRecord` |
| GEP without indices | `%s: GEP without index operands` | `GepWithoutIndices` |
| type index OOB | — (C UB) | `TypeIndexOutOfRange` |
| struct member OOB | — (C UB) | `StructMemberOutOfRange` |
| SWITCH with <3 operands | — (C unsigned underflow) | `SwitchTooFewOperands` |
| relative value id too large | — (C unbounded loop) | `ValueIndexTooLarge` |
| more bodies than functions | `more bodies than functions` | `MoreBodiesThanFunctions` |
| short VERSION | `short module version` | `ShortModuleVersion` |
| global/function <5 operands | `short module record` | `ShortModuleRecord` |
| version <2 or no STRTAB | `old bitcode (no string table)` | `OldBitcode` |
| short MD_STRINGS | `short metadata strings record` | `ShortMetadataStrings` |
| bad blob/offset/count | `bad metadata strings` | `BadMetadataStrings` |
| length prefix >64 bits | `metadata string length overflow` | `MetadataStringLengthOverflow` |
| length bit past blob | `metadata string length out of range` | `MetadataStringLengthOutOfRange` |
| string past blob | `metadata string out of range` | `MetadataStringOutOfRange` |
| short MD_VALUE | `short metadata value record` | `ShortMetadataValue` |
| metadata table > 2^20 | — (ignored in C) | `TooManyMetadata` |

Allocation failures (`realloc`/`calloc` returning NULL) have no variant: Rust
vectors abort on allocation failure. The C texts for those paths are therefore
not reproduced.

## 5. Deliberate differences

1. **Truncation is immediate.** C sets a sticky `bad` flag and may finish the
   current scalar, then fails later; the port returns `UnexpectedEnd` at the
   first missing bit. Accept/reject is unchanged.
2. **VBR width 1.** C increments the shift by `width - 1 == 0` and loops
   forever on a non-terminating value. The port reads at most 64 chunks and
   returns `VbrOverflow`.
3. **Checked indices where C has UB.** `EXTRACTELT`, `INSERTELT`,
   `SHUFFLEVEC`, `CMP2`, `CALL`, `EXTRACTVAL`, `INSERTVAL`, `ATOMICRMW` and the
   result-type check index type/member tables unchecked in C. The port returns
   `TypeIndexOutOfRange` / `StructMemberOutOfRange`.
4. **SWITCH underflow.** `(r->nops - 3) / 2` underflows for one or two
   operands. The port returns `SwitchTooFewOperands`.
5. **Bounded `ensure_value`.** A malformed relative id can make C allocate until
   OOM. The port rejects ids ≥ 2^20 with `ValueIndexTooLarge`.
6. **Caps that C ignores are enforced.** `add_type` failure is ignored in
   `read_types`, and most `add_md` failures are ignored. The port returns
   `TooManyTypes` / `TooManyMetadata`.
7. **Strings are UTF-8-lossy C strings.** C keeps raw bytes and stops at the
   first NUL when used as `char *`. The port truncates at NUL and decodes
   lossily; ASCII names (all real ones) are identical.
8. **Booleans.** `packed`, `vararg`, `is_const` and `is_proto` are `bool`; C
   stores the integer value (only zero/non-zero is tested).
9. **Function value tables deep-copy the module values.** C copies the structs
   and shares the pointed-to arrays. The reader sees the same data; only the
   ownership differs.
10. **Blob length is `usize`.** C stores `uint32_t`; a blob above 4 GiB would
    truncate in C. Impossible for real modules and not reproduced.
11. **The root order is an enum.** C stores `-(block index + 1)` in an
    `int32_t`; the port uses `Order::Record` / `Order::Block`.
12. **No panicking invariants.** The wrapper header words, the blob-length
    conversion and the BLOCKINFO push are checked: `le_u32_at` returns `None`
    outside the buffer, `usize::try_from(length)` maps a width failure to
    `BlobOutOfRange`, and the new BLOCKINFO list is taken with `get_mut` rather
    than `last_mut().expect(...)`. The INSERTVAL value is carried as a plain
    `u32` (only read for that record) instead of an `Option` that is unwrapped.
    Malformed input therefore reaches a typed `Error`; valid streams parse
    exactly as before.

## 6. Bitstream surface that `airir` does not use

The reader is generic, but the AIR builder reads only the following. Everything
else is parsed (so the tree is complete) and ignored.

* Block ids consumed: `MODULE` (8), `CONSTANTS` (11), `FUNCTION` (12),
  `METADATA` (15), `TYPE` (17), `STRTAB` (23), and `BLOCKINFO` (0) inside the
  reader. `PARAMATTR`, `PARAMATTR_GROUP`, `IDENTIFICATION`, `VALUE_SYMTAB`,
  `METADATA_ATTACHMENT`, `USELIST`, `MODULE_STRTAB`, `GLOBALVAL_SUMMARY`,
  `OPERAND_BUNDLE_TAGS`, `METADATA_KIND`, `FULL_LTO_GLOBALVAL_SUMMARY`,
  `SYMTAB` and `SYNC_SCOPE_NAMES` are never searched for.
* `bc_find` is used for the first `MODULE`, `STRTAB`, `TYPE` and module
  `CONSTANTS` child. Every `METADATA` and `FUNCTION` child is visited.
* `Block::order` matters only for function bodies, where records and the
  `CONSTANTS` sub-block interleave. Module/root order is parsed but unused.
* `Record.blob` matters for STRTAB record 0 and `METADATA_STRINGS`.
* Module records other than `VERSION`, `GLOBALVAR`, `FUNCTION` are skipped.
* Function records 33 (`DEBUG_LOC_AGAIN`) and 35 (`DEBUG_LOC`) are skipped
  without creating an instruction; codes outside the C switch are errors.
* `CALL` only inspects calling-convention bits 15 (`explicit type`) and 17
  (fast-math flags); tail/musttail/notail bits are not read, same as C.
* The sub-block word count is consumed and discarded (`B:193`).
* Wrapper bytes 4–7 and 16–19 are not read.
* Blob operands follow `B:143-153` exactly: VBR6 byte count, 32-bit
  alignment, bytes, alignment. This reader has **no separate 32-bit length
  word**; a synthetic stream that added one was rejected by both the C oracle
  and the port. Real `gfx.metallib`/`air_kernels.metallib` blobs parse with the
  count-only form.

## 7. Tests

`cargo test -p nvmtl-airir` → **36 tests**: 18 bitstream, 12 IR, 5 real-fixture,
1 doctest. Windows x86_64-pc-windows-msvc, Rust 1.100.0, no `unsafe`, no
dependencies.

Panic audit (`scripts/audit-symbols.ps1`): **0 production occurrences** (the five
`expect`s listed by the H5 audit are gone) and **0 allowlist entries** for this
crate.

| Required case | Tests |
|---|---|
| every abbreviation form | `every_abbreviation_form_expands` (literal, fixed, VBR, array, char6, blob) |
| BLOCKINFO inheritance and local indices | `blockinfo_abbreviations_are_inherited`, `local_abbreviation_index_follows_the_inherited_table` |
| malformed VBR overflow | `vbr_overflow_is_rejected`, `vbr_width_one_terminates_but_cannot_overflow_forever` |
| block nesting limit | `block_nesting_stops_at_32` (depth 32 accepted, 33 rejected) |
| exact operand limits | `record_operand_count_limit_is_enforced`, `blob_out_of_range_is_rejected` |
| BLOCKINFO table limit | `blockinfo_table_limit_is_typed` (4096 ids accepted, the 4097th rejected) |
| oversized abbreviation widths | `oversized_abbreviation_widths_are_typed` |
| malformed framing | `unexpected_top_level_code_is_rejected`, `invalid_abbreviation_opcode_is_rejected`, `array_without_an_element_is_rejected`, `abbreviation_index_out_of_range_is_rejected`, `blockinfo_define_without_setbid_is_rejected`, `bitcode_magic_and_wrapper_are_checked` |
| truncation at every prefix of a real module | `truncated_prefixes_of_a_real_module_are_rejected` (all 3,312 prefixes of the wrapped `v_main`, plus all inner-BC prefixes) |
| hand-built module truncation | `truncated_prefixes_of_a_hand_built_module_are_rejected`, `truncated_hand_built_streams_never_panic`, `truncated_wrapper_prefixes_are_not_bitcode` |
| real golden | `every_real_module_matches_the_c_golden` (19 modules, every field), `synthetic_all_ops_matches_the_c_golden` |
| module/type/constant/instruction model | `minimal_module_fields_and_helpers`, `every_constant_record_is_modelled`, `named_struct_and_opaque_types_keep_the_pending_name`, `remaining_instruction_forms_are_modelled` |
| metadata strings | `metadata_strings_blob_is_decoded`, `graphics_argument_metadata_is_reachable`, `compute_kernel_metadata_and_signature_are_reachable` |
| every C rejection | `module_level_rejections`, `function_guard_rejections`, `instruction_rejections`, `struct_member_index_is_checked`, `metadata_rejections` |

The real fixtures are `gfx.metallib` (5 modules) and `air_kernels.metallib` (14
modules), copied from the project-owned `C:\hw\src\tools\nvaccel\air\`; SHA-256
and provenance are in `crates/nvmtl-airir/tests/data/README.md`. Each
`tests/data/golden/<module>.txt` is the verbatim output of the shipped C
reference (`airir.c` + `bitstream.c`) through the dumper listed below, with the
`== <file>` header line removed, one file per module. The Rust test compares the
full dump, so a golden change means a parsed field changed.

The dumper prints `version`, every type with its members, module values,
globals, functions and their local values, every instruction field, metadata
and named metadata. `tests/common/mod.rs::dump_module` prints the same lines in
the same order.

Oracle command (run on Windows, C sources read-only):

```powershell
clang -O1 -Wno-deprecated-declarations `
  -I C:\hw\src\drivers\nvidia-metal-drivers-macos\NVMTLDriver\air `
  dump.c airir.c bitstream.c -o dump.exe
dump.exe <each extracted .air> > all_c.txt
```

## 8. Coverage

| Layer | C lines in scope | Ported | Not representable |
|---|---:|---:|---:|
| Bitstream (`bitstream.c` + `.h`) | 351 | 351 | allocation/free internals only |
| AIR IR (`airir.c` + `.h`) | 944 | 944 | allocation-only `FAIL` paths |
| Parser total | 1,295 | 1,295 | — |
| `NVMTLCompiler.m` call sites | ~18 | 0 | shim wiring, not parser logic |
| All read | 1,313 | 1,295 | 18 |

Rust implementation: 3,014 lines across 5 modules (`bitstream.rs` 592,
`error.rs` 500, `format.rs` 302, `ir.rs` 1,568, `lib.rs` 52). Tests: 1,776
lines plus 20 golden files. The `docs/COVERAGE.md` row should be updated by the
integration owner to a new `nvmtl-airir` entry: **1,313 read / 1,295 ported /
34 tests / bitstream + AIR IR complete**.

## 9. Unresolved

1. **No shim/ABI yet.** The ObjC `air_read`/`air_free` call sites still use the
   C implementation. Wiring this crate into the bundle needs an FFI or a Rust
   rewrite of `nvExtractLinkedAir`; outside this lane's allowed paths.
2. **Resource/argument semantics are not decoded.** The crate exposes the raw
   `air.*` metadata (e.g. `air.arg_name`, `air.arg_type_name`,
   `air.vertex`/`air.fragment`/`air.kernel`, `air.version`) and the module
   function signatures. Turning them into `MTLBinding*` objects is `nakc`
   reflection (`NVMTLCompiler.m:1187-1202`) and remains out of scope.
3. **LLVM records the C itself rejects stay rejected.** `INVOKE` (13),
   `INDIRECTBR` (31), `RESUME` (39), `LANDINGPAD` (47), `CATCHSWITCH` (52),
   `CALLBR` (57), operand bundles (55) and the debug records (61+) are
   `UnsupportedInstructionRecord`, matching `airir.c:590-591`. If Apple ever
   emits them in a shader body, the shipped driver fails too; a future port
   would have to extend both.
4. **No test reaches the 2^20 caps.** Building 1,048,577 real types/metadata
   entries would make a >100 MB fixture. The checks are direct comparisons and
   are unit-covered only at the record-operand cap.
5. **The C oracle harness is not committed.** It lives outside the repo
   (`C:\hw\work\airir-oracle\`) because this lane may only create
   `crates/nvmtl-airir/**` and this document. The committed goldens are its
   output; regenerating them needs the C sources and the command above.
6. **No GPU or Metal runtime validation.** This is a host parser port; it does
   not change ordinary Metal readiness.

## 10. Reproduce

```powershell
cd D:\macos-all-drivers-rust
cargo test -p nvmtl-airir
cargo clippy -p nvmtl-airir --all-targets -- -D warnings
cargo fmt -p nvmtl-airir -- --check
```
