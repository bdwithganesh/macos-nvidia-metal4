//! The exact text `IOLog` produces, as pure functions.
//!
//! Each function mirrors one `IOLog` call in `NVFBProbe.cpp`. The format
//! specifiers matter: the boot log is photographed (no serial port on this
//! machine) and parsed later, so a changed digit count breaks the reader.
//!
//! | C | Rust | Notes |
//! |---|---|---|
//! | `%04x` | `{:04x}` | zero-padded, lowercase |
//! | `%06x` | `{:06x}` | at least six digits |
//! | `%08x` | `{:08x}` | zero-padded |
//! | `%x` | `{:x}` | no padding |
//! | `%llx` / `%lu` | `{:x}` / `{}` | u64 on both sides |
//! | `%u` / `%d` | `{}` | |
//! | `%s` | `{}` | |
//!
//! Booleans are printed through `%u` in the source (C++ `bool` promotes to
//! `int`, so the value is `0` or `1`), never as `true`/`false`.
//!
//! Every template also exists as a string literal in `NVFBProbe.cpp`; the
//! literal inventory test in `tests/keys_scan.rs` ties the two together.

use crate::display::ConsoleInfo;
use crate::pci::BarInfo;
use crate::regs::{BootId, FramebufferGeometry, FuseVersion, HeadState, Wpr2};

/// `NVFBProbe: no platform expert\n`.
pub const NO_PLATFORM_EXPERT: &str = "NVFBProbe: no platform expert\n";
/// `NVFBProbe: BAR0 map unavailable; register survey skipped\n`.
pub const BAR0_MAP_UNAVAILABLE: &str = "NVFBProbe: BAR0 map unavailable; register survey skipped\n";
/// `NVFBProbe: PROM did not contain a valid PCI ROM chain\n`.
pub const PROM_CHAIN_INVALID: &str = "NVFBProbe: PROM did not contain a valid PCI ROM chain\n";
/// `IOLog("NVFBProbe: BAR%d ... %s\n", ..., holdsConsole ? "   <== CONSOLE IS HERE" : "")`.
pub const CONSOLE_MARKER: &str = "   <== CONSOLE IS HERE";

/// The C format strings these functions implement, verbatim.
///
/// `tests/format_goldens.rs` asserts this list is a subset of
/// [`crate::keys::LOG_LITERALS`], so a formatter cannot drift from a template
/// that is not in the sources.
pub const IMPLEMENTED_TEMPLATES: &[&str] = &[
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

fn flag(value: bool) -> u32 {
    u32::from(value)
}

/// `==== begin ====`, with the class code word (`configRead32(0x08) >> 8`).
pub fn begin(vendor: u16, device: u16, class_rev: u32) -> String {
    format!(
        "NVFBProbe: ==== begin ==== vendor={vendor:04x} device={device:04x} class={class_rev:06x}\n"
    )
}

/// The firmware console geometry.
pub fn console_info(info: &ConsoleInfo) -> String {
    format!(
        "NVFBProbe: console base=0x{:x} {}x{} depth={} rowBytes={}\n",
        info.base, info.width, info.height, info.depth, info.row_bytes
    )
}

/// One BAR survey line. `holds_console` selects the marker suffix.
pub fn bar(index: u8, info: &BarInfo, holds_console: bool) -> String {
    let marker = if holds_console { CONSOLE_MARKER } else { "" };
    format!(
        "NVFBProbe: BAR{} reg=0x{:02x} phys=0x{:x} len=0x{:x}{}\n",
        index, info.register, info.physical, info.length, marker
    )
}

pub fn boot_id(id: &BootId) -> String {
    format!(
        "NVFBProbe: BOOT0=0x{:08x} BOOT42=0x{:08x} arch=0x{:x} impl=0x{:x}\n",
        id.boot0, id.boot42, id.architecture, id.implementation
    )
}

pub fn wpr2(wpr2: &Wpr2) -> String {
    format!(
        "NVFBProbe: WPR2 lo=0x{:08x} hi=0x{:08x} enabled={}\n",
        wpr2.low,
        wpr2.high,
        flag(wpr2.enabled())
    )
}

pub fn gsp_cpuctl(value: u32) -> String {
    format!("NVFBProbe: GSP RISC-V CPUCTL=0x{value:08x}\n")
}

pub fn usable_framebuffer(geometry: &FramebufferGeometry) -> String {
    format!(
        "NVFBProbe: usable-FB={} MiB VGA-workspace-reg=0x{:08x} valid={} offset=0x{:x}\n",
        geometry.usable_fb_mb,
        geometry.vga_workspace_register,
        flag(geometry.workspace_valid()),
        geometry.workspace_offset()
    )
}

pub fn head(head: &HeadState) -> String {
    format!(
        "NVFBProbe: head{} state=0x{:08x} mode={}\n",
        head.head,
        head.state,
        head.mode()
    )
}

pub fn sec2_fuse(fuse: &FuseVersion) -> String {
    format!(
        "NVFBProbe: SEC2 ucode3 fuse raw=0x{:08x} version={}\n",
        fuse.raw, fuse.version
    )
}

/// The mutating reset path's summary line.
#[allow(clippy::too_many_arguments)]
pub fn gsp_reset(
    before_hwcfg2: u32,
    before_cpuctl: u32,
    after_hwcfg2: u32,
    after_cpuctl: u32,
    bcr: u32,
    rm: u32,
    ready: bool,
) -> String {
    format!(
        "NVFBProbe: GSP reset-only before hwcfg2=0x{before_hwcfg2:08x} cpuctl=0x{before_cpuctl:08x} \
         after hwcfg2=0x{after_hwcfg2:08x} cpuctl=0x{after_cpuctl:08x} bcr=0x{bcr:08x} rm=0x{rm:08x} \
         ok={}\n",
        flag(ready)
    )
}

pub fn vbios_captured(bytes: usize, standard_chain: usize, images: u32) -> String {
    format!(
        "NVFBProbe: captured VBIOS bytes={bytes} standard-chain={standard_chain} images={images}\n"
    )
}

#[allow(clippy::too_many_arguments)]
pub fn fwsec(
    vbios_ok: bool,
    layout_ok: bool,
    reset_ready: bool,
    bus_master_before: bool,
    bus_master: bool,
    bus_master_restored: bool,
    stage_ok: bool,
    execute_ok: bool,
    dma_transfers: u32,
    scratch: u32,
    wpr2_hi: u32,
    wpr2_lo: u32,
) -> String {
    format!(
        "NVFBProbe: FWSEC vbios={} layout={} reset={} busmaster={}/{}/{} stage={} execute={} dma={} \
         scratch=0x{scratch:08x} wpr2={wpr2_hi:08x}:{wpr2_lo:08x}\n",
        flag(vbios_ok),
        flag(layout_ok),
        flag(reset_ready),
        flag(bus_master_before),
        flag(bus_master),
        flag(bus_master_restored),
        flag(stage_ok),
        flag(execute_ok),
        dma_transfers
    )
}

#[allow(clippy::too_many_arguments)]
pub fn dma_survey(
    small_ok: bool,
    small_bus: u64,
    scatter_ok: bool,
    pages_ok: bool,
    first_bus: u64,
    last_bus: u64,
) -> String {
    format!(
        "NVFBProbe: DMA-map small={} addr=0x{:x} scatter={} pages={} first=0x{:x} last=0x{:x}\n",
        flag(small_ok),
        small_bus,
        flag(scatter_ok),
        flag(pages_ok),
        first_bus,
        last_bus
    )
}

/// `==== end ==== declining attachment` with the command register.
pub fn end(command: u16) -> String {
    format!("NVFBProbe: cmd={command:04x}  ==== end ==== declining attachment\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console() -> ConsoleInfo {
        ConsoleInfo {
            base: 0x1890000000,
            width: 3840,
            height: 2160,
            depth: 32,
            row_bytes: 16384,
        }
    }

    #[test]
    fn begin_line_is_zero_padded() {
        assert_eq!(
            begin(0x10de, 0x2704, 0x030000),
            "NVFBProbe: ==== begin ==== vendor=10de device=2704 class=030000\n"
        );
        // `%06x` is a minimum width, not a mask.
        assert_eq!(
            begin(0x1, 0x2, 0x1_030000),
            "NVFBProbe: ==== begin ==== vendor=0001 device=0002 class=1030000\n"
        );
        assert_eq!(
            begin(0, 0, 0),
            "NVFBProbe: ==== begin ==== vendor=0000 device=0000 class=000000\n"
        );
    }

    #[test]
    fn console_line_matches_pe_video_format() {
        assert_eq!(
            console_info(&console()),
            "NVFBProbe: console base=0x1890000000 3840x2160 depth=32 rowBytes=16384\n"
        );
    }

    #[test]
    fn bar_line_with_and_without_marker() {
        let bar0 = BarInfo {
            index: 0,
            register: 0x10,
            physical: 0x0,
            length: 0x1000_0000,
        };
        assert_eq!(
            bar(0, &bar0, false),
            "NVFBProbe: BAR0 reg=0x10 phys=0x0 len=0x10000000\n"
        );
        let bar1 = BarInfo {
            index: 1,
            register: 0x14,
            physical: 0x1890000000,
            length: 0x1000_0000,
        };
        assert_eq!(
            bar(1, &bar1, true),
            "NVFBProbe: BAR1 reg=0x14 phys=0x1890000000 len=0x10000000   <== CONSOLE IS HERE\n"
        );
    }

    #[test]
    fn boot_id_line() {
        let id = BootId::decode(0x1b00_0000 | (0xa << 20) | (1 << 8), 0x42);
        assert_eq!(
            boot_id(&id),
            "NVFBProbe: BOOT0=0x1ba00100 BOOT42=0x00000042 arch=0x3b impl=0xa\n"
        );
    }

    #[test]
    fn wpr2_line_prints_enabled_as_number() {
        let line = wpr2(&Wpr2::decode(0x1000, 0x8000_1000));
        assert_eq!(
            line,
            "NVFBProbe: WPR2 lo=0x00001000 hi=0x80001000 enabled=1\n"
        );
        assert!(wpr2(&Wpr2::decode(0, 0)).ends_with("enabled=0\n"));
    }

    #[test]
    fn gsp_lines() {
        assert_eq!(gsp_cpuctl(1), "NVFBProbe: GSP RISC-V CPUCTL=0x00000001\n");
        assert_eq!(
            usable_framebuffer(&FramebufferGeometry::decode(16_384, 0x0808)),
            "NVFBProbe: usable-FB=16384 MiB VGA-workspace-reg=0x00000808 valid=1 offset=0x80000\n"
        );
        assert_eq!(
            head(&HeadState {
                head: 2,
                state: 0x300
            }),
            "NVFBProbe: head2 state=0x00000300 mode=3\n"
        );
        assert_eq!(
            sec2_fuse(&FuseVersion::decode(5)),
            "NVFBProbe: SEC2 ucode3 fuse raw=0x00000005 version=3\n"
        );
    }

    #[test]
    fn reset_and_fwsec_lines() {
        assert_eq!(
            gsp_reset(1, 2, 3, 4, 5, 6, true),
            "NVFBProbe: GSP reset-only before hwcfg2=0x00000001 cpuctl=0x00000002 \
after hwcfg2=0x00000003 cpuctl=0x00000004 bcr=0x00000005 rm=0x00000006 ok=1\n"
        );
        assert_eq!(
            fwsec(
                true, true, true, false, true, true, true, false, 12, 0x1438, 0x1fa828, 0x1fa824
            ),
            "NVFBProbe: FWSEC vbios=1 layout=1 reset=1 busmaster=0/1/1 stage=1 execute=0 dma=12 \
scratch=0x00001438 wpr2=001fa828:001fa824\n"
        );
    }

    #[test]
    fn vbios_and_dma_lines() {
        assert_eq!(
            vbios_captured(0x10_0000, 0x400, 2),
            "NVFBProbe: captured VBIOS bytes=1048576 standard-chain=1024 images=2\n"
        );
        assert_eq!(
            dma_survey(true, 0x10_0000, true, true, 0x20_0000, 0x3f_f000),
            "NVFBProbe: DMA-map small=1 addr=0x100000 scatter=1 pages=1 first=0x200000 last=0x3ff000\n"
        );
    }

    #[test]
    fn end_line_has_two_spaces_before_end_marker() {
        assert_eq!(
            end(0x0003),
            "NVFBProbe: cmd=0003  ==== end ==== declining attachment\n"
        );
    }

    #[test]
    fn fixed_lines_have_no_placeholders() {
        assert_eq!(NO_PLATFORM_EXPERT, "NVFBProbe: no platform expert\n");
        assert_eq!(
            BAR0_MAP_UNAVAILABLE,
            "NVFBProbe: BAR0 map unavailable; register survey skipped\n"
        );
        assert_eq!(
            PROM_CHAIN_INVALID,
            "NVFBProbe: PROM did not contain a valid PCI ROM chain\n"
        );
    }
}
