//! The advertised family set.
//!
//! [`decide`] is the pure form of `-[NVMTLDevice supportsFamily:]`
//! (`NVMTLDevice.m:6189-6210`) plus the gate resolution in
//! `nvMTLGateFamilyInputs()` (`NVMTL4.m:103-115`).
//!
//! The device method has three layers and they do not agree on every family:
//!
//! 1. Apple1/Apple9 are refused before the base class is asked
//!    (`NVMTLDevice.m:6197-6198`); the header says all Apple families are.
//! 2. Mac1 answers YES unless the paravirt profile is active, then falls
//!    through to the profile check (`NVMTLDevice.m:6199`);
//! 3. baseline families come from the base class, then from
//!    `nvMTLFamilyAllowed()`; the paravirt profile suppresses that fallback
//!    (`NVMTLDevice.m:6205-6209`).
//!
//! Metal3/Metal4 are decided by the gate alone, *before* the profile check, so
//! a paravirt-profile process can still opt into them.
//!
//! The Apple2..Apple8 hole in layer 1 is a real source finding; it is recorded
//! in `docs/PORT-nvmtl-caps.md` §5.2 and refused here by construction.

use core::fmt;

use crate::family::{ADVERTISABLE_FAMILIES, GpuFamily};
use crate::gates::{FamilyGates, NvramReceipts, PerProcessFlags};

/// A set of families the device advertises.
///
/// The backing storage only has slots for [`ADVERTISABLE_FAMILIES`], so an
/// Apple family cannot be represented even by accident.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct AdvertisedFamilies {
    bits: u8,
}

impl AdvertisedFamilies {
    /// Nothing advertised (no device, or every gate closed).
    pub const EMPTY: Self = Self { bits: 0 };

    fn insert(&mut self, family: GpuFamily) {
        if let Some(index) = family.advertised_index() {
            self.bits |= 1 << index;
        }
    }

    /// `true` when `family` is advertised. Always `false` for Apple families.
    pub const fn contains(self, family: GpuFamily) -> bool {
        match family.advertised_index() {
            Some(index) => self.bits & (1 << index) != 0,
            None => false,
        }
    }

    /// Raw-value form of [`Self::contains`]. Unknown values are `false`.
    pub const fn supports_family_raw(self, raw: u32) -> bool {
        match GpuFamily::from_raw(raw) {
            Some(family) => self.contains(family),
            None => false,
        }
    }

    /// The advertised families in raw-value order.
    pub fn iter(self) -> impl Iterator<Item = GpuFamily> {
        ADVERTISABLE_FAMILIES
            .into_iter()
            .filter(move |family| self.contains(*family))
    }

    /// Number of advertised families.
    pub const fn len(self) -> usize {
        self.bits.count_ones() as usize
    }

    /// `true` when no family is advertised.
    pub const fn is_empty(self) -> bool {
        self.bits == 0
    }

    /// The advertised families as a `Vec`, in raw-value order.
    pub fn to_vec(self) -> Vec<GpuFamily> {
        self.iter().collect()
    }
}

impl fmt::Display for AdvertisedFamilies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for family in self.iter() {
            if !first {
                f.write_str(" ")?;
            }
            first = false;
            f.write_str(family.name())?;
        }
        Ok(())
    }
}

impl fmt::Debug for AdvertisedFamilies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AdvertisedFamilies({self})")
    }
}

/// Advertise the families for one process.
///
/// Inputs are the three the driver has at decision time: whether a device
/// exists, the per-process flags, and the NVRAM receipts. The gates are
/// resolved exactly like `nvMTLGateFamilyInputs()` (`NVMTL4.m:103-115`), which
/// means a valid system receipt turns its family on without an environment
/// variable. See [`decide_per_process`] for the receipt-blind view.
pub fn decide(
    device_present: bool,
    flags: &PerProcessFlags,
    receipts: &NvramReceipts,
) -> AdvertisedFamilies {
    decide_with_gates(
        device_present,
        FamilyGates::from_sources(flags, receipts),
        flags.is_paravirt(),
    )
}

/// Advertise the families from per-process flags alone.
///
/// This entry point has no receipt input at all, so a system-wide receipt can
/// never add a family to the result. It is the strict view the porting brief
/// asks for; the shipping driver uses [`decide`], where receipts are an opt-in
/// channel by design (`NVMTL4.m:107-112`).
pub fn decide_per_process(device_present: bool, flags: &PerProcessFlags) -> AdvertisedFamilies {
    decide_with_gates(
        device_present,
        FamilyGates::from_process_only(flags),
        flags.is_paravirt(),
    )
}

/// Advertise from an already-resolved gate set.
///
/// `paravirt_profile` is `NVMTL_FEATURE_PROFILE == 0x2710`: baseline families
/// are refused, while Metal3/Metal4 keep their gate answers.
pub fn decide_with_gates(
    device_present: bool,
    gates: FamilyGates,
    paravirt_profile: bool,
) -> AdvertisedFamilies {
    if !device_present {
        return AdvertisedFamilies::EMPTY;
    }
    let mut advertised = AdvertisedFamilies::EMPTY;
    if !paravirt_profile {
        for family in crate::family::BASELINE_FAMILIES {
            advertised.insert(family);
        }
    }
    // `nvMTLFamilyAllowed()` decides the two gated families only; the
    // `allowed` call also re-checks the baseline, which is already inserted.
    if gates.allowed(GpuFamily::Metal3) {
        advertised.insert(GpuFamily::Metal3);
    }
    if gates.allowed(GpuFamily::Metal4) {
        advertised.insert(GpuFamily::Metal4);
    }
    advertised
}
