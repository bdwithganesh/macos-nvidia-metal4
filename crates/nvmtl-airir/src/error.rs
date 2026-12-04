//! Typed rejections for the bitstream reader and the AIR module builder.
//!
//! Every `FAIL(...)` in `airir.c` and every `return -1` in `bitstream.c` has a
//! variant here. Where C formats a message, [`Display`](core::fmt::Display)
//! prints the identical `snprintf` text so a shim keeps its log lines. Where C
//! returns `-1` silently (the `read_function` guard, `add_order`, the reader
//! primitives), the variant says what happened and carries the numbers.
//!
//! A few variants are safety additions for C undefined behaviour or an
//! unbounded loop; they are marked in their doc comment and listed in
//! `docs/PORT-nvmtl-airir.md`.

use alloc::boxed::Box;
use alloc::string::String;
use core::fmt;

/// Why an AIR bitstream or module was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    // -- container framing (bitstream.c:240-292) ---------------------------
    /// Wrapper `offset + size` reaches past the input (`B:249`).
    WrapperOutOfRange {
        /// Wrapped payload offset.
        offset: u32,
        /// Wrapped payload size.
        size: u32,
        /// Bytes supplied.
        len: usize,
    },
    /// Neither a wrapper header nor `BC c0 de` (`B:253`).
    NotBitcode,
    /// A top-level abbreviation id other than `ENTER_SUBBLOCK` (`B:262-266`).
    UnexpectedTopLevelCode {
        /// Abbreviation id read.
        code: u32,
        /// Bit position after the two code bits.
        bit: usize,
    },
    /// A block body failed; C prints this context from `bc_parse` (`B:280-282`).
    MalformedBlock {
        /// Block id whose body failed.
        block: u32,
        /// Bit position where the reader stopped.
        bit: usize,
        /// Typed inner rejection.
        cause: Box<Error>,
    },
    /// More than [`crate::format::MAX_BLOCK_DEPTH`] nested blocks (`B:176`).
    BlockNestingTooDeep {
        /// Depth that was attempted.
        depth: u32,
    },
    /// A fixed or VBR read ran past the end of the stream. C sets `r->bad`
    /// and fails later (`B:8-16`).
    UnexpectedEnd {
        /// Bit position of the first missing bit.
        bit: usize,
    },
    /// A VBR width outside `1..=32` (`B:19`). Safety: the C `n == 1` case has
    /// a zero shift increment and loops forever; the port caps it at 64 chunks.
    InvalidVbrWidth {
        /// Width requested.
        width: u32,
    },
    /// A VBR value kept its continuation bit for 64 chunks (`B:22-28`).
    VbrOverflow {
        /// Width requested.
        width: u32,
    },

    // -- abbreviations and block info (bitstream.c:42-164, 206-236) --------
    /// `read_abbrev` declared more than 65536 operands (`B:69`).
    AbbrevOperandCount {
        /// Declared operand count.
        count: u64,
        /// [`crate::format::MAX_ABBREV_OPERANDS`].
        limit: u64,
    },
    /// Abbreviation operand encoding 0, 6 or 7 (`B:75-83`).
    InvalidAbbrevOpcode {
        /// Encoded value.
        code: u64,
    },
    /// A `Fixed` abbreviation width above 64 would shift by more than the
    /// word. Safety addition; C shifts by an unbounded width.
    AbbrevFixedWidth {
        /// Declared fixed width.
        width: u64,
    },
    /// The per-block abbreviation table hit
    /// [`crate::format::MAX_ABBREV_TABLE`] (`B:58`).
    AbbrevTableFull {
        /// Limit reached.
        limit: usize,
    },
    /// The BLOCKINFO registry hit
    /// [`crate::format::MAX_BLOCKINFO_ENTRIES`] (`B:45`).
    BlockInfoTableFull {
        /// Limit reached.
        limit: usize,
    },
    /// `DEFINE_ABBREV` inside BLOCKINFO before a `SETBID` record (`B:210`).
    BlockInfoSetBidMissing,
    /// An `ARRAY` abbreviation operand is the last operand (`B:132`).
    ArrayWithoutElement,
    /// Abbreviation code selects past the inherited and local tables
    /// (`B:217-222`).
    AbbrevIndexOutOfRange {
        /// Index encoded in the record code.
        index: u32,
        /// Block id being read.
        block: u32,
        /// Inherited table length.
        inherited: usize,
        /// Local table length.
        local: usize,
    },
    /// An UNABBREV or ARRAY record declared more than
    /// [`crate::format::MAX_RECORD_OPERANDS`] operands (`B:123`, `B:134`).
    RecordOperandCount {
        /// Declared count.
        count: u64,
        /// Limit.
        limit: u64,
    },
    /// The expanded record grew past
    /// [`crate::format::MAX_RECORD_OPERANDS_TOTAL`] (`B:108`).
    RecordOperandsTooMany {
        /// Limit.
        limit: usize,
    },
    /// A blob does not fit the remaining bits (`B:146`).
    BlobOutOfRange {
        /// Declared blob byte length.
        length: u64,
        /// Bit position before the blob.
        bit: usize,
        /// Bits left in the stream.
        remaining_bits: usize,
    },
    /// A block's interleaving table hit [`crate::format::MAX_BLOCK_ORDER`]
    /// (`B:167`).
    OrderTableTooLarge {
        /// Limit.
        limit: usize,
    },

    // -- module structure (airir.c:692-782) --------------------------------
    /// No child block with id [`crate::format::BLOCK_MODULE`] (`A:705`).
    NoModuleBlock,
    /// No child block with id [`crate::format::BLOCK_TYPE`] (`A:706-709`).
    NoTypeTable,
    /// A type record code the C switch does not know (`A:127-128`).
    UnsupportedTypeRecord {
        /// Record code.
        code: u32,
    },
    /// `TYPE_CODE_INTEGER` without its width (`A:96`).
    ShortIntegerType,
    /// `TYPE_CODE_POINTER` without a pointee (`A:99`).
    ShortPointerType,
    /// `TYPE_CODE_ARRAY`/`TYPE_CODE_VECTOR` with fewer than two operands
    /// (`A:107`).
    ShortArrayVectorType {
        /// Record code.
        code: u32,
    },
    /// `TYPE_CODE_FUNCTION` with fewer than two operands (`A:120`).
    ShortFunctionType,
    /// More than [`crate::format::MAX_TYPES`] types (`A:43`). Safety: the C
    /// `add_type` failure is ignored by `read_types`.
    TooManyTypes {
        /// Limit.
        limit: usize,
    },

    // -- constants (airir.c:148-213) ---------------------------------------
    /// `CONST_SETTYPE` without a type id (`A:157`).
    ShortSetType,
    /// `CONST_INTEGER` without a value (`A:162`).
    ShortIntegerConstant,
    /// `CONST_WIDE_INTEGER` without a value (`A:165`).
    ShortWideIntegerConstant,
    /// `CONST_FLOAT` without raw bits (`A:168`).
    ShortFloatConstant,
    /// `CONST_CE_CAST` with fewer than three operands (`A:180`).
    ShortCeCast,
    /// `CONST_CE_BINOP` with fewer than three operands (`A:187`).
    ShortCeBinop,

    // -- function bodies (airir.c:308-611) --------------------------------
    /// Function type index is outside the module type table (`A:309`).
    FunctionTypeOutOfRange {
        /// Type index from the module record.
        ty: u32,
        /// Module type count.
        ntypes: usize,
    },
    /// The function's type is not `AT_FUNC` (`A:310`).
    FunctionTypeNotFunction {
        /// Type index.
        ty: u32,
    },
    /// The function type has more than
    /// [`crate::format::MAX_FUNCTION_PARAMS`] parameters (`A:310`).
    FunctionTooManyParameters {
        /// Parameter count.
        count: usize,
        /// Limit.
        limit: usize,
    },
    /// A record is shorter than the C `minOps` table allows (`A:359`).
    ShortInstructionRecord {
        /// Function name, as C prints `%s`.
        function: String,
        /// Instruction record code.
        code: u32,
        /// Required operand count.
        min_ops: usize,
        /// Available operand count.
        nops: usize,
    },
    /// The C switch has no case for the record code (`A:590-591`).
    UnsupportedInstructionRecord {
        /// Function name.
        function: String,
        /// Instruction record code.
        code: u32,
    },
    /// A variable-length record ran out of operands (`A:593`).
    TruncatedInstructionRecord {
        /// Function name.
        function: String,
        /// Instruction record code.
        code: u32,
    },
    /// `GEP` had no index operands (`A:398`).
    GepWithoutIndices {
        /// Function name.
        function: String,
    },
    /// A type index is outside the table where C indexes unchecked. Safety
    /// addition; C reads out of bounds.
    TypeIndexOutOfRange {
        /// Type index.
        index: u32,
        /// Module type count.
        ntypes: usize,
    },
    /// A struct member index is outside the member list where C indexes
    /// unchecked. Safety addition.
    StructMemberOutOfRange {
        /// Struct type index.
        ty: u32,
        /// Member index.
        member: u32,
        /// Member count.
        count: usize,
    },
    /// `SWITCH` has fewer than three operands. Safety addition: the C
    /// `(r->nops - 3) / 2` underflows for one or two operands (`A:469`).
    SwitchTooFewOperands {
        /// Function name.
        function: String,
        /// Available operand count.
        nops: usize,
    },
    /// A relative value id would grow the function value table past
    /// [`crate::format::MAX_FUNCTION_VALUES`]. Safety addition: C grows
    /// without a bound (`A:236-241`).
    ValueIndexTooLarge {
        /// Requested value id.
        id: u32,
        /// Limit.
        limit: u32,
    },
    /// More `FUNCTION` blocks than non-prototype functions (`A:771`).
    MoreBodiesThanFunctions,

    // -- module records (airir.c:714-760) ----------------------------------
    /// `MODULE_CODE_VERSION` without an operand (`A:717`).
    ShortModuleVersion,
    /// Global/function record with fewer than five operands (`A:721`).
    ShortModuleRecord,
    /// Version below 2 or no STRTAB blob (`A:722`).
    OldBitcode,

    // -- metadata (airir.c:614-690) ----------------------------------------
    /// `METADATA_STRINGS` with fewer than two operands (`A:630`).
    ShortMetadataStrings,
    /// Missing blob, offset past the blob, or count above 2^20 (`A:632-633`).
    BadMetadataStrings {
        /// Declared string count.
        count: u64,
        /// Declared character offset.
        offset: u64,
        /// Blob bytes present.
        blob_len: usize,
        /// Whether a blob operand was present.
        has_blob: bool,
    },
    /// A length prefix needs a 64th bit (`A:640`).
    MetadataStringLengthOverflow,
    /// A length-prefix bit is past the blob (`A:643`).
    MetadataStringLengthOutOfRange {
        /// Bit position requested.
        bit: usize,
        /// Blob size in bits.
        bits: usize,
    },
    /// A decoded string does not fit the blob (`A:649-650`).
    MetadataStringOutOfRange {
        /// Current character offset.
        offset: usize,
        /// Decoded length.
        len: u64,
        /// Blob bytes.
        blob_len: usize,
    },
    /// `METADATA_VALUE` with fewer than two operands (`A:661`).
    ShortMetadataValue,
    /// More than [`crate::format::MAX_METADATA`] metadata entries (`A:615`).
    /// Safety: C ignores the failed `add_md` for most record kinds.
    TooManyMetadata {
        /// Limit.
        limit: usize,
    },
}

impl Error {
    /// The context block id when this is a [`Error::MalformedBlock`].
    #[must_use]
    pub fn block_id(&self) -> Option<u32> {
        match self {
            Self::MalformedBlock { block, .. } => Some(*block),
            _ => None,
        }
    }

    /// The inner rejection of a [`Error::MalformedBlock`].
    #[must_use]
    pub fn cause(&self) -> Option<&Error> {
        match self {
            Self::MalformedBlock { cause, .. } => Some(cause),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrapperOutOfRange { .. } => f.write_str("wrapper out of range"),
            Self::NotBitcode => f.write_str("not LLVM bitcode"),
            Self::UnexpectedTopLevelCode { code, bit } => {
                write!(f, "unexpected top-level code {code} at bit {bit}")
            }
            Self::MalformedBlock { block, bit, .. } => {
                write!(f, "malformed block {block} near bit {bit}")
            }
            Self::BlockNestingTooDeep { depth } => {
                write!(f, "block nesting depth {depth} exceeds 32")
            }
            Self::UnexpectedEnd { bit } => {
                write!(f, "unexpected end of bitstream at bit {bit}")
            }
            Self::InvalidVbrWidth { width } => write!(f, "invalid VBR width {width}"),
            Self::VbrOverflow { width } => {
                write!(f, "VBR value of width {width} does not terminate")
            }
            Self::AbbrevOperandCount { count, limit } => {
                write!(f, "abbreviation operand count {count} exceeds {limit}")
            }
            Self::InvalidAbbrevOpcode { code } => {
                write!(f, "invalid abbreviation operand code {code}")
            }
            Self::AbbrevFixedWidth { width } => {
                write!(f, "fixed abbreviation width {width} exceeds 64")
            }
            Self::AbbrevTableFull { limit } => {
                write!(f, "abbreviation table full at {limit} entries")
            }
            Self::BlockInfoTableFull { limit } => {
                write!(f, "block info table full at {limit} entries")
            }
            Self::BlockInfoSetBidMissing => f.write_str("DEFINE_ABBREV in BLOCKINFO before SETBID"),
            Self::ArrayWithoutElement => {
                f.write_str("ARRAY abbreviation operand without an element operand")
            }
            Self::AbbrevIndexOutOfRange {
                index,
                block,
                inherited,
                local,
            } => write!(
                f,
                "abbreviation {index} out of range in block {block} \
                 (inherited {inherited}, local {local})"
            ),
            Self::RecordOperandCount { count, limit } => {
                write!(f, "record operand count {count} exceeds {limit}")
            }
            Self::RecordOperandsTooMany { limit } => {
                write!(f, "record expanded past {limit} operands")
            }
            Self::BlobOutOfRange {
                length,
                bit,
                remaining_bits,
            } => write!(
                f,
                "blob of {length} bytes at bit {bit} exceeds {remaining_bits} remaining bits"
            ),
            Self::OrderTableTooLarge { limit } => {
                write!(f, "block order table exceeds {limit} entries")
            }

            Self::NoModuleBlock => f.write_str("no module block"),
            Self::NoTypeTable => f.write_str("no type table"),
            Self::UnsupportedTypeRecord { code } => {
                write!(f, "unknown type record {code}")
            }
            Self::ShortIntegerType => f.write_str("short integer type record"),
            Self::ShortPointerType => f.write_str("short pointer type record"),
            Self::ShortArrayVectorType { .. } => f.write_str("short array/vector type record"),
            Self::ShortFunctionType => f.write_str("short function type record"),
            Self::TooManyTypes { limit } => {
                write!(f, "type table exceeds {limit} entries")
            }

            Self::ShortSetType => f.write_str("short SETTYPE constant record"),
            Self::ShortIntegerConstant => f.write_str("short integer constant record"),
            Self::ShortWideIntegerConstant => f.write_str("short wide-integer constant record"),
            Self::ShortFloatConstant => f.write_str("short float constant record"),
            Self::ShortCeCast => f.write_str("short CE cast record"),
            Self::ShortCeBinop => f.write_str("short CE binop record"),

            Self::FunctionTypeOutOfRange { ty, ntypes } => {
                write!(f, "function type {ty} out of range ({ntypes} types)")
            }
            Self::FunctionTypeNotFunction { ty } => {
                write!(f, "function type {ty} is not a function type")
            }
            Self::FunctionTooManyParameters { count, limit } => {
                write!(f, "function type has {count} parameters (limit {limit})")
            }
            Self::ShortInstructionRecord { function, code, .. } => {
                write!(f, "{function}: truncated instruction record {code}")
            }
            Self::UnsupportedInstructionRecord { function, code } => {
                write!(f, "{function}: unsupported instruction record {code}")
            }
            Self::TruncatedInstructionRecord { function, code } => {
                write!(f, "{function}: truncated record {code}")
            }
            Self::GepWithoutIndices { function } => {
                write!(f, "{function}: GEP without index operands")
            }
            Self::TypeIndexOutOfRange { index, ntypes } => {
                write!(f, "type index {index} out of range ({ntypes} types)")
            }
            Self::StructMemberOutOfRange { ty, member, count } => write!(
                f,
                "struct type {ty} has no member {member} ({count} members)"
            ),
            Self::SwitchTooFewOperands { function, nops } => {
                write!(f, "{function}: switch record has {nops} operands (needs 3)")
            }
            Self::ValueIndexTooLarge { id, limit } => {
                write!(f, "value id {id} exceeds the function limit {limit}")
            }
            Self::MoreBodiesThanFunctions => f.write_str("more bodies than functions"),

            Self::ShortModuleVersion => f.write_str("short module version"),
            Self::ShortModuleRecord => f.write_str("short module record"),
            Self::OldBitcode => f.write_str("old bitcode (no string table)"),

            Self::ShortMetadataStrings => f.write_str("short metadata strings record"),
            Self::BadMetadataStrings { .. } => f.write_str("bad metadata strings"),
            Self::MetadataStringLengthOverflow => f.write_str("metadata string length overflow"),
            Self::MetadataStringLengthOutOfRange { .. } => {
                f.write_str("metadata string length out of range")
            }
            Self::MetadataStringOutOfRange { .. } => f.write_str("metadata string out of range"),
            Self::ShortMetadataValue => f.write_str("short metadata value record"),
            Self::TooManyMetadata { limit } => {
                write!(f, "metadata table exceeds {limit} entries")
            }
        }
    }
}

impl core::error::Error for Error {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::MalformedBlock { cause, .. } => Some(cause.as_ref()),
            _ => None,
        }
    }
}
