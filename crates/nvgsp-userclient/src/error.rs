//! The `IOReturn` subset that the user-client boundary can produce.
//!
//! Numeric values are the macOS 26 SDK (`IOKit/IOReturn.h`) values, i.e.
//! `sys_iokit | sub_iokit_common | code`. They are reproduced here so callers
//! and tests can compare against what userspace sees without pulling in IOKit.

/// A failure/success code from the `kIOReturn*` family.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IoReturn {
    /// `kIOReturnSuccess` (0).
    Success,
    /// `kIOReturnError`.
    Error,
    /// `kIOReturnNoMemory` - an `IOMalloc`/`IOBufferMemoryDescriptor` failed.
    NoMemory,
    /// `kIOReturnNotPrivileged` - admin-only selector or flag.
    NotPrivileged,
    /// `kIOReturnBadArgument` - every validation failure in the client.
    BadArgument,
    /// `kIOReturnExclusiveAccess` - the package was already staged.
    ExclusiveAccess,
    /// `kIOReturnUnsupported` - selector past the table, or unknown op.
    Unsupported,
    /// `kIOReturnIOError` - a descriptor read returned a short count.
    IoError,
    /// `kIOReturnBadMedia` - the staged package does not parse.
    BadMedia,
    /// `kIOReturnNotFound` - no such per-client native615 memory object.
    NotFound,
    /// `kIOReturnNotReady` - a GPU reset is running.
    NotReady,
    /// `kIOReturnOffline` - the client's reset generation is stale.
    Offline,
    /// `kIOReturnNoSpace`.
    NoSpace,
    /// `kIOReturnNotPermitted`.
    NotPermitted,
}

impl IoReturn {
    /// Raw 32-bit value as returned through `IOExternalMethodArguments`.
    pub const fn raw(self) -> u32 {
        match self {
            IoReturn::Success => 0,
            IoReturn::Error => 0xe000_02bc,
            IoReturn::NoMemory => 0xe000_02bd,
            IoReturn::NotPrivileged => 0xe000_02c1,
            IoReturn::BadArgument => 0xe000_02c2,
            IoReturn::ExclusiveAccess => 0xe000_02c5,
            IoReturn::Unsupported => 0xe000_02c7,
            IoReturn::IoError => 0xe000_02ca,
            IoReturn::BadMedia => 0xe000_02d1,
            IoReturn::NotFound => 0xe000_02f0,
            IoReturn::NotReady => 0xe000_02d8,
            IoReturn::Offline => 0xe000_02d7,
            IoReturn::NoSpace => 0xe000_02db,
            IoReturn::NotPermitted => 0xe000_02e2,
        }
    }

    /// The `kIOReturn*` symbol name.
    pub const fn name(self) -> &'static str {
        match self {
            IoReturn::Success => "kIOReturnSuccess",
            IoReturn::Error => "kIOReturnError",
            IoReturn::NoMemory => "kIOReturnNoMemory",
            IoReturn::NotPrivileged => "kIOReturnNotPrivileged",
            IoReturn::BadArgument => "kIOReturnBadArgument",
            IoReturn::ExclusiveAccess => "kIOReturnExclusiveAccess",
            IoReturn::Unsupported => "kIOReturnUnsupported",
            IoReturn::IoError => "kIOReturnIOError",
            IoReturn::BadMedia => "kIOReturnBadMedia",
            IoReturn::NotFound => "kIOReturnNotFound",
            IoReturn::NotReady => "kIOReturnNotReady",
            IoReturn::Offline => "kIOReturnOffline",
            IoReturn::NoSpace => "kIOReturnNoSpace",
            IoReturn::NotPermitted => "kIOReturnNotPermitted",
        }
    }

    /// `true` only for [`IoReturn::Success`].
    pub const fn is_success(self) -> bool {
        matches!(self, IoReturn::Success)
    }
}
