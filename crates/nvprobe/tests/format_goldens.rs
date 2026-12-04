//! Formatting goldens for every `IOLog` line the probe emits.
//!
//! Each case is the exact bytes a photograph of the verbose console would
//! show. The last test ties [`nvprobe::format::IMPLEMENTED_TEMPLATES`] to
//! [`nvprobe::keys::LOG_LITERALS`], so a formatter without a source template
//! (or a template without a formatter) fails.

use nvprobe::display::ConsoleInfo;
use nvprobe::format;
use nvprobe::keys::LOG_LITERALS;
use nvprobe::pci::BarInfo;
use nvprobe::regs::{BootId, FramebufferGeometry, FuseVersion, HeadState, Wpr2};

#[test]
fn golden_lines() {
    let cases: Vec<(String, &str)> = vec![
        (
            format::begin(0x10de, 0x2704, 0x030000),
            "NVFBProbe: ==== begin ==== vendor=10de device=2704 class=030000\n",
        ),
        (
            format::console_info(&ConsoleInfo {
                base: 0x1890000000,
                width: 3840,
                height: 2160,
                depth: 32,
                row_bytes: 16384,
            }),
            "NVFBProbe: console base=0x1890000000 3840x2160 depth=32 rowBytes=16384\n",
        ),
        (
            format::bar(
                1,
                &BarInfo {
                    index: 1,
                    register: 0x14,
                    physical: 0x1890000000,
                    length: 0x1000_0000,
                },
                true,
            ),
            "NVFBProbe: BAR1 reg=0x14 phys=0x1890000000 len=0x10000000   <== CONSOLE IS HERE\n",
        ),
        (
            format::boot_id(&BootId::decode(0x1ba0_0100, 0x42)),
            "NVFBProbe: BOOT0=0x1ba00100 BOOT42=0x00000042 arch=0x3b impl=0xa\n",
        ),
        (
            format::wpr2(&Wpr2::decode(0x1000, 0x8000_1000)),
            "NVFBProbe: WPR2 lo=0x00001000 hi=0x80001000 enabled=1\n",
        ),
        (
            format::gsp_cpuctl(1),
            "NVFBProbe: GSP RISC-V CPUCTL=0x00000001\n",
        ),
        (
            format::usable_framebuffer(&FramebufferGeometry::decode(16384, 0x0808)),
            "NVFBProbe: usable-FB=16384 MiB VGA-workspace-reg=0x00000808 valid=1 offset=0x80000\n",
        ),
        (
            format::head(&HeadState {
                head: 0,
                state: 0x300,
            }),
            "NVFBProbe: head0 state=0x00000300 mode=3\n",
        ),
        (
            format::sec2_fuse(&FuseVersion::decode(5)),
            "NVFBProbe: SEC2 ucode3 fuse raw=0x00000005 version=3\n",
        ),
        (
            format::gsp_reset(1, 2, 3, 4, 5, 6, true),
            "NVFBProbe: GSP reset-only before hwcfg2=0x00000001 cpuctl=0x00000002 after hwcfg2=0x00000003 cpuctl=0x00000004 bcr=0x00000005 rm=0x00000006 ok=1\n",
        ),
        (
            format::vbios_captured(0x10_0000, 0x200, 1),
            "NVFBProbe: captured VBIOS bytes=1048576 standard-chain=512 images=1\n",
        ),
        (
            format::fwsec(
                true, true, false, false, true, true, true, false, 4, 0x1438, 0x1fa828, 0x1fa824,
            ),
            "NVFBProbe: FWSEC vbios=1 layout=1 reset=0 busmaster=0/1/1 stage=1 execute=0 dma=4 scratch=0x00001438 wpr2=001fa828:001fa824\n",
        ),
        (
            format::dma_survey(true, 0x10_0000, true, true, 0x20_0000, 0x3f_f000),
            "NVFBProbe: DMA-map small=1 addr=0x100000 scatter=1 pages=1 first=0x200000 last=0x3ff000\n",
        ),
        (
            format::end(0x0003),
            "NVFBProbe: cmd=0003  ==== end ==== declining attachment\n",
        ),
        (
            format::NO_PLATFORM_EXPERT.to_string(),
            "NVFBProbe: no platform expert\n",
        ),
        (
            format::BAR0_MAP_UNAVAILABLE.to_string(),
            "NVFBProbe: BAR0 map unavailable; register survey skipped\n",
        ),
        (
            format::PROM_CHAIN_INVALID.to_string(),
            "NVFBProbe: PROM did not contain a valid PCI ROM chain\n",
        ),
    ];
    for (actual, expected) in cases {
        assert_eq!(actual, expected);
    }
}

#[test]
fn round_trip_of_captured_values() {
    // The numbers in NVFramebuffer.cpp's header comment, re-derived from the
    // registers the probe reads.
    let boot = BootId::decode(0x1ba0_0100, 0x42);
    assert_eq!(boot.architecture, 0x3b);
    assert_eq!(boot.implementation, 0xa);
    let geometry = FramebufferGeometry::decode(16384, 0x0808);
    assert!(geometry.workspace_valid());
    assert_eq!(geometry.workspace_offset(), 0x80_000);
    let wpr2 = Wpr2::decode(0x1000, 0x8000_1000);
    assert!(wpr2.enabled());
    let fuse = FuseVersion::decode(0x100);
    assert_eq!(fuse.version, 9);
}

#[test]
fn every_formatter_has_a_source_template() {
    for template in format::IMPLEMENTED_TEMPLATES {
        assert!(
            LOG_LITERALS.contains(template),
            "{template} is not a literal in the probe sources"
        );
    }
    // All source log literals are implemented, not just a subset.
    for literal in LOG_LITERALS {
        assert!(
            format::IMPLEMENTED_TEMPLATES.contains(literal),
            "{literal} has no formatter"
        );
    }
}
