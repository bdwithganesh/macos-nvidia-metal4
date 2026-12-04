//! Exact on-disk layout of the `.metallib` container and its universal (fat)
//! wrapper.
//!
//! Every constant below is copied from the read-only C sources; nothing is
//! inferred or added. Line references are to
//! `drivers/nvidia-metal-drivers-macos/NVMTLDriver/air/metallib.c` (M) and
//! `.../air/bitstream.c` (B) at the state read on 2026-11-28.

/// `MTLB` magic at file offset 0 (M:44).
pub const METALLIB_MAGIC: [u8; 4] = *b"MTLB";

/// Smallest file the plain parser accepts; the header is read up to 0x58
/// (M:44). Offsets below are absolute file offsets.
pub const METALLIB_HEADER_LEN: usize = 0x58;

/// `uint64_t` file offset of the function list, *including* its four-byte
/// count prefix (M:45 reads `le(d + 0x18, 8)`).
pub const FUNCTION_LIST_OFFSET_FIELD: usize = 0x18;

/// `uint64_t` length of the function entry region, *excluding* the four-byte
/// count prefix (M:45, and the README/AUDIT note on real fixtures).
pub const FUNCTION_LIST_LENGTH_FIELD: usize = 0x20;

/// `uint64_t` file offset of the bitcode section (M:46).
pub const BITCODE_OFFSET_FIELD: usize = 0x48;

/// `uint64_t` length of the bitcode section (M:46).
pub const BITCODE_LENGTH_FIELD: usize = 0x50;

/// The function list starts with a little-endian `uint32_t` count (M:57).
pub const COUNT_PREFIX_LEN: u64 = 4;

/// Hard cap on the declared function count (M:60, `1u << 20`).
pub const MAX_FUNCTIONS: u32 = 1 << 20;

/// Every entry starts with a little-endian `uint32_t` byte length that counts
/// the length word itself and the trailing `ENDT` word (M:69, M:73-74).
pub const ENTRY_LENGTH_LEN: usize = 4;

/// Smallest legal entry length (M:70 rejects `entry < 4`).
pub const MIN_ENTRY_LEN: u32 = 4;

/// Entry terminator (M:77, compared as four bytes).
pub const TAG_END: [u8; 4] = *b"ENDT";

/// Tag header: four ASCII bytes plus a little-endian `uint16_t` payload
/// length (M:79).
pub const TAG_HEADER_LEN: usize = 6;

/// Offset of the payload length inside a tag header (M:79).
pub const TAG_LENGTH_OFFSET: usize = 4;

/// Payload length field width (M:79 reads two bytes).
pub const TAG_LENGTH_LEN: usize = 2;

/// Function name tag (M:82).
pub const TAG_NAME: [u8; 4] = *b"NAME";

/// Function type tag; payload is one byte (M:83, `n >= 1`).
pub const TAG_TYPE: [u8; 4] = *b"TYPE";

/// Function hash tag; payload is 32 bytes (M:84, `n >= 32`).
pub const TAG_HASH: [u8; 4] = *b"HASH";

/// Module size tag; payload is a little-endian `uint64_t` (M:85, `n >= 8`).
pub const TAG_MDSZ: [u8; 4] = *b"MDSZ";

/// Module offset tag; payload is 24 bytes and the bitcode offset is the third
/// little-endian `uint64_t` (M:86, `n >= 24`, `le(v + 16, 8)`).
pub const TAG_OFFT: [u8; 4] = *b"OFFT";

/// Size of a `HASH` payload consumed by the parser (M:84).
pub const HASH_BYTES: usize = 32;

/// Size of a `MDSZ` payload required by the parser (M:85).
pub const MODULE_SIZE_TAG_BYTES: usize = 8;

/// Size of an `OFFT` payload required by the parser (M:86).
pub const MODULE_OFFSET_TAG_BYTES: usize = 24;

/// Byte offset of the bitcode offset inside an `OFFT` payload (M:86 reads
/// `v + 16`).
pub const MODULE_OFFSET_FIELD: usize = 16;

/// `mtllib_function.name` is `char[256]` and is filled with
/// `snprintf(..., "%.*s", ...)`, so at most 255 bytes are stored (M:12, M:82).
pub const MAX_NAME_BYTES: usize = 255;

/// `0xcafebabe` in big-endian order marks a universal/fat container (M:26).
pub const UNIVERSAL_MAGIC: [u8; 4] = [0xca, 0xfe, 0xba, 0xbe];

/// Universal header: magic plus a big-endian architecture count (M:26-27).
pub const UNIVERSAL_HEADER_LEN: usize = 8;

/// One universal architecture entry: cputype, cpusubtype, offset, size and
/// alignment, each a big-endian `uint32_t` (M:29-31).
pub const UNIVERSAL_ARCH_LEN: usize = 20;

/// Offset of the slice offset inside an architecture entry (M:30).
pub const UNIVERSAL_ARCH_OFFSET_FIELD: usize = 8;

/// Offset of the slice size inside an architecture entry (M:31).
pub const UNIVERSAL_ARCH_SIZE_FIELD: usize = 12;

/// The C loop stops after 4096 architecture entries (M:28, `i < 4096`).
pub const MAX_UNIVERSAL_ARCHES: u32 = 4096;

/// Safety bound on nested universal containers.
///
/// The C code recurses without a depth check; a self-referential slice
/// (`offset = 0`, `size = file length`) recurses forever. The Rust port
/// rejects the eighth nested level instead. Real containers have one level.
pub const MAX_UNIVERSAL_DEPTH: u8 = 8;

/// LLVM bitcode magic (`'B' 'C' 0xc0 0xde`) accepted as an AIR module
/// (M:15).
pub const BITCODE_MAGIC: [u8; 4] = *b"BC\xc0\xde";

/// LLVM bitcode *wrapper* magic (0x0b17c0de in little-endian byte order),
/// also accepted as an AIR module (M:16, B:244).
pub const BITCODE_WRAPPER_MAGIC: [u8; 4] = [0xde, 0xc0, 0x17, 0x0b];

/// The wrapper header is only recognised when at least this many bytes exist
/// (B:244, `len >= 20`).
pub const WRAPPER_HEADER_LEN: usize = 20;

/// Offset of the wrapped payload offset (B:245-246).
pub const WRAPPER_OFFSET_FIELD: usize = 8;

/// Offset of the wrapped payload size (B:247-248).
pub const WRAPPER_SIZE_FIELD: usize = 12;

#[inline]
pub(crate) fn le_u16(data: &[u8], at: usize) -> u16 {
    let mut b = [0u8; 2];
    b.copy_from_slice(&data[at..at + 2]);
    u16::from_le_bytes(b)
}

#[inline]
pub(crate) fn le_u32(data: &[u8], at: usize) -> u32 {
    let mut b = [0u8; 4];
    b.copy_from_slice(&data[at..at + 4]);
    u32::from_le_bytes(b)
}

#[inline]
pub(crate) fn le_u64(data: &[u8], at: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&data[at..at + 8]);
    u64::from_le_bytes(b)
}

#[inline]
pub(crate) fn be_u32(data: &[u8], at: usize) -> u32 {
    let mut b = [0u8; 4];
    b.copy_from_slice(&data[at..at + 4]);
    u32::from_be_bytes(b)
}
