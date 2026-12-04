//! Typed rejections for the `.metallib` container parser.
//!
//! Each variant name corresponds to one C failure path. [`Display`] prints
//! the exact `snprintf` text from `metallib.c` / `bitstream.c` so a shim can
//! keep the existing log lines byte-for-byte, while the fields carry the
//! numbers the C code only formatted into those strings. Two variants are
//! additions that the C code does not have: a universal nesting bound (the C
//! recursion is unbounded) and a table-truncation split that C folds into the
//! "no AIR slice" message.
//!
//! [`Display`]: core::fmt::Display

use alloc::string::String;
use core::fmt;

/// Why a container, an entry or a bitcode image was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Fewer than [`crate::format::METALLIB_HEADER_LEN`] bytes. C reports
    /// "not a metallib" for this and for [`Error::NotMetallib`] (M:44).
    TooShort {
        /// Bytes supplied.
        len: usize,
        /// Minimum the header needs.
        minimum: usize,
    },
    /// The file is long enough but does not start with `MTLB` or the
    /// universal magic (M:44).
    NotMetallib,
    /// Every universal slice was tried and none parsed into a container whose
    /// first function carries LLVM bitcode (M:41).
    UniversalWithoutAirSlice,
    /// The big-endian architecture table claims more entries than the file
    /// holds. C stops scanning and reports "universal metallib without an
    /// AIR slice" (M:29).
    UniversalTableTruncated {
        /// Entry index that did not fit.
        index: u32,
        /// Count from the header.
        claimed: u32,
        /// File offset of the missing entry.
        offset: usize,
        /// Bytes supplied.
        len: usize,
    },
    /// More than [`crate::format::MAX_UNIVERSAL_DEPTH`] nested universal
    /// headers. Safety addition; C recurses until the stack is exhausted.
    UniversalNestingTooDeep {
        /// Depth at which the limit was hit.
        depth: u8,
    },
    /// The header's `list`/`list_len`/`bitcode`/`bitcode_len` quadruple fails
    /// the checked bounds at M:51-53.
    SectionsOutOfRange {
        /// Declared function-list offset.
        list: u64,
        /// Declared function entry-region length (count prefix excluded).
        list_len: u64,
        /// Declared bitcode section offset.
        bitcode: u64,
        /// Declared bitcode section length.
        bitcode_len: u64,
        /// Bytes supplied.
        len: usize,
    },
    /// Declared count above [`crate::format::MAX_FUNCTIONS`] (M:60).
    FunctionCountTooLarge {
        /// Count from the list prefix.
        count: u32,
    },
    /// Declared count cannot fit the declared entry region (M:61,
    /// `count > list_len / 4`).
    FunctionCountExceedsEntryRegion {
        /// Count from the list prefix.
        count: u32,
        /// Declared entry-region length.
        list_len: u64,
    },
    /// Fewer than four bytes remain for the next entry's length word (M:67).
    FunctionListTruncated {
        /// Entry index that could not be read.
        index: u32,
        /// Position of the missing length word.
        position: u64,
        /// End of the declared entry region.
        list_end: u64,
    },
    /// An entry length is below 4 or reaches past the declared entry region
    /// (M:70-71). This is the rejection the pre-0.9.25 parser wrongly raised
    /// for the last valid entry of real containers.
    FunctionEntryOutOfRange {
        /// Entry index.
        index: u32,
        /// Length word read from the container.
        entry: u32,
        /// Bytes left in the declared entry region at that position.
        remaining: u64,
    },
    /// The `MDSZ`/`OFFT` pair does not describe a range inside the bitcode
    /// section (M:90-93). Also covers a missing `OFFT` (offset stays
    /// `u64::MAX`) and a malformed tag stream that stops before it.
    BadBitcodeRange {
        /// Entry index.
        index: u32,
        /// Name decoded so far, as C prints it (`%s`).
        name: String,
        /// Declared module offset (`u64::MAX` when `OFFT` was absent).
        offset: u64,
        /// Declared module size (`0` when `MDSZ` was absent).
        size: u64,
        /// Bitcode section length.
        section_len: u64,
    },
    /// A bitcode wrapper header points outside the image (B:249).
    WrapperOutOfRange {
        /// Wrapped payload offset.
        offset: usize,
        /// Wrapped payload size.
        size: usize,
        /// Bytes supplied.
        len: usize,
    },
    /// Neither a wrapper header nor `BC 0xc0 0xde` (B:253).
    NotBitcode,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // M:41
            Self::UniversalWithoutAirSlice => {
                f.write_str("universal metallib without an AIR slice")
            }
            Self::UniversalTableTruncated { .. } => f.write_str(
                "universal metallib without an AIR slice (architecture table truncated)",
            ),
            Self::UniversalNestingTooDeep { .. } => {
                f.write_str("universal metallib nested past the depth limit")
            }
            // M:54
            Self::SectionsOutOfRange { .. } => f.write_str("metallib sections out of range"),
            // M:60
            Self::FunctionCountTooLarge { count } => {
                write!(f, "function count {count} too large")
            }
            // M:61
            Self::FunctionCountExceedsEntryRegion { .. } => {
                f.write_str("function count exceeds entry region")
            }
            // M:67
            Self::FunctionListTruncated { .. } => f.write_str("function list truncated"),
            // M:71
            Self::FunctionEntryOutOfRange { .. } => f.write_str("function entry out of range"),
            // M:92
            Self::BadBitcodeRange { name, .. } => write!(f, "{name}: bad bitcode range"),
            // B:249
            Self::WrapperOutOfRange { .. } => f.write_str("wrapper out of range"),
            // B:253
            Self::NotBitcode => f.write_str("not LLVM bitcode"),
            // M:44 and M:44 (magic)
            Self::TooShort { .. } | Self::NotMetallib => f.write_str("not a metallib"),
        }
    }
}

impl core::error::Error for Error {}
