//! Every string literal the two probe sources contain, classified.
//!
//! The table is not hand-maintained prose: `tests/keys_scan.rs` re-extracts
//! the literals from the C++ files (comment-aware) and fails when this
//! module and the sources disagree in either direction. The committed
//! fixture under `tests/fixtures/` keeps the same check running on a host
//! that does not have the source export.
//!
//! The runtime key names are part of the observable contract (`ioreg -l`),
//! so a rename here is a behaviour change, not a refactor.

use crate::props::Width;

/// One published property and the size argument the source passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropertyKey {
    pub key: &'static str,
    pub width: Width,
}

/// Every property key written by `NVFBProbe.cpp` / `NVMSIProbe.cpp`.
///
/// `NVMSIProbe-spec%u` is the `snprintf` template; the four indexed keys it
/// produces are resolved by [`property_width`].
pub const PROPERTY_KEYS: &[PropertyKey] = &[
    PropertyKey {
        key: "NVFBProbe-DMA-first-bus",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVFBProbe-DMA-last-bus",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVFBProbe-DMA-scatter-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-DMA-small-bus",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVFBProbe-DMA-small-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-attempted",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-bus-master",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-bus-master-before",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-bus-master-restored",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-cpuctl",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-dma-failure",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-dma-transfers",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-execute-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-frts-offset",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-layout-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-mailbox0",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-mailbox1",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-scratch",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-stage-bus",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-stage-bytes",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-stage-failure",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-stage-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-vbios-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-wpr2-hi",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-FWSEC-wpr2-lo",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-booter-bus",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-booter-stage-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-bootvec",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-brom-engine-mask",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-brom-modsel",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-brom-paraaddr0",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-brom-ucode-id",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-dmactl",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-dmatrfcmd",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-engine",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-falcon-cpuctl",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-falcon-rm",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-fbif-ctl",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-fbif-transcfg0",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-firmware-stage-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-frts-scratch",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-hwcfg2",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-init-stage-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-libos-args-bus",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-mailbox0",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-mailbox1",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-metadata-bus",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-package-bytes",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-package-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-after-cpuctl",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-after-hwcfg2",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-attempted",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-bcr-after",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-bcr-before",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-before-cpuctl",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-before-hwcfg2",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-falcon-rm",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-identity-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-reset-switch-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-resource-attempted",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-resource-bytes",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-resource-request",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-resource-result",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-resource-tag",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-riscv-bcr",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-stage-attempted",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-stage-layout-ok",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-ucode9-fuse-raw",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-GSP-ucode9-fuse-version",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-SEC2-ucode3-fuse-raw",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-SEC2-ucode3-fuse-version",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-VBIOS",
        width: Width::Bytes(1048576),
    },
    PropertyKey {
        key: "NVFBProbe-VBIOS-images",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-VBIOS-size",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-VBIOS-standard-chain-size",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVFBProbe-VBIOS-valid",
        width: Width::Bool,
    },
    PropertyKey {
        key: "NVMSIProbe-addr-hi",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVMSIProbe-addr-lo",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVMSIProbe-cap",
        width: Width::U8,
    },
    PropertyKey {
        key: "NVMSIProbe-command",
        width: Width::U16,
    },
    PropertyKey {
        key: "NVMSIProbe-ctrl",
        width: Width::U16,
    },
    PropertyKey {
        key: "NVMSIProbe-data",
        width: Width::U16,
    },
    PropertyKey {
        key: "NVMSIProbe-spec%u",
        width: Width::U64,
    },
    PropertyKey {
        key: "NVMSIProbe-spec-count",
        width: Width::U32,
    },
    PropertyKey {
        key: "NVMSIProbe-vendor-device",
        width: Width::U32,
    },
];

/// Width of a key the probes publish, including the indexed specifier keys.
pub fn property_width(key: &str) -> Option<Width> {
    if let Some(entry) = PROPERTY_KEYS.iter().find(|entry| entry.key == key) {
        return Some(entry.width);
    }
    let suffix = key.strip_prefix("NVMSIProbe-spec")?;
    if !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(Width::U64);
    }
    None
}

/// `IOLog` format strings, exactly as they appear in the sources.
pub const LOG_LITERALS: &[&str] = &[
    "NVFBProbe: ==== begin ==== vendor=%04x device=%04x class=%06x\\n",
    "NVFBProbe: BAR%d reg=0x%02x phys=0x%llx len=0x%llx%s\\n",
    "NVFBProbe: BAR0 map unavailable; register survey skipped\\n",
    "NVFBProbe: BOOT0=0x%08x BOOT42=0x%08x arch=0x%x impl=0x%x\\n",
    "NVFBProbe: DMA-map small=%u addr=0x%llx scatter=%u pages=%u first=0x%llx last=0x%llx\\n",
    "NVFBProbe: FWSEC vbios=%u layout=%u reset=%u busmaster=%u/%u/%u ",
    "NVFBProbe: GSP RISC-V CPUCTL=0x%08x\\n",
    "NVFBProbe: GSP reset-only before hwcfg2=0x%08x cpuctl=0x%08x ",
    "NVFBProbe: PROM did not contain a valid PCI ROM chain\\n",
    "NVFBProbe: SEC2 ucode3 fuse raw=0x%08x version=%u\\n",
    "NVFBProbe: WPR2 lo=0x%08x hi=0x%08x enabled=%u\\n",
    "NVFBProbe: captured VBIOS bytes=%lu standard-chain=%lu images=%u\\n",
    "NVFBProbe: cmd=0x%04x  ==== end ==== declining attachment\\n",
    "NVFBProbe: console base=0x%llx %lux%lu depth=%lu rowBytes=%lu\\n",
    "NVFBProbe: head%u state=0x%08x mode=%u\\n",
    "NVFBProbe: no platform expert\\n",
    "NVFBProbe: usable-FB=%u MiB VGA-workspace-reg=0x%08x valid=%u offset=0x%llx\\n",
    "NVMSIProbe %s: cap=0x%x ctrl=0x%x addr=%08x%08x data=0x%x cmd=0x%x\\n",
    "after hwcfg2=0x%08x cpuctl=0x%08x bcr=0x%08x rm=0x%08x ok=%u\\n",
    "stage=%u execute=%u dma=%u scratch=0x%08x wpr2=%08x:%08x\\n",
];

/// Boot arguments parsed by `PE_parse_boot_argn` in `NVFBProbe.cpp`.
pub const BOOT_ARGUMENTS: &[&str] = &["nvgspfwsec", "nvgspreset", "nvgspresource", "nvgspstage"];

/// Properties read from the provider, not written by the probe.
pub const EXTERNAL_PROPERTY_NAMES: &[&str] = &["IOInterruptSpecifiers"];

/// Header paths, identifiers and file names.
pub const OTHER_LITERALS: &[&str] = &[
    "",
    "   <== CONSOLE IS HERE",
    "../NVGspCore/NVGspBooterStaging.hpp",
    "../NVGspCore/NVGspDmaBuffer.hpp",
    "../NVGspCore/NVGspFalcon.hpp",
    "../NVGspCore/NVGspFbLayout.hpp",
    "../NVGspCore/NVGspFwsecStaging.hpp",
    "../NVGspCore/NVGspInit.hpp",
    "../NVGspCore/NVGspPackage.hpp",
    "../NVGspCore/NVGspStaging.hpp",
    "../NVGspCore/NVGspVbios.hpp",
    "C",
    "ad103-gsp-570.144.pkg",
    "org.local.macosdevicelab.NVFBProbe",
];

/// Union of the tables above: every literal in the two sources.
pub const SOURCE_LITERALS: &[&str] = &[
    "",
    "   <== CONSOLE IS HERE",
    "../NVGspCore/NVGspBooterStaging.hpp",
    "../NVGspCore/NVGspDmaBuffer.hpp",
    "../NVGspCore/NVGspFalcon.hpp",
    "../NVGspCore/NVGspFbLayout.hpp",
    "../NVGspCore/NVGspFwsecStaging.hpp",
    "../NVGspCore/NVGspInit.hpp",
    "../NVGspCore/NVGspPackage.hpp",
    "../NVGspCore/NVGspStaging.hpp",
    "../NVGspCore/NVGspVbios.hpp",
    "C",
    "IOInterruptSpecifiers",
    "NVFBProbe-DMA-first-bus",
    "NVFBProbe-DMA-last-bus",
    "NVFBProbe-DMA-scatter-ok",
    "NVFBProbe-DMA-small-bus",
    "NVFBProbe-DMA-small-ok",
    "NVFBProbe-FWSEC-attempted",
    "NVFBProbe-FWSEC-bus-master",
    "NVFBProbe-FWSEC-bus-master-before",
    "NVFBProbe-FWSEC-bus-master-restored",
    "NVFBProbe-FWSEC-cpuctl",
    "NVFBProbe-FWSEC-dma-failure",
    "NVFBProbe-FWSEC-dma-transfers",
    "NVFBProbe-FWSEC-execute-ok",
    "NVFBProbe-FWSEC-frts-offset",
    "NVFBProbe-FWSEC-layout-ok",
    "NVFBProbe-FWSEC-mailbox0",
    "NVFBProbe-FWSEC-mailbox1",
    "NVFBProbe-FWSEC-scratch",
    "NVFBProbe-FWSEC-stage-bus",
    "NVFBProbe-FWSEC-stage-bytes",
    "NVFBProbe-FWSEC-stage-failure",
    "NVFBProbe-FWSEC-stage-ok",
    "NVFBProbe-FWSEC-vbios-ok",
    "NVFBProbe-FWSEC-wpr2-hi",
    "NVFBProbe-FWSEC-wpr2-lo",
    "NVFBProbe-GSP-booter-bus",
    "NVFBProbe-GSP-booter-stage-ok",
    "NVFBProbe-GSP-bootvec",
    "NVFBProbe-GSP-brom-engine-mask",
    "NVFBProbe-GSP-brom-modsel",
    "NVFBProbe-GSP-brom-paraaddr0",
    "NVFBProbe-GSP-brom-ucode-id",
    "NVFBProbe-GSP-dmactl",
    "NVFBProbe-GSP-dmatrfcmd",
    "NVFBProbe-GSP-engine",
    "NVFBProbe-GSP-falcon-cpuctl",
    "NVFBProbe-GSP-falcon-rm",
    "NVFBProbe-GSP-fbif-ctl",
    "NVFBProbe-GSP-fbif-transcfg0",
    "NVFBProbe-GSP-firmware-stage-ok",
    "NVFBProbe-GSP-frts-scratch",
    "NVFBProbe-GSP-hwcfg2",
    "NVFBProbe-GSP-init-stage-ok",
    "NVFBProbe-GSP-libos-args-bus",
    "NVFBProbe-GSP-mailbox0",
    "NVFBProbe-GSP-mailbox1",
    "NVFBProbe-GSP-metadata-bus",
    "NVFBProbe-GSP-package-bytes",
    "NVFBProbe-GSP-package-ok",
    "NVFBProbe-GSP-reset-after-cpuctl",
    "NVFBProbe-GSP-reset-after-hwcfg2",
    "NVFBProbe-GSP-reset-attempted",
    "NVFBProbe-GSP-reset-bcr-after",
    "NVFBProbe-GSP-reset-bcr-before",
    "NVFBProbe-GSP-reset-before-cpuctl",
    "NVFBProbe-GSP-reset-before-hwcfg2",
    "NVFBProbe-GSP-reset-falcon-rm",
    "NVFBProbe-GSP-reset-identity-ok",
    "NVFBProbe-GSP-reset-ok",
    "NVFBProbe-GSP-reset-switch-ok",
    "NVFBProbe-GSP-resource-attempted",
    "NVFBProbe-GSP-resource-bytes",
    "NVFBProbe-GSP-resource-request",
    "NVFBProbe-GSP-resource-result",
    "NVFBProbe-GSP-resource-tag",
    "NVFBProbe-GSP-riscv-bcr",
    "NVFBProbe-GSP-stage-attempted",
    "NVFBProbe-GSP-stage-layout-ok",
    "NVFBProbe-GSP-ucode9-fuse-raw",
    "NVFBProbe-GSP-ucode9-fuse-version",
    "NVFBProbe-SEC2-ucode3-fuse-raw",
    "NVFBProbe-SEC2-ucode3-fuse-version",
    "NVFBProbe-VBIOS",
    "NVFBProbe-VBIOS-images",
    "NVFBProbe-VBIOS-size",
    "NVFBProbe-VBIOS-standard-chain-size",
    "NVFBProbe-VBIOS-valid",
    "NVFBProbe: ==== begin ==== vendor=%04x device=%04x class=%06x\\n",
    "NVFBProbe: BAR%d reg=0x%02x phys=0x%llx len=0x%llx%s\\n",
    "NVFBProbe: BAR0 map unavailable; register survey skipped\\n",
    "NVFBProbe: BOOT0=0x%08x BOOT42=0x%08x arch=0x%x impl=0x%x\\n",
    "NVFBProbe: DMA-map small=%u addr=0x%llx scatter=%u pages=%u first=0x%llx last=0x%llx\\n",
    "NVFBProbe: FWSEC vbios=%u layout=%u reset=%u busmaster=%u/%u/%u ",
    "NVFBProbe: GSP RISC-V CPUCTL=0x%08x\\n",
    "NVFBProbe: GSP reset-only before hwcfg2=0x%08x cpuctl=0x%08x ",
    "NVFBProbe: PROM did not contain a valid PCI ROM chain\\n",
    "NVFBProbe: SEC2 ucode3 fuse raw=0x%08x version=%u\\n",
    "NVFBProbe: WPR2 lo=0x%08x hi=0x%08x enabled=%u\\n",
    "NVFBProbe: captured VBIOS bytes=%lu standard-chain=%lu images=%u\\n",
    "NVFBProbe: cmd=0x%04x  ==== end ==== declining attachment\\n",
    "NVFBProbe: console base=0x%llx %lux%lu depth=%lu rowBytes=%lu\\n",
    "NVFBProbe: head%u state=0x%08x mode=%u\\n",
    "NVFBProbe: no platform expert\\n",
    "NVFBProbe: usable-FB=%u MiB VGA-workspace-reg=0x%08x valid=%u offset=0x%llx\\n",
    "NVMSIProbe %s: cap=0x%x ctrl=0x%x addr=%08x%08x data=0x%x cmd=0x%x\\n",
    "NVMSIProbe-addr-hi",
    "NVMSIProbe-addr-lo",
    "NVMSIProbe-cap",
    "NVMSIProbe-command",
    "NVMSIProbe-ctrl",
    "NVMSIProbe-data",
    "NVMSIProbe-spec%u",
    "NVMSIProbe-spec-count",
    "NVMSIProbe-vendor-device",
    "ad103-gsp-570.144.pkg",
    "after hwcfg2=0x%08x cpuctl=0x%08x bcr=0x%08x rm=0x%08x ok=%u\\n",
    "nvgspfwsec",
    "nvgspreset",
    "nvgspresource",
    "nvgspstage",
    "org.local.macosdevicelab.NVFBProbe",
    "stage=%u execute=%u dma=%u scratch=0x%08x wpr2=%08x:%08x\\n",
];

/// Whether `text` is a literal the probe sources contain.
pub fn is_source_literal(text: &str) -> bool {
    SOURCE_LITERALS.binary_search(&text).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_literals_are_sorted_and_unique() {
        for pair in SOURCE_LITERALS.windows(2) {
            assert!(pair[0] < pair[1], "{} <= {}", pair[0], pair[1]);
        }
    }

    #[test]
    fn categories_partition_the_table() {
        let total = PROPERTY_KEYS.len()
            + LOG_LITERALS.len()
            + BOOT_ARGUMENTS.len()
            + EXTERNAL_PROPERTY_NAMES.len()
            + OTHER_LITERALS.len();
        assert_eq!(total, SOURCE_LITERALS.len());
    }

    #[test]
    fn specifier_keys_resolve() {
        assert_eq!(property_width("NVMSIProbe-spec0"), Some(Width::U64));
        assert_eq!(property_width("NVMSIProbe-spec3"), Some(Width::U64));
        assert_eq!(property_width("NVMSIProbe-spec"), None);
        assert_eq!(property_width("NVMSIProbe-specx"), None);
        assert_eq!(property_width("NVMSIProbe-spec-count"), Some(Width::U32));
    }
}
