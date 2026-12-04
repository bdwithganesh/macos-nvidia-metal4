//! End-to-end `NVFBProbe` survey on a synthetic reference machine.
//!
//! The mock is the machine described in `NVFramebuffer.cpp`'s header comment
//! (console at `0x1890000000`, `BAR1 len=0x10000000`, `cmd=0x0003`) plus a BAR0
//! image carrying every register the probe reads and a valid one-image ROM
//! chain. The expected log is written out in full, so an order change or a
//! format drift fails here.

mod common;

use common::{
    BAR0_LENGTH, CONSOLE_BASE, MockDevice, expected_reference_log, reference_bar0, survey_value,
};
use nvprobe::keys::property_width;
use nvprobe::pci::MemoryBar;
use nvprobe::probe::{GateOutcome, Outcome, run};
use nvprobe::regs;

#[test]
fn full_survey_matches_the_golden_log() {
    let mut device = MockDevice::reference().with_bar0(reference_bar0());
    let report = run(&mut device);

    assert_eq!(report.outcome, Outcome::Declined);
    assert_eq!(report.log, expected_reference_log());
    assert_eq!(report.bars.len(), 2);
    assert!(!report.bars[0].1, "BAR0 does not hold the console");
    assert!(report.bars[1].1, "BAR1 holds the console");

    let boot = report.boot.expect("boot id");
    assert_eq!(boot.boot0, common::BOOT0);
    assert_eq!(boot.boot42, common::BOOT42);
    assert!(report.wpr2.expect("wpr2").enabled());
    assert_eq!(report.gsp_cpuctl, Some(common::GSP_CPUCTL));

    let geometry = report.framebuffer.expect("framebuffer geometry");
    assert_eq!(geometry.usable_fb_mb, common::USABLE_FB_MB);
    assert!(geometry.workspace_valid());

    assert_eq!(report.heads.len(), 4);
    assert_eq!(report.heads[0].mode(), 3);
    assert_eq!(report.heads[1].mode(), 1);
    assert_eq!(report.heads[2].mode(), 2);
    assert_eq!(report.heads[3].mode(), 0);

    assert_eq!(report.sec2_fuse.expect("sec2 fuse").version, 3);
    assert_eq!(report.gsp_fuse.expect("gsp fuse").version, 9);

    let chain = report.rom.expect("rom chain");
    assert_eq!(chain.images, 1);
    assert_eq!(chain.standard_chain_size, 512);

    assert!(report.dma.small_ok);
    assert!(report.dma.scatter_ok);
    assert!(report.dma.pages_ok);
    assert_eq!(report.dma.first_bus, 0x20_0000);
    assert_eq!(report.dma.last_bus, 0x3f_f000);

    assert_eq!(report.gates.reset.outcome, GateOutcome::NotRequested);
    assert!(!report.gates.reset_block_requested());
}

#[test]
fn published_properties_are_exactly_the_source_set() {
    let mut device = MockDevice::reference().with_bar0(reference_bar0());
    let report = run(&mut device);
    let bag = &report.props;

    let mut expected: Vec<String> = vec![
        "NVFBProbe-SEC2-ucode3-fuse-raw".to_string(),
        "NVFBProbe-SEC2-ucode3-fuse-version".to_string(),
        "NVFBProbe-GSP-ucode9-fuse-raw".to_string(),
        "NVFBProbe-GSP-ucode9-fuse-version".to_string(),
    ];
    expected.extend(
        regs::GSP_SURVEY
            .iter()
            .map(|entry| entry.property.to_string()),
    );
    expected.extend(
        [
            "NVFBProbe-VBIOS",
            "NVFBProbe-VBIOS-size",
            "NVFBProbe-VBIOS-standard-chain-size",
            "NVFBProbe-VBIOS-images",
            "NVFBProbe-DMA-small-ok",
            "NVFBProbe-DMA-scatter-ok",
            "NVFBProbe-DMA-small-bus",
            "NVFBProbe-DMA-first-bus",
            "NVFBProbe-DMA-last-bus",
        ]
        .iter()
        .map(|key| (*key).to_string()),
    );

    let mut actual: Vec<String> = bag.keys().map(str::to_string).collect();
    actual.sort();
    expected.sort();

    assert_eq!(actual, expected);
    assert_eq!(bag.len(), 4 + regs::GSP_SURVEY.len() + 9);
    assert_eq!(bag.len(), 30);
}

#[test]
fn every_property_width_agrees_with_the_registry() {
    let mut device = MockDevice::reference().with_bar0(reference_bar0());
    let report = run(&mut device);
    for (key, value) in report.props.iter() {
        let registered = property_width(key)
            .unwrap_or_else(|| panic!("{key} is published but has no registry entry"));
        assert_eq!(value.width(), registered, "{key}");
    }
}

#[test]
fn register_values_reach_their_properties() {
    let mut device = MockDevice::reference().with_bar0(reference_bar0());
    let report = run(&mut device);
    for (index, register) in regs::GSP_SURVEY.iter().enumerate() {
        assert_eq!(
            report.props.get_u32(register.property),
            Some(survey_value(index)),
            "{}",
            register.property
        );
    }
    assert_eq!(
        report.props.get_u64("NVFBProbe-GSP-frts-scratch"),
        Some(u64::from(survey_value(16)))
    );
}

#[test]
fn vbios_blob_is_the_whole_aperture() {
    let mut device = MockDevice::reference().with_bar0(reference_bar0());
    let report = run(&mut device);
    let blob = report.props.get_bytes("NVFBProbe-VBIOS").expect("VBIOS");
    assert_eq!(blob.len(), 0x10_0000);
    assert_eq!(&blob[0..2], &[0x55, 0xaa]);
    assert_eq!(
        report.props.get_u32("NVFBProbe-VBIOS-size"),
        Some(0x10_0000)
    );
    assert_eq!(
        report.props.get_u32("NVFBProbe-VBIOS-standard-chain-size"),
        Some(512)
    );
    assert_eq!(report.props.get_u32("NVFBProbe-VBIOS-images"), Some(1));
    // The success path does not publish the failure flag.
    assert!(!report.props.contains("NVFBProbe-VBIOS-valid"));
}

#[test]
fn invalid_rom_publishes_only_the_failure_flag() {
    let mut bar = reference_bar0();
    // Wipe the 55 aa signature at the PROM base.
    bar.set_u32(regs::PROM_BASE, 0);
    let mut device = MockDevice::reference().with_bar0(bar);
    let report = run(&mut device);

    assert_eq!(report.props.get_bool("NVFBProbe-VBIOS-valid"), Some(false));
    assert!(!report.props.contains("NVFBProbe-VBIOS"));
    assert!(
        report
            .log
            .contains(&"NVFBProbe: PROM did not contain a valid PCI ROM chain\n".to_string())
    );
    assert!(report.rom.is_none());
}

#[test]
fn short_bar0_window_skips_the_prom_entirely() {
    // Enough for the low registers, not for the 1 MiB aperture at 0x300000.
    let mut bar = MemoryBar::new(0x0020_0000);
    bar.set_u32(regs::BOOT0, common::BOOT0);
    bar.set_u32(regs::BOOT42, common::BOOT42);
    let mut device = MockDevice::reference().with_bar0(bar);
    let report = run(&mut device);

    assert!(report.boot.is_some());
    assert!(report.rom.is_none());
    assert!(!report.props.contains("NVFBProbe-VBIOS"));
    assert!(!report.props.contains("NVFBProbe-VBIOS-valid"));
    assert!(
        !report
            .log
            .iter()
            .any(|line| line.contains("VBIOS") || line.contains("PROM"))
    );
}

#[test]
fn short_bar0_window_still_bounds_every_read() {
    // 0x2000 bytes: the low FRTS scratch register fits, the Falcon block at
    // 0x110040 does not.
    let mut bar = MemoryBar::new(0x2000);
    bar.set_u32(regs::FWSEC_FRTS_SCRATCH, 0xdead_beef);
    let mut device = MockDevice::reference().with_bar0(bar);
    let report = run(&mut device);

    // BOOT0 at 0 and BOOT42 at 0xa00 fit; WPR2 at 0x1fa824 and the heads at
    // 0x612078 do not.
    assert!(report.boot.is_some());
    assert!(report.wpr2.is_none());
    assert!(report.heads.is_empty());
    assert_eq!(
        report.props.get_u32("NVFBProbe-GSP-frts-scratch"),
        Some(0xdead_beef)
    );
    assert!(!report.props.contains("NVFBProbe-GSP-mailbox0"));
    assert!(!report.props.contains("NVFBProbe-GSP-falcon-rm"));
}

#[test]
fn missing_bar0_skips_the_survey_but_keeps_the_dma_report() {
    let mut device = MockDevice::reference();
    let report = run(&mut device);
    assert!(
        report
            .log
            .contains(&"NVFBProbe: BAR0 map unavailable; register survey skipped\n".to_string())
    );
    assert!(report.boot.is_none());
    assert!(report.props.get_bool("NVFBProbe-DMA-small-ok").unwrap());
    assert_eq!(
        report.log.last().unwrap(),
        "NVFBProbe: cmd=0003  ==== end ==== declining attachment\n"
    );
}

#[test]
fn a_foreign_function_is_rejected_without_a_report() {
    let mut device = MockDevice::reference();
    device.config.set_ids(0x8086, 0x56a0);
    let report = run(&mut device);
    assert_eq!(report.outcome, Outcome::RejectedDevice);
    assert!(report.log.is_empty());
    assert!(report.props.is_empty());
    assert_eq!(report.dma.first_bus, 0);
}

#[test]
fn requested_actions_are_deferred_and_latched_once() {
    let mut device = MockDevice::reference()
        .with_bar0(reference_bar0())
        .with_arg("nvgspreset", 1)
        .with_arg("nvgspfwsec", 1)
        .with_arg("nvgspresource", 1);

    let report = run(&mut device);
    assert!(report.gates.reset.requested);
    assert!(report.gates.fwsec.requested);
    assert!(report.gates.resource.requested);
    assert!(report.gates.reset_block_requested());
    assert!(matches!(
        report.gates.reset.outcome,
        GateOutcome::Deferred(_)
    ));
    assert!(report.props.get_bool("NVFBProbe-GSP-reset-ok").is_none());

    // The source writes the latch before starting; a second probe call sees it.
    let mut latched = MockDevice::reference()
        .with_bar0(reference_bar0())
        .with_arg("nvgspreset", 1)
        .with_attempt("NVFBProbe-GSP-reset-attempted");
    let again = run(&mut latched);
    assert_eq!(again.gates.reset.outcome, GateOutcome::AlreadyAttempted);
    assert_eq!(again.gates.fwsec.outcome, GateOutcome::NotRequested);
}

#[test]
fn the_survey_never_claims_the_device() {
    let mut device = MockDevice::reference().with_bar0(reference_bar0());
    let report = run(&mut device);
    // There is no "attached" state: the only successful outcome is a decline.
    assert_eq!(report.outcome, Outcome::Declined);
    assert_eq!(BAR0_LENGTH, 0x0100_0000);
    assert_eq!(CONSOLE_BASE, 0x1890000000);
}
