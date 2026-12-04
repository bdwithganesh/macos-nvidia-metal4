//! `kern_return_t` / `IOReturn` values the plug-in tests, and the NVDEC client
//! open-retry policy.
//!
//! Sources: `MacOSX.sdk/System/Library/Frameworks/DriverKit.framework/Versions/A/Headers/IOReturn.h`
//! (`iokit_common_err(n) = 0xe0000000 | n`) and the C code at
//! `NVVTDecoder.cpp:80-105` (open) and `:149-165` (submit).
//!
//! The C `open()` tries `IOServiceOpen` on `NVAccelerator` first (type
//! `0x4E564750`, "NVGP"), falls back to `NVGspControl` type 0, then issues
//! selector 45 op 3 (`client open`) up to 500 times with a 20 ms sleep between
//! attempts while the kernel answers `kIOReturnBusy` (all client slots taken).
//! That is a 10 s worst case, reproduced by [`OPEN_RETRY`].

/// `typedef kern_return_t IOReturn;` — a 32-bit signed Mach return code.
pub type KernReturn = i32;

/// `KERN_SUCCESS`.
pub const KERN_SUCCESS: KernReturn = 0;
/// `KERN_FAILURE` — the value `open()` seeds `kr` with.
pub const KERN_FAILURE: KernReturn = 5;

/// `kIOReturnSuccess` (`KERN_SUCCESS`).
pub const IORETURN_SUCCESS: KernReturn = 0;
/// `kIOReturnError` — `iokit_common_err(0x2bc)`.
pub const IORETURN_ERROR: KernReturn = -536_870_212; // 0xe00002bc
/// `kIOReturnNoMemory` — `iokit_common_err(0x2bd)`.
pub const IORETURN_NO_MEMORY: KernReturn = -536_870_211; // 0xe00002bd
/// `kIOReturnExclusiveAccess` — `iokit_common_err(0x2c5)`.
pub const IORETURN_EXCLUSIVE_ACCESS: KernReturn = -536_870_203; // 0xe00002c5
/// `kIOReturnBusy` — `iokit_common_err(0x2d5)`; every NVDEC client slot is in
/// use, retry.
pub const IORETURN_BUSY: KernReturn = -536_870_187; // 0xe00002d5
/// `kIOReturnNotReady` — `iokit_common_err(0x2d8)`.
pub const IORETURN_NOT_READY: KernReturn = -536_870_184; // 0xe00002d8

/// The plug-in's client-open retry loop (`for (int i = 0; kr == kIOReturnBusy && i < 500; i++)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Number of extra attempts after the first call.
    pub attempts: u32,
    /// `usleep` between attempts.
    pub sleep_us: u32,
}

impl RetryPolicy {
    /// Worst-case wait: `attempts * sleep_us`, in nanoseconds.
    pub const fn worst_case_ns(self) -> u64 {
        self.attempts as u64 * self.sleep_us as u64 * 1_000
    }

    /// Worst-case wait in milliseconds.
    pub const fn worst_case_ms(self) -> u64 {
        self.worst_case_ns() / 1_000_000
    }
}

/// C: the literal `500` / `20000` of `NVVTDecoder.cpp:97-98`.
pub const OPEN_RETRY: RetryPolicy = RetryPolicy {
    attempts: 500,
    sleep_us: 20_000,
};

/// `kr == kIOReturnBusy`.
#[inline]
pub const fn is_busy(kr: KernReturn) -> bool {
    kr == IORETURN_BUSY
}

/// What `open()` does with one selector-45 op-3 answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAction {
    /// `kr == 0`: the client slot is ours.
    Opened,
    /// `kr == kIOReturnBusy` and attempts are left: `usleep(20000)` and retry.
    Retry,
    /// Any other error, or the retry budget is exhausted: give up and answer
    /// `kVTVideoDecoderNotAvailableNowErr`.
    GiveUp,
}

/// Pure form of the retry loop body: `attempt` counts calls already made.
pub fn open_action(kr: KernReturn, attempt: u32) -> OpenAction {
    if kr == IORETURN_SUCCESS {
        OpenAction::Opened
    } else if is_busy(kr) && attempt < OPEN_RETRY.attempts {
        OpenAction::Retry
    } else {
        OpenAction::GiveUp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioreturn_encoding() {
        // iokit_common_err(n) = 0xe0000000 | n, as a signed 32-bit value.
        for (value, n) in [
            (IORETURN_ERROR, 0x2bcu32),
            (IORETURN_NO_MEMORY, 0x2bdu32),
            (IORETURN_EXCLUSIVE_ACCESS, 0x2c5u32),
            (IORETURN_BUSY, 0x2d5u32),
            (IORETURN_NOT_READY, 0x2d8u32),
        ] {
            assert_eq!(value as u32, 0xe000_0000 | n);
        }
        assert_ne!(IORETURN_BUSY, KERN_FAILURE);
    }

    #[test]
    fn retry_budget_is_ten_seconds() {
        assert_eq!(OPEN_RETRY.worst_case_ms(), 10_000);
        assert_eq!(OPEN_RETRY.worst_case_ns(), 10_000_000_000);
    }

    #[test]
    fn open_action_table() {
        assert_eq!(open_action(KERN_SUCCESS, 0), OpenAction::Opened);
        assert_eq!(open_action(IORETURN_BUSY, 0), OpenAction::Retry);
        assert_eq!(open_action(IORETURN_BUSY, 499), OpenAction::Retry);
        assert_eq!(open_action(IORETURN_BUSY, 500), OpenAction::GiveUp);
        assert_eq!(open_action(IORETURN_NOT_READY, 0), OpenAction::GiveUp);
        assert_eq!(open_action(KERN_FAILURE, 3), OpenAction::GiveUp);
    }
}
