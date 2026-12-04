//! The `IOReturn` subset the native615 paths can produce.
//!
//! Raw values are `sys_iokit | sub_iokit_common | code` from the macOS 26 SDK
//! (`IOKit/IOReturn.h`), reproduced so callers compare against what userspace
//! sees without pulling in IOKit.

/// A failure/success code from the `kIOReturn*` family.
///
/// `PartialOrd`/`Ord` are derived for the failure-priority comparisons in
/// [`crate::gate`]; the ordering has no numeric meaning.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Return {
    /// `kIOReturnSuccess` (0). Kept last in the variants only for readability.
    Success,
    /// `kIOReturnError` - a refused control with no better code.
    Error,
    /// `kIOReturnNoMemory` - `IOMalloc`, a DMA buffer or an RM allocation.
    NoMemory,
    /// `kIOReturnNoResources` - a cancel found no pending replayable record
    /// (the work stalled without faulting: it is a hang, not a fault).
    NoResources,
    /// `kIOReturnNotPrivileged` - the maintenance channel's RAMFC is not ADMIN.
    NotPrivileged,
    /// `kIOReturnBadArgument` - every validation failure in these paths.
    BadArgument,
    /// `kIOReturnBadMessageID` - a reply/record did not decode exactly.
    BadMessageId,
    /// `kIOReturnInternalError` - a release named an object absent from the ledger.
    InternalError,
    /// `kIOReturnIOError` - a VRAM read-back disagreed, or a mapping write failed.
    IoError,
    /// `kIOReturnBusy` - another owner holds the slot/runtime.
    Busy,
    /// `kIOReturnTimeout` - a kick or fence deadline expired.
    Timeout,
    /// `kIOReturnOffline` - the reservation came from a different GPU epoch.
    Offline,
    /// `kIOReturnNotReady` - a gate is closed or a phase has not reached its step.
    NotReady,
    /// `kIOReturnNoSpace` - the VA window, leaf budget or slot array is full.
    NoSpace,
    /// `kIOReturnNotPermitted` - another process owns this runtime.
    NotPermitted,
    /// `kIOReturnNotFound` - this connection owns no client slot.
    NotFound,
    /// `kIOReturnAborted` - work was cancelled after a replayable fault.
    Aborted,
}

impl Return {
    /// Raw 32-bit value as returned through `IOExternalMethodArguments`.
    pub const fn raw(self) -> u32 {
        match self {
            Return::Success => 0,
            Return::Error => 0xe000_02bc,
            Return::NoMemory => 0xe000_02bd,
            Return::NoResources => 0xe000_02be,
            Return::NotPrivileged => 0xe000_02c1,
            Return::BadArgument => 0xe000_02c2,
            Return::BadMessageId => 0xe000_02c6,
            Return::InternalError => 0xe000_02c9,
            Return::IoError => 0xe000_02ca,
            Return::Busy => 0xe000_02d5,
            Return::Timeout => 0xe000_02d6,
            Return::Offline => 0xe000_02d7,
            Return::NotReady => 0xe000_02d8,
            Return::NoSpace => 0xe000_02db,
            Return::NotPermitted => 0xe000_02e2,
            Return::Aborted => 0xe000_02eb,
            Return::NotFound => 0xe000_02f0,
        }
    }

    /// The `kIOReturn*` symbol name.
    pub const fn name(self) -> &'static str {
        match self {
            Return::Success => "kIOReturnSuccess",
            Return::Error => "kIOReturnError",
            Return::NoMemory => "kIOReturnNoMemory",
            Return::NoResources => "kIOReturnNoResources",
            Return::NotPrivileged => "kIOReturnNotPrivileged",
            Return::BadArgument => "kIOReturnBadArgument",
            Return::BadMessageId => "kIOReturnBadMessageID",
            Return::InternalError => "kIOReturnInternalError",
            Return::IoError => "kIOReturnIOError",
            Return::Busy => "kIOReturnBusy",
            Return::Timeout => "kIOReturnTimeout",
            Return::Offline => "kIOReturnOffline",
            Return::NotReady => "kIOReturnNotReady",
            Return::NoSpace => "kIOReturnNoSpace",
            Return::NotPermitted => "kIOReturnNotPermitted",
            Return::NotFound => "kIOReturnNotFound",
            Return::Aborted => "kIOReturnAborted",
        }
    }

    /// `true` only for [`Return::Success`].
    pub const fn is_success(self) -> bool {
        matches!(self, Return::Success)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_values_match_the_sdk() {
        assert_eq!(Return::Success.raw(), 0);
        assert_eq!(Return::BadArgument.raw(), 0xe000_02c2);
        assert_eq!(Return::Busy.raw(), 0xe000_02d5);
        assert_eq!(Return::NotReady.raw(), 0xe000_02d8);
        assert_eq!(Return::NotFound.raw(), 0xe000_02f0);
        assert_eq!(Return::Aborted.raw(), 0xe000_02eb);
        assert!(!Return::Busy.is_success());
        assert!(Return::Success.is_success());
        assert_eq!(Return::Busy.name(), "kIOReturnBusy");
    }
}
