//! Numeric constants for the LLVM bitstream container and the AIR records.
//!
//! Nothing here is inferred. Each constant names its source:
//!
//! * `B:*` — `NVMTLDriver/air/bitstream.c` and `bitstream.h`;
//! * `A:*` — `NVMTLDriver/air/airir.c`;
//! * `LLVM:` — the public enum of the same name in
//!   `llvm/Bitcode/LLVMBitCodes.h` / `llvm/Bitstream/BitCodeEnums.h`, which the
//!   C headers cite. The numeric values are identical to the C `enum` in
//!   `airir.c:7-24`.
//!
//! The doc for every constant records both the C line and the LLVM enum name.

// ---------------------------------------------------------------------------
// Bitstream framing (B:33-35, B:175-238, B:240-292)
// ---------------------------------------------------------------------------

/// `END_BLOCK` abbreviation id (`B:183`, LLVM `END_BLOCK`).
pub const END_BLOCK: u32 = 0;
/// `ENTER_SUBBLOCK` abbreviation id (`B:189`, LLVM `ENTER_SUBBLOCK`).
pub const ENTER_SUBBLOCK: u32 = 1;
/// `DEFINE_ABBREV` abbreviation id (`B:206`, LLVM `DEFINE_ABBREV`).
pub const DEFINE_ABBREV: u32 = 2;
/// `UNABBREV_RECORD` abbreviation id (`B:120`, LLVM `UNABBREV_RECORD`).
pub const UNABBREV_RECORD: u32 = 3;
/// First abbreviation-defined code; `code - 4` indexes the tables
/// (`B:217-222`).
pub const FIRST_ABBREV_CODE: u32 = 4;

/// LLVM bitcode magic `42 43 c0 de` (`B:253-256`).
pub const BITCODE_MAGIC: [u8; 4] = *b"BC\xc0\xde";
/// Bitcode wrapper magic, byte order `de c0 17 0b` (`B:244`).
pub const BITCODE_WRAPPER_MAGIC: [u8; 4] = [0xde, 0xc0, 0x17, 0x0b];
/// The wrapper is only recognised with at least 20 bytes (`B:244`).
pub const WRAPPER_HEADER_LEN: usize = 20;
/// `uint32_t` payload offset inside the wrapper (`B:245-246`).
pub const WRAPPER_OFFSET_FIELD: usize = 8;
/// `uint32_t` payload size inside the wrapper (`B:247-248`).
pub const WRAPPER_SIZE_FIELD: usize = 12;

// ---------------------------------------------------------------------------
// Block ids (B:37-44, LLVM `BlockIDs`)
// ---------------------------------------------------------------------------

/// `BLOCKINFO_BLOCK_ID` (`B:38`).
pub const BLOCK_BLOCKINFO: u32 = 0;
/// `MODULE_BLOCK_ID` (`B:38`, `A:696`).
pub const BLOCK_MODULE: u32 = 8;
/// `PARAMATTR_BLOCK_ID` (`B:38`; parsed generically, not consumed by AIR IR).
pub const BLOCK_PARAMATTR: u32 = 9;
/// `PARAMATTR_GROUP_BLOCK_ID` (`B:38`).
pub const BLOCK_PARAMATTR_GROUP: u32 = 10;
/// `CONSTANTS_BLOCK_ID` (`B:39`, `A:332`).
pub const BLOCK_CONSTANTS: u32 = 11;
/// `FUNCTION_BLOCK_ID` (`B:39`, `A:770`).
pub const BLOCK_FUNCTION: u32 = 12;
/// `IDENTIFICATION_BLOCK_ID` (`B:39`).
pub const BLOCK_IDENTIFICATION: u32 = 13;
/// `VALUE_SYMTAB_BLOCK_ID` (`B:40`).
pub const BLOCK_VALUE_SYMTAB: u32 = 14;
/// `METADATA_BLOCK_ID` (`B:40`, `A:764`).
pub const BLOCK_METADATA: u32 = 15;
/// `METADATA_ATTACHMENT_ID` (`B:40`).
pub const BLOCK_METADATA_ATTACHMENT: u32 = 16;
/// `TYPE_BLOCK_ID_NEW` (`B:41`, `A:706`).
pub const BLOCK_TYPE: u32 = 17;
/// `USELIST_BLOCK_ID` (`B:41`).
pub const BLOCK_USELIST: u32 = 18;
/// `MODULE_STRTAB_BLOCK_ID` (`B:41`).
pub const BLOCK_MODULE_STRTAB: u32 = 19;
/// `GLOBALVAL_SUMMARY_BLOCK_ID` (`B:41`).
pub const BLOCK_GLOBALVAL_SUMMARY: u32 = 20;
/// `OPERAND_BUNDLE_TAGS_BLOCK_ID` (`B:42`).
pub const BLOCK_OPERAND_BUNDLE_TAGS: u32 = 21;
/// `METADATA_KIND_BLOCK_ID` (`B:42`).
pub const BLOCK_METADATA_KIND: u32 = 22;
/// `STRTAB_BLOCK_ID` (`B:42`, `A:697`).
pub const BLOCK_STRTAB: u32 = 23;
/// `FULL_LTO_GLOBALVAL_SUMMARY_BLOCK_ID` (`B:42`).
pub const BLOCK_FULL_LTO_GLOBALVAL_SUMMARY: u32 = 24;
/// `SYMTAB_BLOCK_ID` (`B:42`).
pub const BLOCK_SYMTAB: u32 = 25;
/// `SYNC_SCOPE_NAMES_BLOCK_ID` (`B:43`).
pub const BLOCK_SYNC_SCOPE_NAMES: u32 = 26;

// ---------------------------------------------------------------------------
// Module records (A:7-8, LLVM `ModuleCodes`)
// ---------------------------------------------------------------------------

/// `MODULE_CODE_VERSION` (`A:8`).
pub const MODULE_VERSION: u32 = 1;
/// `MODULE_CODE_GLOBALVAR` (`A:8`).
pub const MODULE_GLOBALVAR: u32 = 7;
/// `MODULE_CODE_FUNCTION` (`A:8`).
pub const MODULE_FUNCTION: u32 = 8;

// ---------------------------------------------------------------------------
// Type records (A:9-12, LLVM `TypeCodes`)
// ---------------------------------------------------------------------------

/// `TYPE_CODE_NUMENTRY` (`A:9`).
pub const TYPE_NUMENTRY: u32 = 1;
/// `TYPE_CODE_VOID` (`A:9`).
pub const TYPE_VOID: u32 = 2;
/// `TYPE_CODE_FLOAT` (`A:9`).
pub const TYPE_FLOAT: u32 = 3;
/// `TYPE_CODE_DOUBLE` (`A:9`).
pub const TYPE_DOUBLE: u32 = 4;
/// `TYPE_CODE_LABEL` (`A:9`).
pub const TYPE_LABEL: u32 = 5;
/// `TYPE_CODE_OPAQUE` (`A:9`).
pub const TYPE_OPAQUE: u32 = 6;
/// `TYPE_CODE_INTEGER` (`A:10`).
pub const TYPE_INTEGER: u32 = 7;
/// `TYPE_CODE_POINTER` (`A:10`).
pub const TYPE_POINTER: u32 = 8;
/// `TYPE_CODE_HALF` (`A:10`).
pub const TYPE_HALF: u32 = 10;
/// `TYPE_CODE_ARRAY` (`A:10`).
pub const TYPE_ARRAY: u32 = 11;
/// `TYPE_CODE_VECTOR` (`A:10`).
pub const TYPE_VECTOR: u32 = 12;
/// `TYPE_CODE_METADATA` (`A:10`).
pub const TYPE_METADATA: u32 = 16;
/// `TYPE_CODE_STRUCT_ANON` (`A:11`).
pub const TYPE_STRUCT_ANON: u32 = 18;
/// `TYPE_CODE_STRUCT_NAME` (`A:11`).
pub const TYPE_STRUCT_NAME: u32 = 19;
/// `TYPE_CODE_STRUCT_NAMED` (`A:11`).
pub const TYPE_STRUCT_NAMED: u32 = 20;
/// `TYPE_CODE_FUNCTION` (`A:11`).
pub const TYPE_FUNCTION: u32 = 21;
/// `TYPE_CODE_BFLOAT` (`A:12`).
pub const TYPE_BFLOAT: u32 = 23;
/// `TYPE_CODE_OPAQUE_POINTER` (`A:12`).
pub const TYPE_OPAQUE_POINTER: u32 = 25;

// ---------------------------------------------------------------------------
// Constants records (A:13-15, LLVM `ConstantsCodes`)
// ---------------------------------------------------------------------------

/// `CST_CODE_SETTYPE` (`A:13`).
pub const CONST_SETTYPE: u32 = 1;
/// `CST_CODE_NULL` (`A:13`).
pub const CONST_NULL: u32 = 2;
/// `CST_CODE_UNDEF` (`A:13`).
pub const CONST_UNDEF: u32 = 3;
/// `CST_CODE_INTEGER` (`A:13`).
pub const CONST_INTEGER: u32 = 4;
/// `CST_CODE_WIDE_INTEGER` (`A:13`).
pub const CONST_WIDE_INTEGER: u32 = 5;
/// `CST_CODE_FLOAT` (`A:13`).
pub const CONST_FLOAT: u32 = 6;
/// `CST_CODE_AGGREGATE` (`A:13`).
pub const CONST_AGGREGATE: u32 = 7;
/// `CST_CODE_STRING` (`A:14`).
pub const CONST_STRING: u32 = 8;
/// `CST_CODE_CSTRING` (`A:14`).
pub const CONST_CSTRING: u32 = 9;
/// `CST_CODE_CE_BINOP` (`A:14`).
pub const CONST_CE_BINOP: u32 = 10;
/// `CST_CODE_CE_CAST` (`A:14`).
pub const CONST_CE_CAST: u32 = 11;
/// `CST_CODE_CE_GEP` (`A:14`).
pub const CONST_CE_GEP: u32 = 12;
/// `CST_CODE_CE_INBOUNDS_GEP` (`A:15`).
pub const CONST_CE_INBOUNDS_GEP: u32 = 20;
/// `CST_CODE_DATA` (`A:15`).
pub const CONST_DATA: u32 = 22;
/// `CST_CODE_POISON` (`A:15`).
pub const CONST_POISON: u32 = 26;

// ---------------------------------------------------------------------------
// Function records (A:16-20, LLVM `FunctionCodes`)
// ---------------------------------------------------------------------------

/// `FUNC_CODE_DECLAREBLOCKS` (`A:16`).
pub const FUNC_DECLAREBLOCKS: u32 = 1;
/// `FUNC_CODE_INST_BINOP` (`A:16`).
pub const FUNC_BINOP: u32 = 2;
/// `FUNC_CODE_INST_CAST` (`A:16`).
pub const FUNC_CAST: u32 = 3;
/// `FUNC_CODE_INST_EXTRACTELT` (`A:16`).
pub const FUNC_EXTRACTELT: u32 = 6;
/// `FUNC_CODE_INST_INSERTELT` (`A:16`).
pub const FUNC_INSERTELT: u32 = 7;
/// `FUNC_CODE_INST_SHUFFLEVEC` (`A:16`).
pub const FUNC_SHUFFLEVEC: u32 = 8;
/// `FUNC_CODE_INST_RET` (`A:16`).
pub const FUNC_RET: u32 = 10;
/// `FUNC_CODE_INST_BR` (`A:17`).
pub const FUNC_BR: u32 = 11;
/// `FUNC_CODE_INST_SWITCH` (`A:17`).
pub const FUNC_SWITCH: u32 = 12;
/// `FUNC_CODE_INST_UNREACHABLE` (`A:17`).
pub const FUNC_UNREACHABLE: u32 = 15;
/// `FUNC_CODE_INST_PHI` (`A:17`).
pub const FUNC_PHI: u32 = 16;
/// `FUNC_CODE_INST_ALLOCA` (`A:17`).
pub const FUNC_ALLOCA: u32 = 19;
/// `FUNC_CODE_INST_LOAD` (`A:18`).
pub const FUNC_LOAD: u32 = 20;
/// `FUNC_CODE_INST_EXTRACTVAL` (`A:18`).
pub const FUNC_EXTRACTVAL: u32 = 26;
/// `FUNC_CODE_INST_INSERTVAL` (`A:18`).
pub const FUNC_INSERTVAL: u32 = 27;
/// `FUNC_CODE_INST_CMP2` (`A:18`).
pub const FUNC_CMP2: u32 = 28;
/// `FUNC_CODE_INST_VSELECT` (`A:18`).
pub const FUNC_VSELECT: u32 = 29;
/// `FUNC_CODE_INST_CALL` (`A:19`).
pub const FUNC_CALL: u32 = 34;
/// `FUNC_CODE_INST_FENCE` (`A:19`).
pub const FUNC_FENCE: u32 = 36;
/// `FUNC_CODE_INST_ATOMICRMW_OLD` (`A:19`).
pub const FUNC_ATOMICRMW_OLD: u32 = 38;
/// `FUNC_CODE_INST_GEP` (`A:19`).
pub const FUNC_GEP: u32 = 43;
/// `FUNC_CODE_INST_STORE` (`A:19`).
pub const FUNC_STORE: u32 = 44;
/// `FUNC_CODE_INST_CMPXCHG` (`A:19`).
pub const FUNC_CMPXCHG: u32 = 46;
/// `FUNC_CODE_INST_UNOP` (`A:20`).
pub const FUNC_UNOP: u32 = 56;
/// `FUNC_CODE_INST_FREEZE` (`A:20`).
pub const FUNC_FREEZE: u32 = 58;
/// `FUNC_CODE_INST_ATOMICRMW` (`A:20`).
pub const FUNC_ATOMICRMW: u32 = 59;
/// `FUNC_CODE_DEBUG_LOC_AGAIN` (`A:589`, ignored).
pub const FUNC_DEBUG_LOC_AGAIN: u32 = 33;
/// `FUNC_CODE_DEBUG_LOC` (`A:589`, ignored).
pub const FUNC_DEBUG_LOC: u32 = 35;

// ---------------------------------------------------------------------------
// Metadata records (A:21-23, LLVM `MetadataCodes`)
// ---------------------------------------------------------------------------

/// `METADATA_STRING_OLD` (`A:21`).
pub const MD_STRING_OLD: u32 = 1;
/// `METADATA_VALUE` (`A:21`).
pub const MD_VALUE: u32 = 2;
/// `METADATA_NODE` (`A:21`).
pub const MD_NODE: u32 = 3;
/// `METADATA_NAME` (`A:21`).
pub const MD_NAME: u32 = 4;
/// `METADATA_DISTINCT_NODE` (`A:21`).
pub const MD_DISTINCT_NODE: u32 = 5;
/// `METADATA_KIND` (`A:21`, ignored).
pub const MD_KIND: u32 = 6;
/// `METADATA_NAMED_NODE` (`A:22`).
pub const MD_NAMED_NODE: u32 = 10;
/// `METADATA_ATTACHMENT` (`A:22`, ignored).
pub const MD_ATTACHMENT: u32 = 11;
/// `METADATA_STRINGS` (`A:22`).
pub const MD_STRINGS: u32 = 35;
/// `METADATA_GLOBAL_DECL_ATTACHMENT` (`A:23`, ignored).
pub const MD_GLOBAL_DECL_ATTACHMENT: u32 = 36;
/// `METADATA_INDEX_OFFSET` (`A:23`, ignored).
pub const MD_INDEX_OFFSET: u32 = 38;
/// `METADATA_INDEX` (`A:23`, ignored).
pub const MD_INDEX: u32 = 39;

/// `STRTAB_BLOB` (`LLVM StrtabCodes`; the AIR code reads record 0 of the
/// STRTAB block as a blob, `A:700-703`).
pub const STRTAB_BLOB: u32 = 1;

// ---------------------------------------------------------------------------
// Limits (verbatim from the C, unless marked "safety")
// ---------------------------------------------------------------------------

/// `read_block` rejects `depth > 32` (`B:176`). Top-level blocks are depth 0.
pub const MAX_BLOCK_DEPTH: u32 = 32;
/// `read_abbrev` rejects more than 65536 operands (`B:69`).
pub const MAX_ABBREV_OPERANDS: u64 = 1 << 16;
/// `info_for` refuses a 4097th block id (`B:45`).
pub const MAX_BLOCKINFO_ENTRIES: usize = 4096;
/// `push_abbrev` fails once the power-of-two capacity would exceed 2^20
/// (`B:58`), so 2^20 entries is the largest table.
pub const MAX_ABBREV_TABLE: usize = 1 << 20;
/// UNABBREV and ARRAY record counts above 2^20 are rejected (`B:123`, `B:134`).
pub const MAX_RECORD_OPERANDS: u64 = 1 << 20;
/// `u64push` growth stops above 2^22 operands (`B:108`).
pub const MAX_RECORD_OPERANDS_TOTAL: usize = 1 << 22;
/// `add_order` refuses the 2^24+1th entry (`B:167`).
pub const MAX_BLOCK_ORDER: usize = 1 << 24;
/// `add_type` refuses the 2^20+1th type (`A:43`).
pub const MAX_TYPES: usize = 1 << 20;
/// `add_md` refuses the 2^20+1th metadata entry (`A:615`).
pub const MAX_METADATA: usize = 1 << 20;
/// `MD_STRINGS` refuses a declared count above 2^20 (`A:632`).
pub const MAX_METADATA_STRINGS: u64 = 1 << 20;
/// `read_function` rejects a function type with more than 1024 parameters
/// (`A:310`).
pub const MAX_FUNCTION_PARAMS: usize = 1024;
/// GEP collects at most 64 index operands (`A:396`).
pub const MAX_GEP_INDICES: usize = 64;
/// CALL collects at most 63 operands after the callee (`A:557-558`).
pub const MAX_CALL_OPERANDS: usize = 63;
/// Safety bound: the C `ensure_value` loop has no cap and a malformed
/// relative id can make it allocate until OOM. The port rejects ids past 2^20
/// (`Error::ValueIndexTooLarge`).
pub const MAX_FUNCTION_VALUES: u32 = 1 << 20;
