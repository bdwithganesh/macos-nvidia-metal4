//! The `NVFBProbe::probe` survey, orchestrated against traits.
//!
//! The source declines attachment at the end (`return nullptr`) and leaves the
//! existing `IONDRVFramebuffer` as the display driver. This port keeps that:
//! [`run`] never claims the device, and its outcome is
//! [`Outcome::Declined`].
//!
//! # What is ported
//!
//! * the vendor/device gate (`10de:2704`),
//! * the console and BAR enumeration,
//! * every read-only BAR0 register and its decode,
//! * the 1 MiB PROM copy and the expansion-ROM chain validation,
//! * the host-memory DMA mapping survey,
//! * all property keys, widths and log lines,
//! * the boot-argument request gates and their "attempted once" latches.
//!
//! # What is deferred
//!
//! The register reset, FWSEC execution, embedded package staging and kext
//! resource loading write BAR0, enable bus mastering or run firmware. They are
//! reported as [`GateOutcome::Deferred`] with a reason instead of being
//! attempted, because a fake success would be worse than an honest gap. The
//! decisions that guard them (boot argument, latch, order) are ported.
//!
//! # Order
//!
//! The log order is the source's: begin, console, BARs, BAR0 registers, reset
//! (absent here), survey, PROM, DMA, end. The golden test in
//! `tests/probe_survey.rs` pins it.

use crate::display::ConsoleInfo;
use crate::format;
use crate::pci::{
    BarInfo, BarMap, PCI_BASE_ADDRESS_0, PCI_COMMAND, PCI_DEVICE_ID, PCI_REVISION_ID,
    PCI_VENDOR_ID, PciConfig, read_bar32,
};
use crate::props::PropertyBag;
use crate::regs::PROM_BYTES;
use crate::regs::{
    BOOT0, BOOT42, BootId, FramebufferGeometry, FuseVersion, GSP_RISCV_CPUCTL, GSP_UCODE9_FUSE,
    HEAD_COUNT, HeadState, SEC2_UCODE3_FUSE, USABLE_FB_SIZE_MB, VGA_WORKSPACE_BASE, WPR2_HI,
    WPR2_LO, Wpr2, fuse_version, head_state_offset,
};
use crate::rom::{RomChain, read_prom, walk_chain};

pub const NVIDIA_VENDOR_ID: u16 = 0x10de;
/// The only device the probe attaches to; the Info.plist matches `0x270410DE`.
pub const RTX_4080_DEVICE_ID: u16 = 0x2704;

/// `IOService::probe` always declines attachment in the end; only the two
/// paths differ in what they did first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Vendor or device did not match; nothing was read or logged.
    RejectedDevice,
    /// Full survey performed, attachment declined.
    Declined,
}

/// A host-memory mapping handed out by the DMA boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmaBufferInfo {
    pub bus_address: u64,
    /// Bus address of each 4 KiB page; the survey looks at page 0 and 511.
    pub page_buses: Vec<u64>,
}

/// Everything the probe needs from the platform.
///
/// Implemented by the userspace shim over IOKit, and by mocks in tests. No
/// method writes hardware.
pub trait ProbeHardware {
    fn config(&self) -> &dyn PciConfig;
    fn platform_present(&self) -> bool;
    fn console_info(&self) -> Option<ConsoleInfo>;
    /// `pci->getDeviceMemoryWithRegister(register)`.
    fn device_memory(&self, register: u8) -> Option<BarInfo>;
    /// The mapped BAR0, when the provider has one.
    fn bar0(&self) -> Option<&dyn BarMap>;
    /// `PE_parse_boot_argn(name, &value, sizeof value)`.
    fn boot_arg(&self, name: &str) -> Option<i32>;
    /// The embedded package, when the build has `NVGSP_EMBEDDED_PACKAGE`.
    fn embedded_package(&self) -> Option<&[u8]>;
    /// `pci->getProperty(key)` truthiness; used by the attempted-once latches.
    fn property_bool(&self, key: &str) -> bool;
    /// Allocate a host-memory buffer and report its bus addresses.
    fn dma_buffer(&mut self, bytes: usize, contiguous: bool) -> Option<DmaBufferInfo>;
}

/// Why a request was not carried out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateOutcome {
    NotRequested,
    AlreadyAttempted,
    Deferred(&'static str),
}

/// One boot-argument driven action and its latch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GatedAction {
    /// Property the source writes before starting the action.
    pub latch_key: &'static str,
    pub requested: bool,
    pub already_attempted: bool,
    pub outcome: GateOutcome,
}

impl GatedAction {
    fn new(
        latch_key: &'static str,
        requested: bool,
        already_attempted: bool,
        reason: &'static str,
    ) -> Self {
        let outcome = if !requested {
            GateOutcome::NotRequested
        } else if already_attempted {
            GateOutcome::AlreadyAttempted
        } else {
            GateOutcome::Deferred(reason)
        };
        Self {
            latch_key,
            requested,
            already_attempted,
            outcome,
        }
    }
}

pub const LATCH_RESET: &str = "NVFBProbe-GSP-reset-attempted";
pub const LATCH_FWSEC: &str = "NVFBProbe-FWSEC-attempted";
pub const LATCH_STAGE: &str = "NVFBProbe-GSP-stage-attempted";
pub const LATCH_RESOURCE: &str = "NVFBProbe-GSP-resource-attempted";

pub const DEFER_RESET: &str =
    "Falcon reset writes BAR0 and polls for up to 2 s; mutating path not ported";
pub const DEFER_FWSEC: &str =
    "FWSEC needs NVGspCore VBIOS/layout parsing, bus mastering and BAR0 writes; not ported";
pub const DEFER_STAGE: &str =
    "embedded GSP package staging needs NVGspCore allocation and publish; not ported";
pub const DEFER_RESOURCE: &str =
    "OSKextRequestResource loading and its callback are a kext boundary; not ported";

/// The four request gates, all evaluated inside the BAR0-mapped branch exactly
/// like the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestGates {
    pub reset: GatedAction,
    pub fwsec: GatedAction,
    pub stage: GatedAction,
    pub resource: GatedAction,
}

impl RequestGates {
    pub fn none() -> Self {
        let idle = |key| GatedAction {
            latch_key: key,
            requested: false,
            already_attempted: false,
            outcome: GateOutcome::NotRequested,
        };
        Self {
            reset: idle(LATCH_RESET),
            fwsec: idle(LATCH_FWSEC),
            stage: idle(LATCH_STAGE),
            resource: idle(LATCH_RESOURCE),
        }
    }

    /// `(wantsReset || wantsFwsec)` drives the reset block in the source.
    pub fn reset_block_requested(&self) -> bool {
        self.reset.requested || self.fwsec.requested
    }
}

/// The host-memory DMA survey result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaSurvey {
    pub small_ok: bool,
    pub small_bus: u64,
    pub scatter_ok: bool,
    pub pages_ok: bool,
    pub first_bus: u64,
    pub last_bus: u64,
}

impl DmaSurvey {
    pub const EMPTY: Self = Self {
        small_ok: false,
        small_bus: 0,
        scatter_ok: false,
        pages_ok: false,
        first_bus: 0,
        last_bus: 0,
    };
}

/// Everything one `probe()` call observed.
#[derive(Clone, Debug)]
pub struct SurveyReport {
    pub outcome: Outcome,
    pub log: Vec<String>,
    pub props: PropertyBag,
    /// Present BARs in register order, with the console-window verdict.
    pub bars: Vec<(BarInfo, bool)>,
    pub boot: Option<BootId>,
    pub wpr2: Option<Wpr2>,
    pub gsp_cpuctl: Option<u32>,
    pub framebuffer: Option<FramebufferGeometry>,
    pub heads: Vec<HeadState>,
    pub sec2_fuse: Option<FuseVersion>,
    pub gsp_fuse: Option<FuseVersion>,
    pub rom: Option<RomChain>,
    pub dma: DmaSurvey,
    pub gates: RequestGates,
}

impl SurveyReport {
    fn rejected() -> Self {
        Self {
            outcome: Outcome::RejectedDevice,
            log: Vec::new(),
            props: PropertyBag::new(),
            bars: Vec::new(),
            boot: None,
            wpr2: None,
            gsp_cpuctl: None,
            framebuffer: None,
            heads: Vec::new(),
            sec2_fuse: None,
            gsp_fuse: None,
            rom: None,
            dma: DmaSurvey::EMPTY,
            gates: RequestGates::none(),
        }
    }
}

/// Run the probe against `hardware`. Never attaches to the device.
pub fn run(hardware: &mut dyn ProbeHardware) -> SurveyReport {
    let (vendor, device, class_rev) = {
        let config = hardware.config();
        (
            config.read16(PCI_VENDOR_ID),
            config.read16(PCI_DEVICE_ID),
            config.read32(PCI_REVISION_ID) >> 8,
        )
    };
    if vendor != NVIDIA_VENDOR_ID || device != RTX_4080_DEVICE_ID {
        return SurveyReport::rejected();
    }

    let mut report = SurveyReport {
        outcome: Outcome::Declined,
        ..SurveyReport::rejected()
    };

    report.log.push(format::begin(vendor, device, class_rev));

    let console = hardware.console_info();
    let console_base = if hardware.platform_present() {
        // `getConsoleInfo` fills a zeroed PE_Video; an absent description is
        // therefore all zeros, not a missing line.
        let info = console.unwrap_or(ConsoleInfo {
            base: 0,
            width: 0,
            height: 0,
            depth: 0,
            row_bytes: 0,
        });
        report.log.push(format::console_info(&info));
        info.base
    } else {
        report.log.push(format::NO_PLATFORM_EXPERT.to_string());
        // The source never calls getConsoleInfo without a platform expert, so
        // `info` stays zeroed and no BAR can match the console.
        0
    };

    for index in 0..6u8 {
        let register = (PCI_BASE_ADDRESS_0 + u16::from(index) * 4) as u8;
        if let Some(info) = hardware.device_memory(register) {
            let holds = info.holds(console_base);
            report.log.push(format::bar(index, &info, holds));
            report.bars.push((info, holds));
        }
    }

    if let Some(bar) = hardware.bar0() {
        survey_bar0(hardware, bar, &mut report);
    } else {
        report.log.push(format::BAR0_MAP_UNAVAILABLE.to_string());
    }

    // Host-memory mapping survey: no GPU DMA is started and neither buffer is
    // published to the card. Both are released before the source returns.
    let small = hardware.dma_buffer(4096, true);
    let scattered = hardware.dma_buffer(2 * 1024 * 1024, false);
    let pages_ok = scattered
        .as_ref()
        .is_some_and(|buffer| buffer.page_buses.len() > 511);
    let dma = DmaSurvey {
        small_ok: small.is_some(),
        small_bus: small.map(|buffer| buffer.bus_address).unwrap_or(0),
        scatter_ok: scattered.is_some(),
        pages_ok,
        first_bus: scattered
            .as_ref()
            .and_then(|buffer| buffer.page_buses.first().copied())
            .unwrap_or(0),
        last_bus: scattered
            .as_ref()
            .and_then(|buffer| buffer.page_buses.get(511).copied())
            .unwrap_or(0),
    };
    report
        .props
        .set_bool("NVFBProbe-DMA-small-ok", dma.small_ok);
    report
        .props
        .set_bool("NVFBProbe-DMA-scatter-ok", dma.scatter_ok && dma.pages_ok);
    report
        .props
        .set_u64("NVFBProbe-DMA-small-bus", dma.small_bus);
    report
        .props
        .set_u64("NVFBProbe-DMA-first-bus", dma.first_bus);
    report.props.set_u64("NVFBProbe-DMA-last-bus", dma.last_bus);
    report.log.push(format::dma_survey(
        dma.small_ok,
        dma.small_bus,
        dma.scatter_ok,
        dma.pages_ok,
        dma.first_bus,
        dma.last_bus,
    ));
    report.dma = dma;

    report
        .log
        .push(format::end(hardware.config().read16(PCI_COMMAND)));
    report
}

fn survey_bar0(hardware: &dyn ProbeHardware, bar: &dyn BarMap, report: &mut SurveyReport) {
    if let (Some(boot0), Some(boot42)) = (read_bar32(bar, BOOT0), read_bar32(bar, BOOT42)) {
        let id = BootId::decode(boot0, boot42);
        report.log.push(format::boot_id(&id));
        report.boot = Some(id);
    }

    if let (Some(low), Some(high)) = (read_bar32(bar, WPR2_LO), read_bar32(bar, WPR2_HI)) {
        let wpr2 = Wpr2::decode(low, high);
        report.log.push(format::wpr2(&wpr2));
        report.wpr2 = Some(wpr2);
    }

    if let Some(value) = read_bar32(bar, GSP_RISCV_CPUCTL) {
        report.log.push(format::gsp_cpuctl(value));
        report.gsp_cpuctl = Some(value);
    }

    if let (Some(fb), Some(vga)) = (
        read_bar32(bar, USABLE_FB_SIZE_MB),
        read_bar32(bar, VGA_WORKSPACE_BASE),
    ) {
        let geometry = FramebufferGeometry::decode(fb, vga);
        report.log.push(format::usable_framebuffer(&geometry));
        report.framebuffer = Some(geometry);
    }

    for head in 0..HEAD_COUNT {
        let Some(offset) = head_state_offset(head) else {
            continue;
        };
        if let Some(state) = read_bar32(bar, offset) {
            let state = HeadState { head, state };
            report.log.push(format::head(&state));
            report.heads.push(state);
        }
    }

    if let Some(raw) = read_bar32(bar, SEC2_UCODE3_FUSE) {
        let fuse = FuseVersion::decode(raw);
        report
            .props
            .set_u32("NVFBProbe-SEC2-ucode3-fuse-raw", fuse.raw);
        report
            .props
            .set_u32("NVFBProbe-SEC2-ucode3-fuse-version", fuse.version);
        report.log.push(format::sec2_fuse(&fuse));
        report.sec2_fuse = Some(fuse);
    }

    if let Some(raw) = read_bar32(bar, GSP_UCODE9_FUSE) {
        let fuse = FuseVersion::decode(raw);
        report
            .props
            .set_u32("NVFBProbe-GSP-ucode9-fuse-raw", fuse.raw);
        report
            .props
            .set_u32("NVFBProbe-GSP-ucode9-fuse-version", fuse.version);
        // The source sets properties here but prints no log line.
        report.gsp_fuse = Some(fuse);
    }

    report.gates = request_gates(hardware);

    for (register, value) in crate::regs::survey(bar) {
        report.props.set_u32(register.property, value);
    }

    if let Some(rom) = read_prom(bar) {
        let chain = walk_chain(&rom);
        if chain.published() {
            report.props.set_bytes("NVFBProbe-VBIOS", rom);
            report
                .props
                .set_u32("NVFBProbe-VBIOS-size", PROM_BYTES as u32);
            report.props.set_u32(
                "NVFBProbe-VBIOS-standard-chain-size",
                u32::try_from(chain.standard_chain_size).unwrap_or(u32::MAX),
            );
            report.props.set_u32("NVFBProbe-VBIOS-images", chain.images);
            report.log.push(format::vbios_captured(
                PROM_BYTES,
                chain.standard_chain_size,
                chain.images,
            ));
            report.rom = Some(chain);
        } else {
            report.props.set_bool("NVFBProbe-VBIOS-valid", false);
            report.log.push(format::PROM_CHAIN_INVALID.to_string());
        }
    }
}

fn request_gates(hardware: &dyn ProbeHardware) -> RequestGates {
    let wants_reset = hardware.boot_arg("nvgspreset") == Some(1);
    let wants_fwsec = hardware.boot_arg("nvgspfwsec") == Some(1);
    let wants_stage =
        hardware.embedded_package().is_some() && hardware.boot_arg("nvgspstage") == Some(1);
    let wants_resource = hardware.boot_arg("nvgspresource") == Some(1);

    RequestGates {
        reset: GatedAction::new(
            LATCH_RESET,
            wants_reset,
            hardware.property_bool(LATCH_RESET),
            DEFER_RESET,
        ),
        fwsec: GatedAction::new(
            LATCH_FWSEC,
            wants_fwsec,
            hardware.property_bool(LATCH_FWSEC),
            DEFER_FWSEC,
        ),
        stage: GatedAction::new(
            LATCH_STAGE,
            wants_stage,
            hardware.property_bool(LATCH_STAGE),
            DEFER_STAGE,
        ),
        resource: GatedAction::new(
            LATCH_RESOURCE,
            wants_resource,
            hardware.property_bool(LATCH_RESOURCE),
            DEFER_RESOURCE,
        ),
    }
}

/// `fuse_version` re-exported for callers that decode a captured register.
pub fn decode_fuse(raw: u32) -> u32 {
    fuse_version(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pci::{ConfigSpace, MemoryBar};

    struct MockHardware {
        config: ConfigSpace,
        bar0: Option<MemoryBar>,
        platform: bool,
        console: Option<ConsoleInfo>,
        bars: Vec<BarInfo>,
        args: Vec<(&'static str, i32)>,
        package: Option<Vec<u8>>,
        attempts: Vec<&'static str>,
    }

    impl MockHardware {
        fn new() -> Self {
            let mut config = ConfigSpace::zeroed(256);
            config.set_ids(NVIDIA_VENDOR_ID, RTX_4080_DEVICE_ID);
            Self {
                config,
                bar0: None,
                platform: false,
                console: None,
                bars: Vec::new(),
                args: Vec::new(),
                package: None,
                attempts: Vec::new(),
            }
        }
    }

    impl ProbeHardware for MockHardware {
        fn config(&self) -> &dyn PciConfig {
            &self.config
        }

        fn platform_present(&self) -> bool {
            self.platform
        }

        fn console_info(&self) -> Option<ConsoleInfo> {
            self.console
        }

        fn device_memory(&self, register: u8) -> Option<BarInfo> {
            self.bars
                .iter()
                .copied()
                .find(|bar| bar.register == register)
        }

        fn bar0(&self) -> Option<&dyn BarMap> {
            self.bar0.as_ref().map(|bar| bar as &dyn BarMap)
        }

        fn boot_arg(&self, name: &str) -> Option<i32> {
            self.args
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| *value)
        }

        fn embedded_package(&self) -> Option<&[u8]> {
            self.package.as_deref()
        }

        fn property_bool(&self, key: &str) -> bool {
            self.attempts.contains(&key)
        }

        fn dma_buffer(&mut self, bytes: usize, contiguous: bool) -> Option<DmaBufferInfo> {
            let pages = if contiguous { 1 } else { bytes.div_ceil(4096) };
            Some(DmaBufferInfo {
                bus_address: 0x1000_0000,
                page_buses: (0..pages)
                    .map(|page| 0x1000_0000 + page as u64 * 0x1000)
                    .collect(),
            })
        }
    }

    fn rtx_config() -> ConfigSpace {
        let mut config = ConfigSpace::zeroed(256);
        config.set_ids(NVIDIA_VENDOR_ID, RTX_4080_DEVICE_ID);
        config.set_u16(PCI_COMMAND, 0x0003);
        config
    }

    #[test]
    fn rejects_a_foreign_device_without_reading_anything() {
        let mut hardware = MockHardware::new();
        hardware.config.set_ids(0x8086, 0x1234);
        let report = run(&mut hardware);
        assert_eq!(report.outcome, Outcome::RejectedDevice);
        assert!(report.log.is_empty());
        assert!(report.props.is_empty());
        assert!(report.bars.is_empty());
    }

    #[test]
    fn missing_bar0_reports_the_skip_and_still_surveys_dma() {
        let mut hardware = MockHardware::new();
        hardware.config = rtx_config();
        let report = run(&mut hardware);
        assert_eq!(report.outcome, Outcome::Declined);
        assert!(
            report
                .log
                .contains(&format::BAR0_MAP_UNAVAILABLE.to_string())
        );
        assert_eq!(report.props.get_bool("NVFBProbe-DMA-small-ok"), Some(true));
        assert_eq!(
            report.props.get_bool("NVFBProbe-DMA-scatter-ok"),
            Some(true)
        );
        assert_eq!(report.gates, RequestGates::none());
    }

    #[test]
    fn no_platform_expert_line() {
        let mut hardware = MockHardware::new();
        hardware.config = rtx_config();
        let report = run(&mut hardware);
        assert!(report.log[1].starts_with("NVFBProbe: no platform expert"));
    }

    #[test]
    fn request_gates_respect_the_latch() {
        let mut hardware = MockHardware::new();
        hardware.config = rtx_config();
        hardware.bar0 = Some(MemoryBar::new(0x1000));
        hardware.args = vec![("nvgspreset", 1), ("nvgspfwsec", 1)];
        let report = run(&mut hardware);
        assert!(report.gates.reset.requested);
        assert!(report.gates.fwsec.requested);
        assert!(report.gates.reset_block_requested());
        assert_eq!(
            report.gates.reset.outcome,
            GateOutcome::Deferred(DEFER_RESET)
        );
        hardware.attempts.push("NVFBProbe-GSP-reset-attempted");
        let again = run(&mut hardware);
        assert_eq!(again.gates.reset.outcome, GateOutcome::AlreadyAttempted);
    }

    #[test]
    fn stage_requires_an_embedded_package() {
        let mut hardware = MockHardware::new();
        hardware.config = rtx_config();
        hardware.bar0 = Some(MemoryBar::new(0x1000));
        hardware.args = vec![("nvgspstage", 1)];
        assert!(!run(&mut hardware).gates.stage.requested);
        hardware.package = Some(vec![0u8; 16]);
        assert!(run(&mut hardware).gates.stage.requested);
    }

    #[test]
    fn boot_argument_value_must_be_exactly_one() {
        let mut hardware = MockHardware::new();
        hardware.config = rtx_config();
        hardware.bar0 = Some(MemoryBar::new(0x1000));
        hardware.args = vec![("nvgspreset", 2)];
        assert!(!run(&mut hardware).gates.reset.requested);
    }

    #[test]
    fn dma_page_check_needs_512_pages() {
        struct ShortDma(MockHardware);
        impl ProbeHardware for ShortDma {
            fn config(&self) -> &dyn PciConfig {
                self.0.config()
            }
            fn platform_present(&self) -> bool {
                self.0.platform_present()
            }
            fn console_info(&self) -> Option<ConsoleInfo> {
                self.0.console_info()
            }
            fn device_memory(&self, register: u8) -> Option<BarInfo> {
                self.0.device_memory(register)
            }
            fn bar0(&self) -> Option<&dyn BarMap> {
                self.0.bar0()
            }
            fn boot_arg(&self, name: &str) -> Option<i32> {
                self.0.boot_arg(name)
            }
            fn embedded_package(&self) -> Option<&[u8]> {
                self.0.embedded_package()
            }
            fn property_bool(&self, key: &str) -> bool {
                self.0.property_bool(key)
            }
            fn dma_buffer(&mut self, _bytes: usize, _contiguous: bool) -> Option<DmaBufferInfo> {
                Some(DmaBufferInfo {
                    bus_address: 0x2000,
                    page_buses: vec![0x2000; 511],
                })
            }
        }
        let mut hardware = ShortDma(MockHardware::new());
        hardware.0.config = rtx_config();
        let report = run(&mut hardware);
        assert!(report.dma.scatter_ok);
        assert!(!report.dma.pages_ok);
        assert_eq!(
            report.props.get_bool("NVFBProbe-DMA-scatter-ok"),
            Some(false)
        );
    }
}
