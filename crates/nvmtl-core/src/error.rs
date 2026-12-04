//! Crate-level error type and the static error tables.
//!
//! The driver reports failures through `NSError` domains and `NSLog`
//! strings. Only the fixed parts of those messages are part of the contract:
//! the domain, the numeric code, and the literal text the tests can compare
//! against. Dynamic parts (a function name, a byte count) are carried by the
//! enum payloads in the modules that own them.

use core::fmt;

/// One row of a driver `NSError` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ErrorSpec {
    pub domain: &'static str,
    pub code: i32,
    pub message: &'static str,
}

/// `MTLBinaryArchiveDomain` (`NVMTLDevice.m:1138-1141`).
pub const MTL_BINARY_ARCHIVE_DOMAIN: &str = "MTLBinaryArchiveDomain";
/// `NVMTL4ErrorDomain` (`NVMTL4.m:121-138`).
pub const NVMTL4_ERROR_DOMAIN: &str = "NVMTL4ErrorDomain";
/// `MTLCounterErrorDomain` (Apple's domain used by the counter descriptor).
pub const MTL_COUNTER_ERROR_DOMAIN: &str = "MTLCounterErrorDomain";
/// `MTLBinaryArchiveDomain` codes the driver writes.
pub const ARCHIVE_ERR_IO: i32 = 1;
pub const ARCHIVE_ERR_DESCRIPTOR: i32 = 3;
pub const ARCHIVE_ERR_ENCODE: i32 = 4;
/// `NVMTL4ErrorDomain` codes the driver writes.
pub const MTL4_ERR_DISABLED: i32 = 1;
pub const MTL4_ERR_UNSUPPORTED: i32 = 2;
pub const MTL4_ERR_BAD_DESCRIPTOR: i32 = 4;

/// Fixed `MTLBinaryArchiveDomain` rows. The descriptor message is a template
/// (`NVMTLDriver: pipeline descriptor has no function`); see
/// [`ErrorSpec::message`].
pub const ARCHIVE_ERRORS: &[ErrorSpec] = &[
    ErrorSpec {
        domain: MTL_BINARY_ARCHIVE_DOMAIN,
        code: ARCHIVE_ERR_IO,
        message: "cannot read binary archive",
    },
    ErrorSpec {
        domain: MTL_BINARY_ARCHIVE_DOMAIN,
        code: ARCHIVE_ERR_IO,
        message: "invalid binary archive",
    },
    ErrorSpec {
        domain: MTL_BINARY_ARCHIVE_DOMAIN,
        code: ARCHIVE_ERR_IO,
        message: "unsupported binary archive format",
    },
    ErrorSpec {
        domain: MTL_BINARY_ARCHIVE_DOMAIN,
        code: ARCHIVE_ERR_DESCRIPTOR,
        message: "pipeline descriptor has no function",
    },
    ErrorSpec {
        domain: MTL_BINARY_ARCHIVE_DOMAIN,
        code: ARCHIVE_ERR_ENCODE,
        message: "cannot encode binary archive",
    },
];

/// Fixed `NVMTL4ErrorDomain` rows (`NVMTL4.m:121-138`).
pub const MTL4_ERRORS: &[ErrorSpec] = &[
    ErrorSpec {
        domain: NVMTL4_ERROR_DOMAIN,
        code: MTL4_ERR_DISABLED,
        message: "Metal 4 is disabled; set NVMTL_METAL4=1 for this process or \
                  nvram nvmtl-metal4=1 after mtl4_conformance.sh passes",
    },
    ErrorSpec {
        domain: NVMTL4_ERROR_DOMAIN,
        code: MTL4_ERR_UNSUPPORTED,
        message: "Metal 4 %@ is not implemented by NVMTLDriver",
    },
    ErrorSpec {
        domain: NVMTL4_ERROR_DOMAIN,
        code: MTL4_ERR_BAD_DESCRIPTOR,
        message: "Metal 4 %@ descriptor is invalid or incomplete",
    },
];

/// `MTLCounterSampleBufferError` values (Metal `MTLCounters.h:215-219`).
pub const COUNTER_ERR_OUT_OF_MEMORY: i32 = 0;
pub const COUNTER_ERR_INVALID: i32 = 1;
pub const COUNTER_ERR_INTERNAL: i32 = 2;

/// Errors from the crate, one variant per source module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Cache(crate::cache::CacheError),
    Limit(crate::limits::LimitError),
    Method(crate::method::MethodError),
    Push(crate::push::PushError),
    Gsp(crate::gsp::GspError),
    Descriptor(crate::nv4::Mtl4Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Cache(e) => e.fmt(f),
            Error::Limit(e) => e.fmt(f),
            Error::Method(e) => e.fmt(f),
            Error::Push(e) => e.fmt(f),
            Error::Gsp(e) => e.fmt(f),
            Error::Descriptor(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<crate::cache::CacheError> for Error {
    fn from(e: crate::cache::CacheError) -> Self {
        Error::Cache(e)
    }
}
impl From<crate::limits::LimitError> for Error {
    fn from(e: crate::limits::LimitError) -> Self {
        Error::Limit(e)
    }
}
impl From<crate::method::MethodError> for Error {
    fn from(e: crate::method::MethodError) -> Self {
        Error::Method(e)
    }
}
impl From<crate::push::PushError> for Error {
    fn from(e: crate::push::PushError) -> Self {
        Error::Push(e)
    }
}
impl From<crate::gsp::GspError> for Error {
    fn from(e: crate::gsp::GspError) -> Self {
        Error::Gsp(e)
    }
}
impl From<crate::nv4::Mtl4Error> for Error {
    fn from(e: crate::nv4::Mtl4Error) -> Self {
        Error::Descriptor(e)
    }
}
