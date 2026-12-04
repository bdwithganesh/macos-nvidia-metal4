//! Byte gates around the metallib/bitcode cache paths.
//!
//! These are the only places where `NVMTLDevice.m` / `NVMTLCompiler.m` inspect
//! container bytes without calling the parser. They are reproduced exactly:
//! no magic is required where C requires none.

use crate::format::{METALLIB_MAGIC, UNIVERSAL_MAGIC};

/// `nvSaveMetallib` gate (`NVMTLCompiler.m:1082-1090`): at least 16 bytes and
/// either `MTLB` or the universal magic. Anything else is not written to the
/// compiler cache.
#[must_use]
pub fn is_cacheable_metallib(bytes: &[u8]) -> bool {
    bytes.len() >= 16 && (bytes.starts_with(&METALLIB_MAGIC) || bytes.starts_with(&UNIVERSAL_MAGIC))
}

/// `nvSaveAir` gate (`NVMTLCompiler.m:1093-1099`): a single function's AIR is
/// written when it is at least 8 bytes. No magic check here; the parser or
/// `nakc` rejects junk later.
#[must_use]
pub fn is_cacheable_air(bytes: &[u8]) -> bool {
    bytes.len() >= 8
}

/// `nvAirFor:` bitcode path (`NVMTLDevice.m:6953-6967`): a function's own
/// `bitcodeData` is considered when it is *longer than* 8 bytes (strict
/// comparison, unlike [`is_cacheable_air`]).
#[must_use]
pub fn is_function_bitcode(bytes: &[u8]) -> bool {
    bytes.len() > 8
}
