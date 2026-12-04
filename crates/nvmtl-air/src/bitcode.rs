//! LLVM bitcode identity and wrapper header.
//!
//! `metallib.c:14-17` only checks the first four bytes of a module to decide
//! whether a universal slice carries AIR (`BC 0xc0 0xde` or the 0x0b17c0de
//! wrapper). `bitstream.c:240-256` unwraps the wrapper header before parsing
//! the bitstream proper. Both checks are pure container work; the block
//! reader that follows them is not part of this crate.

use crate::error::Error;
use crate::format::{
    BITCODE_MAGIC, BITCODE_WRAPPER_MAGIC, WRAPPER_HEADER_LEN, WRAPPER_OFFSET_FIELD,
    WRAPPER_SIZE_FIELD, le_u32,
};

/// True when `bytes` starts with either accepted AIR magic (M:14-17).
///
/// The C helper also requires at least four bytes, so a short prefix is never
/// bitcode.
#[must_use]
pub fn is_bitcode(bytes: &[u8]) -> bool {
    bytes.len() >= 4
        && (bytes.starts_with(&BITCODE_MAGIC) || bytes.starts_with(&BITCODE_WRAPPER_MAGIC))
}

/// Returns the raw LLVM bitcode inside `bytes`, unwrapping the 20-byte
/// wrapper header when present.
///
/// Mirrors `bc_parse`'s prologue (B:244-256):
///
/// * a wrapper header is only recognised when at least
///   [`WRAPPER_HEADER_LEN`] bytes exist;
/// * `offset + size` must stay inside the image;
/// * after unwrapping (or when there was no wrapper) the payload must start
///   with `BC 0xc0 0xde`.
///
/// The returned slice borrows `bytes`.
pub fn unwrap_bitcode(bytes: &[u8]) -> Result<&[u8], Error> {
    let mut data = bytes;
    if data.len() >= WRAPPER_HEADER_LEN && data.starts_with(&BITCODE_WRAPPER_MAGIC) {
        let offset = le_u32(data, WRAPPER_OFFSET_FIELD) as usize;
        let size = le_u32(data, WRAPPER_SIZE_FIELD) as usize;
        let end = offset.checked_add(size).ok_or(Error::WrapperOutOfRange {
            offset,
            size,
            len: data.len(),
        })?;
        if end > data.len() {
            return Err(Error::WrapperOutOfRange {
                offset,
                size,
                len: data.len(),
            });
        }
        data = &data[offset..end];
    }
    if data.len() < 4 || !data.starts_with(&BITCODE_MAGIC) {
        return Err(Error::NotBitcode);
    }
    Ok(data)
}
