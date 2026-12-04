//! `MTLGPUFamily` values used by the driver and their classification.
//!
//! Raw values are copied from `NVMTLFamilyGate.h:26-36`; the names are the same
//! strings `nvMTLFamilyName()` returns (`NVMTLFamilyGate.h:70-84`).
//!
//! Only families the driver source names get a variant. Apple's enum also has
//! `Apple2`..`Apple8` at the contiguous raw values 1002..1008, but the driver
//! never names them (it only compares against `NVMTLFamilyApple1` and
//! `NVMTLFamilyApple9`), so this crate does not invent variants for them.
//! [`is_apple_raw`] still classifies the whole 1001..=1009 block, and every
//! predicate in the crate refuses it.

use core::fmt;

/// First raw value of Apple's `MTLGPUFamilyApple*` block (`NVMTLFamilyApple1`).
pub const APPLE_FIRST_RAW: u32 = 1001;
/// Last raw value of Apple's `MTLGPUFamilyApple*` block (`NVMTLFamilyApple9`).
pub const APPLE_LAST_RAW: u32 = 1009;

/// `MTLGPUFamily` value as passed to `-[MTLDevice supportsFamily:]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u32)]
pub enum GpuFamily {
    /// `NVMTLFamilyApple1` (1001): Apple1 GPU family. Never advertised.
    Apple1 = 1001,
    /// `NVMTLFamilyApple9` (1009): Apple9 GPU family. Never advertised.
    Apple9 = 1009,
    /// `NVMTLFamilyMac1` (2001): macOS GPU family 1.
    Mac1 = 2001,
    /// `NVMTLFamilyMac2` (2002): macOS GPU family 2.
    Mac2 = 2002,
    /// `NVMTLFamilyCommon1` (3001): common GPU family 1.
    Common1 = 3001,
    /// `NVMTLFamilyCommon2` (3002): common GPU family 2.
    Common2 = 3002,
    /// `NVMTLFamilyCommon3` (3003): common GPU family 3.
    Common3 = 3003,
    /// `NVMTLFamilyMetal3` (5001): Metal 3 mesh/tessellation family.
    Metal3 = 5001,
    /// `NVMTLFamilyMetal4` (5002): Metal 4 family.
    Metal4 = 5002,
}

/// Every family the driver source names, in raw-value order.
pub const ALL_FAMILIES: [GpuFamily; 9] = [
    GpuFamily::Apple1,
    GpuFamily::Apple9,
    GpuFamily::Mac1,
    GpuFamily::Mac2,
    GpuFamily::Common1,
    GpuFamily::Common2,
    GpuFamily::Common3,
    GpuFamily::Metal3,
    GpuFamily::Metal4,
];

/// The native baseline from `nvMTLFamilyBaseline()` (`NVMTLFamilyGate.h:48-55`).
///
/// `Mac1` was added in 0.9.56: every Mac2 GPU is also a Mac1 GPU and Metal's API
/// validation checks Mac1 for non-uniform dispatch and sampler compare.
pub const BASELINE_FAMILIES: [GpuFamily; 5] = [
    GpuFamily::Mac1,
    GpuFamily::Mac2,
    GpuFamily::Common1,
    GpuFamily::Common2,
    GpuFamily::Common3,
];

/// The families that can ever appear in an advertised set.
///
/// Apple families are absent by construction, which makes "no Apple family is
/// ever advertised" a property of the type instead of a runtime check.
pub const ADVERTISABLE_FAMILIES: [GpuFamily; 7] = [
    GpuFamily::Mac1,
    GpuFamily::Mac2,
    GpuFamily::Common1,
    GpuFamily::Common2,
    GpuFamily::Common3,
    GpuFamily::Metal3,
    GpuFamily::Metal4,
];

/// `true` for the raw values of Apple's `MTLGPUFamilyApple1`..`Apple9`.
pub const fn is_apple_raw(raw: u32) -> bool {
    raw >= APPLE_FIRST_RAW && raw <= APPLE_LAST_RAW
}

/// `nvMTLFamilyName()`: the display name of a raw family value.
///
/// Unknown values return `"unknown"`, exactly like the C helper.
pub const fn family_name(raw: u32) -> &'static str {
    match raw {
        1001 => "Apple1",
        1009 => "Apple9",
        2001 => "Mac1",
        2002 => "Mac2",
        3001 => "Common1",
        3002 => "Common2",
        3003 => "Common3",
        5001 => "Metal3",
        5002 => "Metal4",
        _ => "unknown",
    }
}

impl GpuFamily {
    /// Raw `MTLGPUFamily` value.
    pub const fn raw(self) -> u32 {
        self as u32
    }

    /// `nvMTLFamilyName()` for this family.
    pub const fn name(self) -> &'static str {
        family_name(self.raw())
    }

    /// Index in [`ALL_FAMILIES`].
    pub const fn index(self) -> usize {
        match self {
            Self::Apple1 => 0,
            Self::Apple9 => 1,
            Self::Mac1 => 2,
            Self::Mac2 => 3,
            Self::Common1 => 4,
            Self::Common2 => 5,
            Self::Common3 => 6,
            Self::Metal3 => 7,
            Self::Metal4 => 8,
        }
    }

    /// Index in [`ADVERTISABLE_FAMILIES`], or `None` for an Apple family.
    pub const fn advertised_index(self) -> Option<usize> {
        match self {
            Self::Mac1 => Some(0),
            Self::Mac2 => Some(1),
            Self::Common1 => Some(2),
            Self::Common2 => Some(3),
            Self::Common3 => Some(4),
            Self::Metal3 => Some(5),
            Self::Metal4 => Some(6),
            Self::Apple1 | Self::Apple9 => None,
        }
    }

    /// `true` for Apple1/Apple9. Apple2..Apple8 are only reachable by raw value.
    pub const fn is_apple(self) -> bool {
        is_apple_raw(self.raw())
    }

    /// `nvMTLFamilyBaseline()`: Mac1, Mac2 and Common1..Common3.
    pub const fn is_baseline(self) -> bool {
        match self {
            Self::Mac1 | Self::Mac2 | Self::Common1 | Self::Common2 | Self::Common3 => true,
            Self::Apple1 | Self::Apple9 | Self::Metal3 | Self::Metal4 => false,
        }
    }

    /// `true` for the two gated families.
    pub const fn is_metal(self) -> bool {
        matches!(self, Self::Metal3 | Self::Metal4)
    }

    /// Named family for a raw `MTLGPUFamily` value, if the driver names it.
    pub const fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            1001 => Some(Self::Apple1),
            1009 => Some(Self::Apple9),
            2001 => Some(Self::Mac1),
            2002 => Some(Self::Mac2),
            3001 => Some(Self::Common1),
            3002 => Some(Self::Common2),
            3003 => Some(Self::Common3),
            5001 => Some(Self::Metal3),
            5002 => Some(Self::Metal4),
            _ => None,
        }
    }
}

impl fmt::Display for GpuFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
