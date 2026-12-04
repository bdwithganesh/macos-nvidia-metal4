//! Display-pipe policy ported from NVDisplay and the NVFramebuffer fallback.
//!
//! Sources (line ranges in `docs/PORT-nvdisplay-native.md`):
//!
//! * `NVDisplay/NVDisplayEdid.hpp` - the freestanding EDID parser.
//! * `NVDisplay/NVDisplay.cpp` - mode table, `pickDefaultModeLocked`,
//!   `getDisplayModes`/`getInformationForDisplayMode`, `setDisplayMode`, the
//!   hotplug callback and EDID callout, `setGammaTable`, `hwCursorAllowed`,
//!   `setCursorImage`, `setCursorState`, `probe`, `start`, `setDpms`.
//! * `NVDisplay/Info.plist` and `NVFramebuffer/Info.plist` - probe scores.
//! * `NVFramebuffer/NVFramebuffer.cpp` - the GOP linear-surface fallback.
//! * `NVGspControl/NVGspControl.cpp` - the `callPlatformFunction` contract for
//!   cursor, DPMS, gamma, set-mode, scaled-mode and hotplug registration, plus
//!   `gammaSet`/`gamma-status`, `displayCursor615`, `displayScaledMode615`,
//!   `displayEdid615`, `deliverHotplug` and `pollDisplayHotplug`.
//! * `NVGspCore/NVGspWindowSurface.hpp` - scan-out surface validation.
//!
//! This crate contains policy and value construction only. It never touches
//! MMIO, VRAM, AUX hardware or the GSP RPC transport; those stay behind the
//! traits in [`shim`] and are implemented by the (unwritten) kernel shim. No
//! function here proves a hardware behaviour.
//!
//! `NVDisplay` itself is an `IOFramebuffer` subclass in C++; that base class is
//! deliberately **not** ported. The crate models the decisions the subclass
//! makes and the calls it issues, not the IOKit object graph.

#![cfg_attr(not(test), no_std)]
#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod cursor;
pub mod edid;
pub mod fallback;
pub mod gamma;
pub mod hotplug;
pub mod modes;
pub mod shim;
pub mod surface;

/// Subset of `IOReturn` values the ported policy distinguishes.
///
/// The numeric values are deliberately not encoded: the shim translates to and
/// from the real `IOReturn` constants. The variants name the C++ conditions:
///
/// * `NoDevice` is `kIOReturnNoDevice`, which `dpAuxRead` returns only when RM
///   answered and the AUX transaction failed - the sole evidence of an absent
///   sink (`NVGspControl.cpp` 0.180.154).
/// * `NotReady`/`Busy` are the runtime-admission and queue-full answers; the
///   hotplug poll must treat them as "no sample", never as "unplugged".
/// * `Unsupported`/`UnsupportedMode` are what an unimplemented selector or a
///   rejected timing returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Return {
    /// Success.
    Success,
    /// The runtime or the service is not ready (transient).
    NotReady,
    /// The runtime is held by another client (transient).
    Busy,
    /// The operation is not implemented.
    Unsupported,
    /// The requested display mode/timing is not supported.
    UnsupportedMode,
    /// A caller argument failed validation.
    BadArgument,
    /// The caller is not permitted to perform the operation.
    NotPermitted,
    /// The sink did not answer (RM answered, AUX failed).
    NoDevice,
    /// An allocation failed.
    NoMemory,
    /// An I/O or transport error.
    IoError,
    /// Any other error.
    Error,
}

impl Return {
    /// `true` only for [`Return::Success`].
    pub const fn is_success(self) -> bool {
        matches!(self, Return::Success)
    }

    /// Diagnostic name for properties and logs.
    pub const fn as_str(self) -> &'static str {
        match self {
            Return::Success => "success",
            Return::NotReady => "not-ready",
            Return::Busy => "busy",
            Return::Unsupported => "unsupported",
            Return::UnsupportedMode => "unsupported-mode",
            Return::BadArgument => "bad-argument",
            Return::NotPermitted => "not-permitted",
            Return::NoDevice => "no-device",
            Return::NoMemory => "no-memory",
            Return::IoError => "io-error",
            Return::Error => "error",
        }
    }
}

/// A physical address range (BAR1, the GSP framebuffer, the scan-out aperture).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    /// First physical address.
    pub start: u64,
    /// Length in bytes.
    pub bytes: u64,
}

impl Range {
    /// Builds a range.
    pub const fn new(start: u64, bytes: u64) -> Self {
        Self { start, bytes }
    }

    /// `true` when `[offset, offset + len)` lies inside the range.
    pub fn contains(&self, offset: u64, len: u64) -> bool {
        offset
            .checked_add(len)
            .map(|end| end <= self.bytes)
            .unwrap_or(false)
    }

    /// A sub-range at `offset`, if it fits.
    pub fn subrange(&self, offset: u64, len: u64) -> Option<Range> {
        if !self.contains(offset, len) || self.start.checked_add(offset).is_none() {
            return None;
        }
        Some(Range::new(self.start + offset, len))
    }
}

/// A value published with `setProperty`.
///
/// Mirrors the subset of `OSObject` values NVDisplay writes: booleans, 32/64-bit
/// numbers, byte strings and C strings. The shim maps these to `OSBoolean`,
/// `OSNumber`, `OSData` and `OSString`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropValue<'a> {
    /// `OSBoolean`.
    Bool(bool),
    /// A 32-bit `OSNumber`.
    U32(u32),
    /// A 64-bit `OSNumber`.
    U64(u64),
    /// `OSData` over a borrowed byte slice.
    Bytes(&'a [u8]),
    /// `OSString`.
    Str(&'a str),
}

#[cfg(test)]
pub(crate) mod fixtures {
    //! Test fixtures copied into this crate (no dependency on other crates).

    /// The 256-byte BenQ PD2705U EDID read over DP AUX, copied byte for byte
    /// from `C:\hw\src\tests\nvdisplay_edid_check.cpp:12-29` via the
    /// `nvgsp-display` crate's embedded copy. `tests/data/benq_pd2705u.edid`.
    pub const BENQ_PD2705U: &[u8; 256] = include_bytes!("../tests/data/benq_pd2705u.edid");
}
