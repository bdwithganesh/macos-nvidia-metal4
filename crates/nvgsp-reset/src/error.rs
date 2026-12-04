//! The `IOReturn` subset the reset/S3 paths produce.
//!
//! Values are the macOS 26 SDK (`IOKit/IOReturn.h`) `sys_iokit |
//! sub_iokit_common | code` values, so a test can compare against what
//! userspace sees without linking IOKit.

/// A result code from the `kIOReturn*` family.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum IoReturn {
    /// `kIOReturnSuccess` (0).
    #[default]
    Success,
    /// `kIOReturnNoMemory` — a staging buffer allocation failed
    /// (`NVGspControl.cpp:16609`, `:16735`).
    NoMemory,
    /// `kIOReturnNoResources` — BAR0 mapping failed or the deferred resume could
    /// not be queued (`:16727`, `:17467`).
    NoResources,
    /// `kIOReturnBadArgument`.
    BadArgument,
    /// `kIOReturnUnsupported` — `clientChannelOpen` outside the allowed
    /// generation (`:17736`).
    Unsupported,
    /// `kIOReturnIOError` — SEC2/booter unload or FBSR failed
    /// (`:16659`, `:16824`).
    IoError,
    /// `kIOReturnNotReady` — `srResume` without a suspended GSP (`:16828`).
    NotReady,
    /// `kIOReturnBusy` — a reset is already running or native615 owns the GPU
    /// (`:17393`, `:16601`).
    Busy,
    /// `kIOReturnTimeout` — the GSP mailbox never reached 0x80000000
    /// (`:16699`).
    Timeout,
    /// `kIOReturnOffline` — the caller's reset generation is stale.
    Offline,
}

impl IoReturn {
    /// Raw 32-bit value as returned through `IOExternalMethodArguments`.
    pub const fn raw(self) -> u32 {
        match self {
            IoReturn::Success => 0,
            IoReturn::NoMemory => 0xe000_02bd,
            IoReturn::NoResources => 0xe000_02be,
            IoReturn::BadArgument => 0xe000_02c2,
            IoReturn::Unsupported => 0xe000_02c7,
            IoReturn::IoError => 0xe000_02ca,
            IoReturn::Busy => 0xe000_02d5,
            IoReturn::Timeout => 0xe000_02d6,
            IoReturn::Offline => 0xe000_02d7,
            IoReturn::NotReady => 0xe000_02d8,
        }
    }

    /// The `kIOReturn*` symbol name.
    pub const fn name(self) -> &'static str {
        match self {
            IoReturn::Success => "kIOReturnSuccess",
            IoReturn::NoMemory => "kIOReturnNoMemory",
            IoReturn::NoResources => "kIOReturnNoResources",
            IoReturn::BadArgument => "kIOReturnBadArgument",
            IoReturn::Unsupported => "kIOReturnUnsupported",
            IoReturn::IoError => "kIOReturnIOError",
            IoReturn::NotReady => "kIOReturnNotReady",
            IoReturn::Busy => "kIOReturnBusy",
            IoReturn::Timeout => "kIOReturnTimeout",
            IoReturn::Offline => "kIOReturnOffline",
        }
    }

    /// `true` only for [`IoReturn::Success`].
    pub const fn is_success(self) -> bool {
        matches!(self, IoReturn::Success)
    }
}
