//! PCIe function-level reset versus parent-bus reset: the mode decision and the
//! preconditions, without the config-space choreography.
//!
//! Source: `NVGspControl/NVGspControl.cpp:723-739` (`flrModeByNvram`),
//! `:16919-17039` (`pciFlr`), `:17045-17152` (`pciBusReset`) and the mode use at
//! `:17423-17449`.
//!
//! The register sequence inside the two reset functions (six BAR cells, PCIe
//! Device Control, PMCSR D0, MSI address/data, the 2000 ms trigger poll, the
//! 30 x 100 ms vendor/device re-read) is config-space MMIO and stays behind
//! [`crate::hw::Pcie`]; this module carries what the state machine decides and
//! what makes the reset count as successful.

use crate::hw::HardwareReset;

/// Which reset `gpuReset()` performs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResetMechanism {
    /// `nvgsp-flr` absent or any value other than `1`/`2`: `srSuspend(true)`
    /// plus the software cold path (`:17429-17431`).
    SoftUnload,
    /// `nvgsp-flr=1`: `pciFlr()` only (`:17439-17442`).
    FunctionLevel,
    /// `nvgsp-flr=2`: parent PCI-to-PCI bridge Secondary Bus Reset only
    /// (`:17440-17442`).
    ParentBus,
}

impl ResetMechanism {
    /// A hardware reset resets GSP/SEC2 by itself, so the forced GSP unload is
    /// skipped for both (`:17433-17438`).
    ///
    /// 0.180.1: the forced unload leaves SEC2 at `0xbadf5620` (PriError) and the
    /// following cold boot cannot reset the GSP falcon, so running it before an
    /// FLR/bus reset made the reset unrecoverable.
    pub const fn runs_soft_unload(self) -> bool {
        matches!(self, ResetMechanism::SoftUnload)
    }

    /// `busOpt` — mode 2 targets the upstream bridge, mode 1 the function.
    pub const fn is_bus_reset(self) -> bool {
        matches!(self, ResetMechanism::ParentBus)
    }
}

/// `flrModeByNvram` (`:723-739`): the first byte of the `nvgsp-flr` property,
/// compared against the *characters* `'1'` and `'2'`.
pub const fn mechanism(mode_byte: u8) -> ResetMechanism {
    match mode_byte {
        b'1' => ResetMechanism::FunctionLevel,
        b'2' => ResetMechanism::ParentBus,
        _ => ResetMechanism::SoftUnload,
    }
}

/// `mode == '1' || mode == '2'` (`:17424`).
pub const fn flr_requested(mode_byte: u8) -> bool {
    !matches!(mechanism(mode_byte), ResetMechanism::SoftUnload)
}

/// Why `pciFlr()` returned `false` before touching config space (`:16920`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FlrSkip {
    /// `!pci_`.
    NoPciDevice,
    /// `!flrCapable_` — the Device Capabilities register did not advertise FLR.
    NotFlrCapable,
    /// `!pcieCapOffset_` — no PCIe capability structure was found.
    NoPcieCapability,
}

/// `pciFlr()`'s three preconditions (`:16920`).
pub const fn flr_preconditions(
    have_pci: bool,
    flr_capable: bool,
    pcie_cap_offset: u8,
) -> Result<(), FlrSkip> {
    if !have_pci {
        return Err(FlrSkip::NoPciDevice);
    }
    if !flr_capable {
        return Err(FlrSkip::NotFlrCapable);
    }
    if pcie_cap_offset == 0 {
        return Err(FlrSkip::NoPcieCapability);
    }
    Ok(())
}

/// Why `pciBusReset()` returned `false` before asserting the bridge reset
/// (`:17045-17070`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BusResetSkip {
    /// `!pci_`.
    NoPciDevice,
    /// The provider walk found no PCI device at all (`pcie-bus-reset-bridge=No`).
    NoUpstreamBridge,
    /// `configRead16(0x3E) == 0xffff` — the bridge control register is not
    /// backed by hardware.
    BridgeControlInvalid,
}

/// `pciBusReset()`'s preconditions (`:17046-17070`).
pub const fn bus_reset_preconditions(
    have_pci: bool,
    bridge_found: bool,
    bridge_ctl_valid: bool,
) -> Result<(), BusResetSkip> {
    if !have_pci {
        return Err(BusResetSkip::NoPciDevice);
    }
    if !bridge_found {
        return Err(BusResetSkip::NoUpstreamBridge);
    }
    if !bridge_ctl_valid {
        return Err(BusResetSkip::BridgeControlInvalid);
    }
    Ok(())
}

/// `const bool barOk = bar0Before && bar0After == bar0Before;` (`:17025`,
/// `:17143`).
pub const fn bar0_ok(before: u32, after: u32) -> bool {
    before != 0 && after == before
}

/// `pciFlr()`'s return (`:17038`): `done && vendor == 0x10de &&
/// nvGPUProfileSupported(device) && barOk`.
pub const fn flr_succeeded(
    done: bool,
    vendor_id: u16,
    device_supported: bool,
    bar_ok: bool,
) -> bool {
    done && vendor_id == 0x10de && device_supported && bar_ok
}

/// `pciBusReset()`'s return (`:17149`): `vendor == 0x10de &&
/// nvGPUProfileSupported(device) && barOk`.
pub const fn bus_reset_succeeded(vendor_id: u16, device_supported: bool, bar_ok: bool) -> bool {
    vendor_id == 0x10de && device_supported && bar_ok
}

/// `pciFlr()`'s "the function is back" test, folded the same way
/// [`HardwareReset::succeeded`] does.
pub const fn hardware_reset_succeeded(reset: &HardwareReset) -> bool {
    reset.succeeded()
}
