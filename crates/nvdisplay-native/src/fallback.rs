//! Probe ordering and the NVFramebuffer fallback.
//!
//! `NVDisplay` and `NVFramebuffer` are two `IOFramebuffer` personalities on the
//! same `IOPCIDevice` (`0x270410DE`):
//!
//! | class | `IOProbeScore` | gate |
//! |---|---:|---|
//! | `NVDA` (NVDisplay) | 110000 | `/options:nvdisp` must exist; removed unless it is `persist` |
//! | `NVFramebuffer` | 100000 | none: it claims the device whenever it is probed |
//!
//! So the fallback decision happens at **probe** time. When `nvdisp` is absent,
//! NVDisplay's `probe` returns `nullptr` and NVFramebuffer wins. When NVDisplay
//! claims but its `start` cannot find a usable aperture, IOKit does not
//! re-probe the lower-scored personality: IONDRVFramebuffer (which attached
//! before the AuxKC loaded) is what remains, and the one-shot `nvdisp` variable
//! has already been consumed.
//!
//! The aperture rules are the `start` paths:
//!
//! * NVDisplay prefers the native615 framebuffer NVGspControl publishes, then
//!   falls back to the GOP console, following a BAR1 that NVGspControl moved.
//! * NVFramebuffer only ever uses the GOP console inside IOPCIFamily's BAR1; it
//!   has no NVGspControl dependency and no moved-BAR1 handling.

use crate::modes::{BootRaster, Path};
use crate::shim::{ConsoleInfo, FramebufferHost};
use crate::{PropValue, Range, Return};

/// NVIDIA's PCI vendor id.
pub const NV_VENDOR_ID: u16 = 0x10DE;
/// The AD103 RTX 4080 device id both personalities match.
pub const RTX_4080_DEVICE_ID: u16 = 0x2704;
/// `IOProbeScore` of the NVDisplay personality (bundles FB9-FB11).
pub const NV_DISPLAY_PROBE_SCORE: i32 = 110_000;
/// `IOProbeScore` of the NVFramebuffer personality.
pub const NV_FRAMEBUFFER_PROBE_SCORE: i32 = 100_000;
/// `nativeFramebuffer615` refuses widths/heights above this.
pub const MAX_NATIVE615_DIMENSION: u64 = 8192;
/// `ConsoleInfo::base` flag mask NVDisplay clears (`& ~3`).
pub const NV_DISPLAY_BASE_MASK: u64 = !3;
/// `ConsoleInfo::base` flag mask NVFramebuffer clears (`& ~1`).
pub const NV_FRAMEBUFFER_BASE_MASK: u64 = !1;

/// The sysmem framebuffer NVGspControl publishes for the native615 path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Native615Fb {
    /// `NVGspControl-display615-fb-phys`.
    pub phys: u64,
    /// `NVGspControl-display615-fb-bytes`.
    pub bytes: u64,
    /// `NVGspControl-display615-fb-width`.
    pub width: u64,
    /// `NVGspControl-display615-fb-height`.
    pub height: u64,
    /// `NVGspControl-display615-fb-rowbytes`.
    pub row_bytes: u64,
}

/// `nativeFramebuffer615` validation: a 32-bpp surface at most 8192 in each
/// dimension, with a full row and an in-bounds size.
pub fn native615_valid(fb: &Native615Fb) -> bool {
    if fb.phys == 0
        || fb.width == 0
        || fb.height == 0
        || fb.bytes == 0
        || fb.width > MAX_NATIVE615_DIMENSION
        || fb.height > MAX_NATIVE615_DIMENSION
    {
        return false;
    }
    let row = match fb.width.checked_mul(4) {
        Some(v) => v,
        None => return false,
    };
    if fb.row_bytes < row {
        return false;
    }
    match fb.row_bytes.checked_mul(fb.height) {
        Some(visible) => visible <= fb.bytes,
        None => false,
    }
}

/// The `/options:nvdisp` gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NvdispGate {
    /// `nvdisp` exists but is not `persist`: removed by `probe`, so a failed
    /// start cannot be retried by a reboot.
    OneShot,
    /// `nvdisp=persist`: kept for repeated boots.
    Persist,
}

/// Who owns the framebuffer after probe/start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// NVDisplay claimed and found an aperture.
    NvDisplay,
    /// NVDisplay declined (no `nvdisp`) and the GOP fallback claimed.
    NvFramebuffer,
    /// Neither; IONDRVFramebuffer stays attached.
    IonDrv,
}

/// The facts a probe/start decision needs.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProbeFacts {
    /// PCI vendor id.
    pub vendor: u16,
    /// PCI device id.
    pub device: u16,
    /// The `/options:nvdisp` gate, if present.
    pub gate: Option<NvdispGate>,
    /// NVGspControl's native615 framebuffer, if published.
    pub native615: Option<Native615Fb>,
    /// `PE_Video` console geometry.
    pub console: Option<ConsoleInfo>,
    /// IOPCIFamily BAR1.
    pub bar1: Option<Range>,
    /// `NVGspControl-bar1-phys`/`-bytes`.
    pub gsp_bar1: Option<Range>,
}

/// The aperture and geometry a framebuffer will scan out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geometry {
    /// Active width.
    pub width: u32,
    /// Active height.
    pub height: u32,
    /// Row stride in bytes.
    pub row_bytes: u32,
}

impl Geometry {
    /// The boot raster used by the mode table.
    pub fn boot_raster(&self) -> BootRaster {
        BootRaster {
            width: self.width,
            height: self.height,
            row_bytes: self.row_bytes,
        }
    }
}

/// The result of the probe/start decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    /// Which framebuffer owns the device.
    pub owner: Owner,
    /// The scan-out path, when an aperture was found.
    pub path: Option<Path>,
    /// The aperture handed to `IOFramebuffer`.
    pub aperture: Option<Range>,
    /// The raster inside the aperture.
    pub geometry: Option<Geometry>,
    /// The one-shot `nvdisp` was consumed (removed) by the probe.
    pub gate_consumed: bool,
    /// A short reason for logs/tests.
    pub reason: &'static str,
}

impl Decision {
    fn declined(reason: &'static str) -> Self {
        Self {
            owner: Owner::IonDrv,
            path: None,
            aperture: None,
            geometry: None,
            gate_consumed: false,
            reason,
        }
    }
}

/// The two personalities in probe order (highest score first).
pub const fn probe_scores() -> [(&'static str, i32); 2] {
    [
        ("NVDisplay", NV_DISPLAY_PROBE_SCORE),
        ("NVFramebuffer", NV_FRAMEBUFFER_PROBE_SCORE),
    ]
}

/// `GET_CONSOLE_INFO` base masking; the two classes differ (`~3` vs `~1`).
fn console_base(console: &ConsoleInfo, mask: u64) -> u64 {
    console.base & mask
}

fn console_geometry(console: &ConsoleInfo) -> Option<Geometry> {
    if console.width == 0 || console.height == 0 || console.row_bytes == 0 || console.depth != 32 {
        return None;
    }
    if u64::from(console.width) * 4 > u64::from(console.row_bytes) {
        return None;
    }
    if u64::from(console.width) * 4 > 0xFFFF_FFFF {
        return None;
    }
    if u64::from(console.height).checked_mul(u64::from(console.row_bytes))? == 0 {
        return None;
    }
    Some(Geometry {
        width: console.width,
        height: console.height,
        row_bytes: console.row_bytes,
    })
}

/// Resolve the GOP console to an aperture.
///
/// `gsp_bar1` is `None` for the NVFramebuffer class, which cannot follow a
/// moved BAR1. `mask` is the class's `v_baseAddr` flag mask.
fn console_aperture(
    console: &ConsoleInfo,
    bar1: Option<Range>,
    gsp_bar1: Option<Range>,
    mask: u64,
) -> Option<(Range, Geometry, &'static str)> {
    let geometry = console_geometry(console)?;
    let visible = u64::from(console.height).checked_mul(u64::from(console.row_bytes))?;
    let base = console_base(console, mask);
    let bar1 = bar1?;
    let moved = match gsp_bar1 {
        Some(gsp) => gsp.bytes != 0 && gsp.start != bar1.start,
        None => false,
    };
    if moved {
        let gsp = gsp_bar1?;
        // Console already re-pointed into the moved BAR1.
        if base >= gsp.start
            && base - gsp.start <= gsp.bytes
            && visible <= gsp.bytes - (base - gsp.start)
        {
            return Some((Range::new(base, visible), geometry, "moved-bar1"));
        }
        // Console still points at the old BAR1 address; follow the move.
        if base >= bar1.start && base - bar1.start <= bar1.bytes {
            let off = base - bar1.start;
            if off <= gsp.bytes
                && visible <= gsp.bytes - off
                && gsp.start.checked_add(off).is_some()
            {
                return Some((
                    Range::new(gsp.start + off, visible),
                    geometry,
                    "bar1-moved-followed",
                ));
            }
        }
        return None;
    }
    if base < bar1.start
        || base - bar1.start > bar1.bytes
        || visible > bar1.bytes - (base - bar1.start)
    {
        return None;
    }
    Some((Range::new(base, visible), geometry, "gop-console"))
}

/// The NVFramebuffer path: console inside IOPCIFamily's BAR1 only.
fn framebuffer_fallback(f: &ProbeFacts) -> Decision {
    let Some(console) = f.console else {
        return Decision::declined("nvdisplay-gate-absent-no-console");
    };
    match console_aperture(&console, f.bar1, None, NV_FRAMEBUFFER_BASE_MASK) {
        Some((aperture, geometry, _)) => Decision {
            owner: Owner::NvFramebuffer,
            path: Some(Path::GopConsole),
            aperture: Some(aperture),
            geometry: Some(geometry),
            gate_consumed: false,
            reason: "nvdisplay-gate-absent",
        },
        None => Decision::declined("nvdisplay-gate-absent-unusable-console"),
    }
}

/// Decides who owns the framebuffer, from gathered facts.
///
/// NVDisplay is considered first because its probe score is higher. It declines
/// when the gate is absent; when present it consumes a one-shot gate and then
/// either takes the native615 framebuffer or the GOP console. A claimed but
/// unstartable NVDisplay is **not** replaced by NVFramebuffer.
pub fn decide(f: &ProbeFacts) -> Decision {
    if f.vendor != NV_VENDOR_ID || f.device != RTX_4080_DEVICE_ID {
        return Decision::declined("not-ours");
    }
    let Some(gate) = f.gate else {
        return framebuffer_fallback(f);
    };
    let gate_consumed = gate == NvdispGate::OneShot;
    if let Some(fb) = f.native615 {
        if native615_valid(&fb) {
            return Decision {
                owner: Owner::NvDisplay,
                path: Some(Path::Native615),
                aperture: Some(Range::new(fb.phys, fb.bytes)),
                geometry: Some(Geometry {
                    width: fb.width as u32,
                    height: fb.height as u32,
                    row_bytes: fb.row_bytes as u32,
                }),
                gate_consumed,
                reason: "native615-framebuffer",
            };
        }
    }
    if let Some(console) = f.console {
        if let Some((aperture, geometry, why)) =
            console_aperture(&console, f.bar1, f.gsp_bar1, NV_DISPLAY_BASE_MASK)
        {
            return Decision {
                owner: Owner::NvDisplay,
                path: Some(Path::GopConsole),
                aperture: Some(aperture),
                geometry: Some(geometry),
                gate_consumed,
                reason: why,
            };
        }
    }
    Decision {
        owner: Owner::IonDrv,
        path: None,
        aperture: None,
        geometry: None,
        gate_consumed,
        reason: "nvdisplay-start-failed",
    }
}

/// Reads and consumes the `/options:nvdisp` gate, exactly like `probe`.
///
/// Any value whose first seven bytes are `persist` keeps the variable; every
/// other value is removed immediately (one-shot) so a hang during takeover is
/// undone by a plain reset.
pub fn probe_gate(host: &mut impl FramebufferHost) -> Option<NvdispGate> {
    let mut buf = [0u8; 32];
    let n = host.nvram_get("nvdisp", &mut buf)?;
    let persist = n >= 7 && &buf[..7] == b"persist";
    if persist {
        Some(NvdispGate::Persist)
    } else {
        host.nvram_remove("nvdisp");
        Some(NvdispGate::OneShot)
    }
}

/// `probe` + `start`'s aperture selection, using the host for the IOKit side.
///
/// `native615` is what the shim read from NVGspControl's properties (the
/// service may not exist yet, in which case pass `None`).
pub fn probe_and_decide(
    host: &mut impl FramebufferHost,
    native615: Option<Native615Fb>,
) -> Decision {
    let gate = probe_gate(host);
    let facts = ProbeFacts {
        vendor: NV_VENDOR_ID,
        device: RTX_4080_DEVICE_ID,
        gate,
        native615,
        console: host.console_info(),
        bar1: host.bar1(),
        gsp_bar1: host.gsp_bar1(),
    };
    let decision = decide(&facts);
    if let Some(gate) = gate {
        host.set_property(
            "NVDisplay-takeover-armed",
            PropValue::Str(if gate == NvdispGate::Persist {
                "persist"
            } else {
                "one-shot"
            }),
        );
    }
    decision
}

/// Convenience for the shim's error path: did a claimed NVDisplay start fail?
pub fn is_claimed_start_failure(decision: &Decision) -> bool {
    decision.owner == Owner::IonDrv && decision.gate_consumed
}

/// `true` when the decision leaves the GOP fallback in charge.
pub fn is_gop_fallback(decision: &Decision) -> bool {
    decision.owner == Owner::NvFramebuffer && decision.path == Some(Path::GopConsole)
}

/// The `nvdisp-hz` boot-arg range (`24..=240`).
pub fn refresh_override_valid(hz: u32) -> bool {
    (24..=240).contains(&hz)
}

/// A defensive `kIOReturn` check the shim can use for a start failure.
pub fn start_failure_result(decision: &Decision) -> Return {
    if decision.owner == Owner::IonDrv {
        Return::Unsupported
    } else {
        Return::Success
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shim::mock::{MockHost, OwnedProp};

    fn console() -> ConsoleInfo {
        ConsoleInfo {
            base: 0x1_0000_0000,
            width: 3840,
            height: 2160,
            row_bytes: 15_360,
            depth: 32,
        }
    }

    fn bar1() -> Range {
        Range::new(0x1_0000_0000, 256 << 20)
    }

    fn native() -> Native615Fb {
        Native615Fb {
            phys: 0x2_0000_0000,
            bytes: 80 << 20,
            width: 3840,
            height: 2160,
            row_bytes: 15_360,
        }
    }

    #[test]
    fn probe_scores_order_nvdisplay_first() {
        let scores = probe_scores();
        assert_eq!(scores[0], ("NVDisplay", 110_000));
        assert_eq!(scores[1], ("NVFramebuffer", 100_000));
        assert!(scores[0].1 > scores[1].1);
    }

    #[test]
    fn other_device_is_declined() {
        let facts = ProbeFacts {
            vendor: NV_VENDOR_ID,
            device: 0x2684,
            gate: Some(NvdispGate::Persist),
            native615: Some(native()),
            console: Some(console()),
            bar1: Some(bar1()),
            gsp_bar1: None,
        };
        let d = decide(&facts);
        assert_eq!(d.owner, Owner::IonDrv);
        assert_eq!(d.reason, "not-ours");
    }

    #[test]
    fn absent_gate_hands_the_gop_console_to_nvframebuffer() {
        let facts = ProbeFacts {
            vendor: NV_VENDOR_ID,
            device: RTX_4080_DEVICE_ID,
            gate: None,
            native615: Some(native()), // ignored: NVDisplay declined
            console: Some(console()),
            bar1: Some(bar1()),
            gsp_bar1: None,
        };
        let d = decide(&facts);
        assert_eq!(d.owner, Owner::NvFramebuffer);
        assert_eq!(d.path, Some(Path::GopConsole));
        assert_eq!(d.aperture, Some(Range::new(0x1_0000_0000, 33_177_600)));
        assert_eq!(
            d.geometry,
            Some(Geometry {
                width: 3840,
                height: 2160,
                row_bytes: 15_360
            })
        );
        assert!(!d.gate_consumed);
        assert!(is_gop_fallback(&d));
    }

    #[test]
    fn absent_gate_with_a_bad_console_leaves_iondrv() {
        let mut c = console();
        c.depth = 24;
        let facts = ProbeFacts {
            vendor: NV_VENDOR_ID,
            device: RTX_4080_DEVICE_ID,
            gate: None,
            native615: None,
            console: Some(c),
            bar1: Some(bar1()),
            gsp_bar1: None,
        };
        assert_eq!(decide(&facts).owner, Owner::IonDrv);
        // Short row bytes are refused too (the 0.180.12 check).
        let mut c = console();
        c.row_bytes = 15_359;
        let facts = ProbeFacts {
            console: Some(c),
            ..facts
        };
        assert_eq!(decide(&facts).owner, Owner::IonDrv);
    }

    #[test]
    fn one_shot_gate_is_consumed_before_start() {
        let mut host = MockHost::default();
        host.nvram.insert("nvdisp".into(), b"1".to_vec());
        host.console = Some(console());
        host.bar1 = Some(bar1());
        let d = probe_and_decide(&mut host, Some(native()));
        assert_eq!(d.owner, Owner::NvDisplay);
        assert_eq!(d.path, Some(Path::Native615));
        assert!(d.gate_consumed);
        assert_eq!(host.removed, vec!["nvdisp".to_string()]);
        assert_eq!(
            host.prop("NVDisplay-takeover-armed"),
            Some(&OwnedProp::Str("one-shot".into()))
        );
        // The next boot sees no gate and NVFramebuffer wins.
        let d = probe_and_decide(&mut host, Some(native()));
        assert_eq!(d.owner, Owner::NvFramebuffer);
    }

    #[test]
    fn persist_gate_survives() {
        let mut host = MockHost::default();
        host.nvram.insert("nvdisp".into(), b"persist".to_vec());
        host.console = Some(console());
        host.bar1 = Some(bar1());
        let d = probe_and_decide(&mut host, None);
        assert_eq!(d.owner, Owner::NvDisplay);
        assert_eq!(d.path, Some(Path::GopConsole));
        assert!(!d.gate_consumed);
        assert!(host.removed.is_empty());
        assert_eq!(
            host.prop("NVDisplay-takeover-armed"),
            Some(&OwnedProp::Str("persist".into()))
        );
    }

    #[test]
    fn native615_framebuffer_wins_over_the_console() {
        let facts = ProbeFacts {
            vendor: NV_VENDOR_ID,
            device: RTX_4080_DEVICE_ID,
            gate: Some(NvdispGate::Persist),
            native615: Some(native()),
            console: Some(console()),
            bar1: Some(bar1()),
            gsp_bar1: None,
        };
        let d = decide(&facts);
        assert_eq!(d.owner, Owner::NvDisplay);
        assert_eq!(d.path, Some(Path::Native615));
        assert_eq!(d.aperture, Some(Range::new(0x2_0000_0000, 80 << 20)));
        assert_eq!(d.reason, "native615-framebuffer");
    }

    #[test]
    fn invalid_native615_falls_back_to_the_console() {
        let mut fb = native();
        fb.row_bytes = 15_359; // shorter than width * 4
        let facts = ProbeFacts {
            vendor: NV_VENDOR_ID,
            device: RTX_4080_DEVICE_ID,
            gate: Some(NvdispGate::Persist),
            native615: Some(fb),
            console: Some(console()),
            bar1: Some(bar1()),
            gsp_bar1: None,
        };
        let d = decide(&facts);
        assert_eq!(d.owner, Owner::NvDisplay);
        assert_eq!(d.path, Some(Path::GopConsole));

        // A surface larger than the published bytes is refused.
        let mut fb = native();
        fb.bytes = 15_360 * 2160 - 1;
        assert!(!native615_valid(&fb));
        // 8192 is the inclusive dimension limit.
        let mut fb = native();
        fb.width = 8192;
        fb.row_bytes = 8192 * 4;
        fb.bytes = fb.row_bytes * 2160;
        assert!(native615_valid(&fb));
        fb.width = 8193;
        assert!(!native615_valid(&fb));
    }

    #[test]
    fn moved_bar1_is_followed_by_nvdisplay() {
        let c = console();
        let old = bar1();
        let moved = Range::new(0x3_0000_0000, 512 << 20);
        let facts = ProbeFacts {
            vendor: NV_VENDOR_ID,
            device: RTX_4080_DEVICE_ID,
            gate: Some(NvdispGate::Persist),
            native615: None,
            console: Some(c),
            bar1: Some(old),
            gsp_bar1: Some(moved),
        };
        let d = decide(&facts);
        assert_eq!(d.owner, Owner::NvDisplay);
        // The console still points at the old BAR1 address, so the aperture
        // moves by the same offset into the new BAR1.
        assert_eq!(d.aperture, Some(Range::new(moved.start, 33_177_600)));
        assert_eq!(d.reason, "bar1-moved-followed");

        // A console already re-pointed into the moved BAR1 stays there.
        let mut c2 = c;
        c2.base = moved.start + 0x1000;
        let facts2 = ProbeFacts {
            console: Some(c2),
            ..facts
        };
        let d = decide(&facts2);
        assert_eq!(
            d.aperture,
            Some(Range::new(moved.start + 0x1000, 33_177_600))
        );
        assert_eq!(d.reason, "moved-bar1");
    }

    #[test]
    fn nvframebuffer_cannot_follow_a_moved_bar1() {
        // No gate: the fallback class has no GSP dependency and must not guess
        // at a moved aperture.
        let facts = ProbeFacts {
            vendor: NV_VENDOR_ID,
            device: RTX_4080_DEVICE_ID,
            gate: None,
            native615: None,
            console: Some(console()),
            bar1: Some(Range::new(0x3_0000_0000, 64 << 20)), // console not here
            gsp_bar1: Some(Range::new(0x3_0000_0000, 64 << 20)),
        };
        assert_eq!(decide(&facts).owner, Owner::IonDrv);
    }

    #[test]
    fn claimed_start_failure_is_not_a_fallback() {
        let facts = ProbeFacts {
            vendor: NV_VENDOR_ID,
            device: RTX_4080_DEVICE_ID,
            gate: Some(NvdispGate::OneShot),
            native615: None,
            console: None,
            bar1: None,
            gsp_bar1: None,
        };
        let d = decide(&facts);
        assert_eq!(d.owner, Owner::IonDrv);
        assert!(d.gate_consumed);
        assert!(is_claimed_start_failure(&d));
        assert_eq!(d.reason, "nvdisplay-start-failed");
        assert_eq!(start_failure_result(&d), Return::Unsupported);
    }

    #[test]
    fn gop_fallback_geometry_is_a_valid_scanout_surface() {
        let facts = ProbeFacts {
            vendor: NV_VENDOR_ID,
            device: RTX_4080_DEVICE_ID,
            gate: None,
            native615: None,
            console: Some(console()),
            bar1: Some(bar1()),
            gsp_bar1: None,
        };
        let d = decide(&facts);
        let g = d.geometry.expect("fallback geometry");
        let a = d.aperture.expect("fallback aperture");
        assert!(crate::surface::window_surface_valid(
            g.row_bytes,
            g.width,
            g.height,
            crate::surface::FORMAT_A8R8G8B8,
            8192,
            4320
        ));
        assert!(crate::surface::fits_aperture(a, g.row_bytes, g.height));
        assert_eq!(
            g.boot_raster(),
            BootRaster {
                width: 3840,
                height: 2160,
                row_bytes: 15_360
            }
        );
    }

    #[test]
    fn refresh_override_range_and_masks() {
        assert!(!refresh_override_valid(23));
        assert!(refresh_override_valid(24));
        assert!(refresh_override_valid(240));
        assert!(!refresh_override_valid(241));
        assert_eq!(0x1_0000_0003u64 & NV_DISPLAY_BASE_MASK, 0x1_0000_0000);
        assert_eq!(0x1_0000_0003u64 & NV_FRAMEBUFFER_BASE_MASK, 0x1_0000_0002);
    }
}
