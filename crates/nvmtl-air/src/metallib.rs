//! `.metallib` container parser: universal/fat wrapper, header section table,
//! function list (count prefix + tagged entries) and module/bitcode ranges.
//!
//! # Source mapping
//!
//! * `NVMTLDriver/air/metallib.c:19-103` (`mtllib_parse`) and
//!   `metallib.h:8-22` (`MTL_FN_*`, `mtllib_function`, `mtllib`).
//! * `NVMTLDriver/air/metallib.c:14-17` (`is_bitcode`), re-exported from
//!   [`crate::bitcode`].
//!
//! The parser is zero-copy: every [`Function::module`] borrows the input
//! slice. C returned pointers into the caller's buffer with the same
//! lifetime requirement, so nothing about the ownership model changes for
//! the caller except that Rust enforces it.
//!
//! # Bounds rules preserved from the C source
//!
//! * The four-byte function count at `list` is *not* part of `list_len`
//!   (M:47-56); the entry region is `[list + 4, list + 4 + list_len)`.
//! * The declared count must fit the region (`count > list_len / 4` is
//!   rejected, M:61) and may not exceed 2^20 (M:60).
//! * Each entry length includes its own four-byte length word and the
//!   trailing `ENDT` word, and must leave at least four bytes of its region
//!   (M:66-71). The last valid entry ends exactly at
//!   `list + 4 + list_len`; that is the case the pre-0.9.25 parser wrongly
//!   rejected.
//! * `OFFT`/`MDSZ` must describe a range inside the bitcode section, with
//!   checked arithmetic on both the offset and the pointer addition
//!   (M:90-93).
//!
//! # Deliberate differences from the C implementation
//!
//! * The function table grows as entries validate instead of allocating the
//!   declared count up front (C `calloc`s up to 2^20 records before reading
//!   the first entry). No value or acceptance changes.
//! * `bitcode_len` is not narrowed to `u32` (C casts `size` to `uint32_t`
//!   at M:96 after validating it as `uint64_t`). Sizes above 4 GiB cannot be
//!   represented by the C struct field; the Rust accessor is exact.
//! * `NAME` bytes are decoded as UTF-8 lossily. C copies raw bytes and stops
//!   at the first NUL; non-UTF-8 names are the only case where `name()`
//!   could differ (real containers are ASCII).

use alloc::string::String;
use alloc::vec::Vec;

use crate::bitcode::is_bitcode;
use crate::error::Error;
use crate::format::{
    BITCODE_LENGTH_FIELD, BITCODE_OFFSET_FIELD, COUNT_PREFIX_LEN, ENTRY_LENGTH_LEN,
    FUNCTION_LIST_LENGTH_FIELD, FUNCTION_LIST_OFFSET_FIELD, HASH_BYTES, MAX_FUNCTIONS,
    MAX_NAME_BYTES, MAX_UNIVERSAL_ARCHES, MAX_UNIVERSAL_DEPTH, METALLIB_HEADER_LEN, METALLIB_MAGIC,
    MIN_ENTRY_LEN, MODULE_OFFSET_FIELD, MODULE_OFFSET_TAG_BYTES, MODULE_SIZE_TAG_BYTES, TAG_END,
    TAG_HASH, TAG_HEADER_LEN, TAG_LENGTH_OFFSET, TAG_MDSZ, TAG_NAME, TAG_OFFT, TAG_TYPE,
    UNIVERSAL_ARCH_LEN, UNIVERSAL_ARCH_OFFSET_FIELD, UNIVERSAL_ARCH_SIZE_FIELD,
    UNIVERSAL_HEADER_LEN, UNIVERSAL_MAGIC, be_u32, le_u16, le_u32, le_u64,
};

/// The `MTL_FN_*` function kind stored in the one-byte `TYPE` tag.
///
/// Values 0-6 are the C enum at `metallib.h:8-9`; anything else is exposed as
/// [`FunctionType::Other`] without inventing a meaning. This is a view of
/// [`Function::function_type`], not an extra parsed field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FunctionType {
    /// `MTL_FN_VERTEX` (0).
    Vertex,
    /// `MTL_FN_FRAGMENT` (1).
    Fragment,
    /// `MTL_FN_KERNEL` (2).
    Kernel,
    /// `MTL_FN_UNQUALIFIED` (3).
    Unqualified,
    /// `MTL_FN_VISIBLE` (4).
    Visible,
    /// `MTL_FN_EXTERN` (5).
    Extern,
    /// `MTL_FN_INTERSECTION` (6).
    Intersection,
    /// Any byte outside the C enum.
    Other(u8),
}

impl FunctionType {
    /// Maps the raw tag byte onto the C enum.
    #[must_use]
    pub const fn from_raw(raw: u8) -> Self {
        match raw {
            0 => Self::Vertex,
            1 => Self::Fragment,
            2 => Self::Kernel,
            3 => Self::Unqualified,
            4 => Self::Visible,
            5 => Self::Extern,
            6 => Self::Intersection,
            other => Self::Other(other),
        }
    }

    /// The byte stored in the container.
    #[must_use]
    pub const fn raw(self) -> u8 {
        match self {
            Self::Vertex => 0,
            Self::Fragment => 1,
            Self::Kernel => 2,
            Self::Unqualified => 3,
            Self::Visible => 4,
            Self::Extern => 5,
            Self::Intersection => 6,
            Self::Other(raw) => raw,
        }
    }

    /// Stable spelling for logs and diagnostics.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vertex => "vertex",
            Self::Fragment => "fragment",
            Self::Kernel => "kernel",
            Self::Unqualified => "unqualified",
            Self::Visible => "visible",
            Self::Extern => "extern",
            Self::Intersection => "intersection",
            Self::Other(_) => "other",
        }
    }
}

/// One function-list entry, mirroring `mtllib_function` (M:11-17).
///
/// The C struct stores `name[256]`, `type`, a bitcode pointer and length, and
/// a 32-byte hash. The Rust form stores the same values plus the two declared
/// range fields (`MDSZ` size and `OFFT` offset) that produce the pointer, so
/// callers do not have to re-read the tag stream.
#[derive(Debug, Clone)]
pub struct Function<'a> {
    name: String,
    function_type: u8,
    hash: [u8; HASH_BYTES],
    module_offset: u64,
    module_size: u64,
    module: &'a [u8],
}

impl<'a> Function<'a> {
    /// Function name after C's `"%.*s"` rules: stops at the first NUL, at most
    /// 255 bytes (M:82), lossily decoded as UTF-8.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Raw `TYPE` byte; 0 when the tag was absent (C zero-initialises).
    #[must_use]
    pub fn function_type(&self) -> u8 {
        self.function_type
    }

    /// The same byte as [`FunctionType`].
    #[must_use]
    pub fn type_kind(&self) -> FunctionType {
        FunctionType::from_raw(self.function_type)
    }

    /// The `HASH` payload; all zero when the tag was absent or shorter than
    /// 32 bytes.
    #[must_use]
    pub fn hash(&self) -> &[u8; HASH_BYTES] {
        &self.hash
    }

    /// Bitcode-section offset from the third `OFFT` word (M:86).
    #[must_use]
    pub fn module_offset(&self) -> u64 {
        self.module_offset
    }

    /// Module size from `MDSZ` (M:85).
    #[must_use]
    pub fn module_size(&self) -> u64 {
        self.module_size
    }

    /// The validated module bytes, `[bitcode + offset, bitcode + offset +
    /// size)`.
    #[must_use]
    pub fn module(&self) -> &'a [u8] {
        self.module
    }
}

/// A parsed `.metallib` container.
///
/// Holds only the function table; the module bytes borrow the input. The
/// universal wrapper is resolved during [`Metallib::parse`], so every
/// function belongs to the AIR slice the C parser would have selected.
#[derive(Debug, Clone)]
pub struct Metallib<'a> {
    functions: Vec<Function<'a>>,
}

impl<'a> Metallib<'a> {
    /// Parses a plain `MTLB` container or a `0xcafebabe` universal file.
    ///
    /// Universal files are scanned in header order; the first slice that
    /// parses and whose first function carries LLVM bitcode is returned
    /// (M:26-43). Inner parse errors are ignored, exactly like the C loop.
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        Self::parse_at(data, 0)
    }

    fn parse_at(data: &'a [u8], depth: u8) -> Result<Self, Error> {
        if data.len() >= UNIVERSAL_HEADER_LEN && data.starts_with(&UNIVERSAL_MAGIC) {
            return Self::parse_universal(data, depth);
        }
        Self::parse_plain(data)
    }

    fn parse_universal(data: &'a [u8], depth: u8) -> Result<Self, Error> {
        if depth >= MAX_UNIVERSAL_DEPTH {
            return Err(Error::UniversalNestingTooDeep { depth });
        }
        let claimed = be_u32(data, 4);
        let arches = claimed.min(MAX_UNIVERSAL_ARCHES);
        for index in 0..arches {
            let at = UNIVERSAL_HEADER_LEN + index as usize * UNIVERSAL_ARCH_LEN;
            if at + UNIVERSAL_ARCH_LEN > data.len() {
                return Err(Error::UniversalTableTruncated {
                    index,
                    claimed,
                    offset: at,
                    len: data.len(),
                });
            }
            let offset = be_u32(data, at + UNIVERSAL_ARCH_OFFSET_FIELD) as usize;
            let size = be_u32(data, at + UNIVERSAL_ARCH_SIZE_FIELD) as usize;
            // M:32: an out-of-range slice is skipped, not fatal.
            if offset > data.len() || size > data.len() - offset {
                continue;
            }
            match Self::parse_at(&data[offset..offset + size], depth + 1) {
                Ok(slice) => {
                    if slice
                        .functions
                        .first()
                        .is_some_and(|f| is_bitcode(f.module))
                    {
                        return Ok(slice);
                    }
                }
                // Safety addition: do not let a self-referential slice turn
                // into infinite recursion; C has no such bound.
                Err(Error::UniversalNestingTooDeep { depth }) => {
                    return Err(Error::UniversalNestingTooDeep { depth });
                }
                Err(_) => {}
            }
        }
        Err(Error::UniversalWithoutAirSlice)
    }

    fn parse_plain(data: &'a [u8]) -> Result<Self, Error> {
        let len = data.len();
        if len < METALLIB_HEADER_LEN {
            return Err(Error::TooShort {
                len,
                minimum: METALLIB_HEADER_LEN,
            });
        }
        if !data.starts_with(&METALLIB_MAGIC) {
            return Err(Error::NotMetallib);
        }
        let len64 = len as u64;
        let list = le_u64(data, FUNCTION_LIST_OFFSET_FIELD);
        let list_len = le_u64(data, FUNCTION_LIST_LENGTH_FIELD);
        let bitcode = le_u64(data, BITCODE_OFFSET_FIELD);
        let bitcode_len = le_u64(data, BITCODE_LENGTH_FIELD);

        // M:51-53, checked in the same order so every subtraction is guarded.
        if list > len64
            || len64 - list < COUNT_PREFIX_LEN
            || list_len > len64 - list - COUNT_PREFIX_LEN
            || bitcode > len64
            || bitcode_len > len64 - bitcode
        {
            return Err(Error::SectionsOutOfRange {
                list,
                list_len,
                bitcode,
                bitcode_len,
                len,
            });
        }

        // Every value above is now <= len, so the casts cannot truncate.
        let list = list as usize;
        let list_len = list_len as usize;
        let bitcode = bitcode as usize;
        let list_end = list + COUNT_PREFIX_LEN as usize + list_len;

        let count = le_u32(data, list);
        // M:58-61.
        if count > MAX_FUNCTIONS {
            return Err(Error::FunctionCountTooLarge { count });
        }
        if u64::from(count) > list_len as u64 / 4 {
            return Err(Error::FunctionCountExceedsEntryRegion {
                count,
                list_len: list_len as u64,
            });
        }

        let mut functions = Vec::new();
        let mut position = list + COUNT_PREFIX_LEN as usize;
        for index in 0..count {
            // M:65-68.
            if position > list_end || list_end - position < ENTRY_LENGTH_LEN {
                return Err(Error::FunctionListTruncated {
                    index,
                    position: position as u64,
                    list_end: list_end as u64,
                });
            }
            let entry = le_u32(data, position);
            let remaining = (list_end - position) as u64;
            // M:69-72: the fix for the real-container rejection is this
            // comparison against the entry region, not list + list_len.
            if entry < MIN_ENTRY_LEN || u64::from(entry) > remaining {
                return Err(Error::FunctionEntryOutOfRange {
                    index,
                    entry,
                    remaining,
                });
            }
            let end = position + entry as usize;

            let mut name = String::new();
            let mut function_type = 0u8;
            let mut hash = [0u8; HASH_BYTES];
            let mut size = 0u64;
            let mut offset = u64::MAX;

            // M:73-88: walk the tag stream inside [position + 4, end).
            let mut tag_at = position + ENTRY_LENGTH_LEN;
            while end - tag_at >= 4 {
                if data[tag_at..tag_at + 4] == TAG_END {
                    break;
                }
                if end - tag_at < TAG_HEADER_LEN {
                    break;
                }
                let payload_len = usize::from(le_u16(data, tag_at + TAG_LENGTH_OFFSET));
                let value_at = tag_at + TAG_HEADER_LEN;
                if payload_len > end - value_at {
                    break;
                }
                let value = &data[value_at..value_at + payload_len];
                if data[tag_at..tag_at + 4] == TAG_NAME {
                    name = decode_name(value);
                } else if data[tag_at..tag_at + 4] == TAG_TYPE && payload_len >= 1 {
                    function_type = value[0];
                } else if data[tag_at..tag_at + 4] == TAG_HASH && payload_len >= HASH_BYTES {
                    hash.copy_from_slice(&value[..HASH_BYTES]);
                } else if data[tag_at..tag_at + 4] == TAG_MDSZ
                    && payload_len >= MODULE_SIZE_TAG_BYTES
                {
                    size = le_u64(value, 0);
                } else if data[tag_at..tag_at + 4] == TAG_OFFT
                    && payload_len >= MODULE_OFFSET_TAG_BYTES
                {
                    offset = le_u64(value, MODULE_OFFSET_FIELD);
                }
                tag_at = value_at + payload_len;
            }
            position = end;

            // M:90-93, including the pointer-add overflow guard.
            if offset == u64::MAX || offset > bitcode_len || size > bitcode_len - offset {
                return Err(Error::BadBitcodeRange {
                    index,
                    name,
                    offset,
                    size,
                    section_len: bitcode_len,
                });
            }
            let Some(start) = bitcode.checked_add(offset as usize) else {
                return Err(Error::BadBitcodeRange {
                    index,
                    name,
                    offset,
                    size,
                    section_len: bitcode_len,
                });
            };
            let Some(module_end) = start.checked_add(size as usize) else {
                return Err(Error::BadBitcodeRange {
                    index,
                    name,
                    offset,
                    size,
                    section_len: bitcode_len,
                });
            };
            functions.push(Function {
                name,
                function_type,
                hash,
                module_offset: offset,
                module_size: size,
                module: &data[start..module_end],
            });
        }
        Ok(Self { functions })
    }

    /// The parsed function entries in declaration order.
    #[must_use]
    pub fn functions(&self) -> &[Function<'a>] {
        &self.functions
    }

    /// Number of entries (`mtllib.nfunctions`).
    #[must_use]
    pub fn len(&self) -> usize {
        self.functions.len()
    }

    /// True when the container declares no functions.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.functions.is_empty()
    }

    /// Consumes the container and returns its function table.
    #[must_use]
    pub fn into_functions(self) -> Vec<Function<'a>> {
        self.functions
    }
}

/// C's `snprintf(f->name, sizeof f->name, "%.*s", n, v)` (M:82): stop at the
/// first NUL, cap at `sizeof(name) - 1`.
fn decode_name(payload: &[u8]) -> String {
    let nul = payload
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(payload.len());
    let end = nul.min(MAX_NAME_BYTES);
    String::from_utf8_lossy(&payload[..end]).into_owned()
}
