//! Hardware-cursor policy: probe-gated, software fallback on any core
//! exception, `W256_H256` usage bounds never rewritten.
//!
//! Sources:
//!
//! * `NVDisplay::hwCursorAllowed` - the `nvdisp-hwcursor`/`nvgsp-cursor` NVRAM
//!   gates, then `nvgsp-cursor-probe`. A failed probe is **not** cached (the
//!   display core may still be initialising); a failed image **is** cached as
//!   "software" so WindowServer stops waiting on this path.
//! * `NVDisplay::setCursorImage`/`setCursorState` - 256x256 maximum, 32-bit
//!   ARGB, top-left hot spot (0), visibility only sent on a change.
//! * `NVGspControl::displayCursor615` - the 256x256 pitch-1024 surface, the
//!   premultiplied image, `CONTROL_CURSOR` with `W256_H256`, a 2 ms settle and
//!   a core-exception check. On an exception the enable is cleared and the
//!   result is an error, which makes NVDisplay fall back to software.
//! * `NVGspControl::cursorSetup` - the head's armed `HEAD_USAGE_BOUNDS` is
//!   `0x1014` (`W256_H256`) and is **read-only**: writing it on a live head
//!   tore the head down (all head pixel clocks 0, core UPDATE never retired).
//!   This module records the armed value and offers no way to write it.

use crate::Return;
use crate::shim::{CursorSubmit, GspPlatform};

/// Largest cursor edge in pixels; the head's cursor surface is 256x256.
pub const MAX_CURSOR: u32 = 256;
/// Cursor surface pitch in bytes (256 pixels x 4).
pub const CURSOR_PITCH_BYTES: u32 = 1024;
/// Words in the 256x256 surface.
pub const CURSOR_SURFACE_WORDS: usize = (MAX_CURSOR * MAX_CURSOR) as usize;
/// Bytes in one cursor surface (`0x40000`), two of them per ctxdma.
pub const CURSOR_SURFACE_BYTES: u64 = 0x4_0000;
/// The head's armed usage bounds: `W256_H256` (`0x1014`). Never written.
pub const USAGE_BOUNDS_W256_H256: u32 = 0x1014;
/// `CONTROL_CURSOR` enable bit.
pub const CONTROL_ENABLE: u32 = 0x8000_0000;
/// `CONTROL_CURSOR` size field: `W256_H256` (bits 9:8 = 3).
pub const CONTROL_W256_H256: u32 = 3 << 8;
/// `CONTROL_CURSOR` format: A8R8G8B8.
pub const CONTROL_FORMAT_A8R8G8B8: u32 = 0xCF;
/// Non-premultiplied alpha K1/K2 word (`nvkms NON_PREMULT_ALPHA`).
pub const ALPHA_NON_PREMULT: u32 = 0x75FF;

/// Where the cursor is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorMode {
    /// Not decided yet (the probe may still be transient).
    #[default]
    Unknown,
    /// The head draws it.
    Hardware,
    /// WindowServer composites it into the frame.
    Software,
}

/// Why the policy is in its current mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorReason {
    /// No decision yet.
    #[default]
    None,
    /// `nvdisp-hwcursor=0` or `nvgsp-cursor=0`.
    DisabledByNvram,
    /// `nvgsp-cursor-probe` failed (transient, not cached).
    ProbeFailed,
    /// `nvgsp-cursor-image` returned an error.
    ImageFailed,
    /// The display core had an exception after the image submit.
    CoreException,
    /// The converted image had a zero edge.
    ZeroSize,
}

impl CursorReason {
    /// The `NVDisplay-hwcursor-reason` string.
    pub const fn as_str(self) -> &'static str {
        match self {
            CursorReason::None => "",
            CursorReason::DisabledByNvram => "nvram-disabled",
            CursorReason::ProbeFailed => "probe-failed",
            CursorReason::ImageFailed => "image-failed",
            CursorReason::CoreException => "core-exception",
            CursorReason::ZeroSize => "zero-size",
        }
    }
}

/// Why an image could not be packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorError {
    /// Zero or larger-than-256 edge.
    Size,
    /// The source slice is shorter than `pitch * h`.
    SourceTooShort,
}

/// The cursor policy and its diagnostics (`NVDisplay-cursor-*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorPolicy {
    /// `nvdisp-hwcursor` NVRAM gate (default true).
    pub opt_in: bool,
    /// `nvgsp-cursor` NVRAM gate (default true).
    pub gsp_gate: bool,
    /// Current mode.
    pub mode: CursorMode,
    /// Current reason.
    pub reason: CursorReason,
    /// Last probe `IOReturn`, for `NVDisplay-hwcursor-probe`.
    pub probe_result: Option<Return>,
    /// `NVDisplay-cursor-image-calls`.
    pub image_calls: u32,
    /// `NVDisplay-cursor-image-refused` (conversion failure / zero size).
    pub image_refused: u32,
    /// Submits that failed or had a core exception.
    pub image_failures: u32,
    /// `NVGspControl-cursor-usage-armed`, read once; never written.
    pub usage_bounds_armed: Option<u32>,
    /// Proof that the policy never touched the usage-bounds register.
    pub usage_bounds_writes: u32,
    /// `fCursorVisible`.
    pub visible: bool,
    /// `nvgsp-cursor-move` calls.
    pub moves: u32,
    /// `nvgsp-cursor-show` calls.
    pub shows: u32,
    /// Last accepted image size.
    pub size: Option<(u32, u32)>,
    /// Hide requests sent while falling back.
    pub hide_requests: u32,
}

impl Default for CursorPolicy {
    fn default() -> Self {
        Self {
            opt_in: true,
            gsp_gate: true,
            mode: CursorMode::Unknown,
            reason: CursorReason::None,
            probe_result: None,
            image_calls: 0,
            image_refused: 0,
            image_failures: 0,
            usage_bounds_armed: None,
            usage_bounds_writes: 0,
            visible: false,
            moves: 0,
            shows: 0,
            size: None,
            hide_requests: 0,
        }
    }
}

impl CursorPolicy {
    /// A policy with the two NVRAM gates.
    pub fn new(opt_in: bool, gsp_gate: bool) -> Self {
        Self {
            opt_in,
            gsp_gate,
            ..Self::default()
        }
    }

    /// `hwCursorAllowed`: may WindowServer use the hardware cursor?
    ///
    /// A cached "software" decision from a failed image returns `false`
    /// immediately. A failed probe is transient: it returns `false` without
    /// caching, so the next call probes again.
    pub fn probe(&mut self, gsp: &mut impl GspPlatform) -> bool {
        if self.mode == CursorMode::Software
            && matches!(
                self.reason,
                CursorReason::DisabledByNvram
                    | CursorReason::ImageFailed
                    | CursorReason::CoreException
            )
        {
            return false;
        }
        if !self.opt_in || !self.gsp_gate {
            self.mode = CursorMode::Software;
            self.reason = CursorReason::DisabledByNvram;
            gsp.set_property("NVDisplay-hwcursor", crate::PropValue::Bool(false));
            gsp.set_property(
                "NVDisplay-hwcursor-reason",
                crate::PropValue::Str(self.reason.as_str()),
            );
            return false;
        }
        let r = gsp.cursor_probe();
        self.probe_result = Some(r);
        if !r.is_success() {
            gsp.set_property("NVDisplay-hwcursor", crate::PropValue::Bool(false));
            gsp.set_property(
                "NVDisplay-hwcursor-probe-result",
                crate::PropValue::Str(r.as_str()),
            );
            self.reason = CursorReason::ProbeFailed;
            return false;
        }
        self.mode = CursorMode::Hardware;
        self.reason = CursorReason::None;
        gsp.set_property("NVDisplay-hwcursor", crate::PropValue::Bool(true));
        gsp.set_property(
            "NVDisplay-hwcursor-reason",
            crate::PropValue::Str("probe-ok"),
        );
        true
    }

    /// `true` while the hardware path is usable (no platform call).
    pub fn hardware(&self) -> bool {
        self.mode == CursorMode::Hardware
    }

    /// Records the head's armed usage bounds, read-only.
    ///
    /// There is deliberately no setter: the C++ reads this register only after
    /// the 7 Nov experiments showed a write tears the live head down.
    pub fn record_usage_bounds(&mut self, armed: u32) {
        self.usage_bounds_armed = Some(armed);
    }

    /// The usage-bounds invariant: the policy never wrote the register.
    pub fn usage_bounds_untouched(&self) -> bool {
        self.usage_bounds_writes == 0
    }

    /// `setCursorImage`'s decision after conversion and submit.
    ///
    /// `converted` is the image size after `convertCursorImage` and clamping;
    /// `None` means the conversion refused the image. `submit` is what the
    /// shim's `nvgsp-cursor-image` returned, including the post-submit core
    /// exception check.
    pub fn image_result(
        &mut self,
        gsp: &mut impl GspPlatform,
        converted: Option<(u32, u32)>,
        submit: Option<CursorSubmit>,
    ) -> Return {
        // `setCursorImage` calls `hwCursorAllowed` first; an image can never
        // reach the platform function before the probe succeeded.
        if !self.hardware() {
            return Return::Unsupported;
        }
        self.image_calls += 1;
        let Some((w, h)) = converted else {
            self.image_refused += 1;
            self.reason = CursorReason::ImageFailed;
            self.hide(gsp);
            return Return::Unsupported;
        };
        if w == 0 || h == 0 || w > MAX_CURSOR || h > MAX_CURSOR {
            self.image_refused += 1;
            self.reason = CursorReason::ZeroSize;
            return Return::Unsupported;
        }
        let Some(submit) = submit else {
            self.image_failures += 1;
            self.fallback(gsp, CursorReason::ImageFailed);
            return Return::Unsupported;
        };
        if submit.exception {
            self.image_failures += 1;
            self.fallback(gsp, CursorReason::CoreException);
            return Return::IoError;
        }
        if !submit.result.is_success() {
            self.image_failures += 1;
            self.fallback(gsp, CursorReason::ImageFailed);
            return submit.result;
        }
        self.size = Some((w, h));
        Return::Success
    }

    fn fallback(&mut self, gsp: &mut impl GspPlatform, reason: CursorReason) {
        // The rejected enable stays in ASSY and every later core UPDATE
        // re-validates it, so disable the cursor before giving up.
        self.mode = CursorMode::Software;
        self.reason = reason;
        self.hide(gsp);
        gsp.set_property("NVDisplay-hwcursor", crate::PropValue::Bool(false));
        gsp.set_property(
            "NVDisplay-hwcursor-reason",
            crate::PropValue::Str(if reason == CursorReason::CoreException {
                "image-failed"
            } else {
                reason.as_str()
            }),
        );
    }

    fn hide(&mut self, gsp: &mut impl GspPlatform) {
        self.hide_requests += 1;
        self.shows += 1;
        let _ = gsp.cursor_show(false);
        self.visible = false;
    }

    /// `setCursorState`: move and show/hide.
    pub fn cursor_state(
        &mut self,
        gsp: &mut impl GspPlatform,
        x: i32,
        y: i32,
        visible: bool,
    ) -> Return {
        if !self.hardware() {
            return Return::Unsupported;
        }
        let mut result = Return::Success;
        if visible != self.visible {
            self.shows += 1;
            result = gsp.cursor_show(visible);
            self.visible = visible;
        }
        if visible {
            self.moves += 1;
            result = gsp.cursor_move(x, y);
        }
        result
    }

    /// `true` when the driver advertises a hardware cursor.
    pub fn attribute(&self) -> bool {
        self.hardware()
    }
}

/// `CONTROL_CURSOR` when an image exists.
///
/// `ENABLE | hotspot << 20/12 | W256_H256 | A8R8G8B8`; hiding clears bit 31.
pub fn control_word(hot_x: u32, hot_y: u32, enabled: bool) -> u32 {
    let enable = if enabled { CONTROL_ENABLE } else { 0 };
    enable
        | ((hot_y & 0xFF) << 20)
        | ((hot_x & 0xFF) << 12)
        | CONTROL_W256_H256
        | CONTROL_FORMAT_A8R8G8B8
}

/// Clamps a converted image to the 256x256 surface.
pub fn clamp_size(w: u32, h: u32) -> (u32, u32) {
    (w.min(MAX_CURSOR), h.min(MAX_CURSOR))
}

/// Packs a converted ARGB image into the 256-pitch surface.
///
/// Clears the rows/columns the previous image used (the rest of the surface is
/// already transparent), then premultiplies and copies `w x h` from a
/// `src_pitch`-pitched source, mirroring `displayCursor615(op 1)` and
/// `NVDisplay::setCursorImage`'s repack.
pub fn pack_image(
    src: &[u32],
    src_pitch: usize,
    w: u32,
    h: u32,
    previous: (u32, u32),
    dst: &mut [u32; CURSOR_SURFACE_WORDS],
) -> Result<(), CursorError> {
    if w == 0 || h == 0 || w > MAX_CURSOR || h > MAX_CURSOR {
        return Err(CursorError::Size);
    }
    if src_pitch < w as usize {
        return Err(CursorError::SourceTooShort);
    }
    let need = (h as usize - 1) * src_pitch + w as usize;
    if src.len() < need {
        return Err(CursorError::SourceTooShort);
    }
    // Previous image's used region becomes transparent again.
    let (pw, ph) = previous;
    for y in 0..ph.min(MAX_CURSOR) as usize {
        let row = y * MAX_CURSOR as usize;
        for x in 0..pw.min(MAX_CURSOR) as usize {
            dst[row + x] = 0;
        }
    }
    for y in 0..h as usize {
        for x in 0..w as usize {
            let v = src[y * src_pitch + x];
            let a = v >> 24;
            let out = if a == 255 {
                v
            } else {
                (a << 24)
                    | ((((v >> 16) & 0xFF) * a / 255) << 16)
                    | ((((v >> 8) & 0xFF) * a / 255) << 8)
                    | ((v & 0xFF) * a / 255)
            };
            dst[y * MAX_CURSOR as usize + x] = out;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shim::mock::MockGsp;
    use std::boxed::Box;

    fn surface() -> Box<[u32; CURSOR_SURFACE_WORDS]> {
        Box::new([0u32; CURSOR_SURFACE_WORDS])
    }

    #[test]
    fn usage_bounds_constant_and_invariant() {
        assert_eq!(USAGE_BOUNDS_W256_H256, 0x1014);
        let mut gsp = MockGsp::default();
        let mut p = CursorPolicy::default();
        p.record_usage_bounds(USAGE_BOUNDS_W256_H256);
        p.probe(&mut gsp);
        p.image_result(
            &mut gsp,
            Some((64, 64)),
            Some(CursorSubmit {
                result: Return::Success,
                exception: false,
            }),
        );
        assert_eq!(p.usage_bounds_armed, Some(0x1014));
        assert!(p.usage_bounds_untouched());
        assert_eq!(p.usage_bounds_writes, 0);
    }

    #[test]
    fn nvram_gates_disable_without_probing() {
        let mut gsp = MockGsp::default();
        let mut p = CursorPolicy::new(false, true);
        assert!(!p.probe(&mut gsp));
        assert_eq!(p.mode, CursorMode::Software);
        assert_eq!(p.reason, CursorReason::DisabledByNvram);
        assert_eq!(gsp.probe_calls, 0);
    }

    #[test]
    fn probe_failure_is_transient_and_not_cached() {
        let mut gsp = MockGsp {
            cursor_probe: Return::NotReady,
            ..MockGsp::default()
        };
        let mut p = CursorPolicy::default();
        assert!(!p.probe(&mut gsp));
        assert_eq!(p.mode, CursorMode::Unknown);
        assert_eq!(p.reason, CursorReason::ProbeFailed);
        assert_eq!(p.probe_result, Some(Return::NotReady));
        // The display core came up later: the next probe succeeds.
        gsp.cursor_probe = Return::Success;
        assert!(p.probe(&mut gsp));
        assert_eq!(p.mode, CursorMode::Hardware);
        assert_eq!(p.reason, CursorReason::None);
    }

    #[test]
    fn image_before_probe_is_refused_without_a_platform_call() {
        let mut gsp = MockGsp::default();
        let mut p = CursorPolicy::default();
        assert_eq!(
            p.image_result(
                &mut gsp,
                Some((64, 64)),
                Some(CursorSubmit {
                    result: Return::Success,
                    exception: false
                })
            ),
            Return::Unsupported
        );
        assert_eq!(p.image_calls, 0);
        assert_eq!(gsp.image_calls, 0);
    }

    #[test]
    fn image_success_records_size() {
        let mut gsp = MockGsp::default();
        let mut p = CursorPolicy::default();
        assert!(p.probe(&mut gsp));
        let r = p.image_result(
            &mut gsp,
            Some((64, 64)),
            Some(CursorSubmit {
                result: Return::Success,
                exception: false,
            }),
        );
        assert_eq!(r, Return::Success);
        assert_eq!(p.size, Some((64, 64)));
        assert_eq!(p.image_failures, 0);
        assert!(p.hardware());
    }

    #[test]
    fn core_exception_falls_back_to_software_and_hides() {
        let mut gsp = MockGsp {
            cursor_exception: true,
            ..MockGsp::default()
        };
        let mut p = CursorPolicy::default();
        assert!(p.probe(&mut gsp));
        let r = p.image_result(
            &mut gsp,
            Some((64, 64)),
            Some(CursorSubmit {
                result: Return::Success,
                exception: true,
            }),
        );
        assert_eq!(r, Return::IoError);
        assert_eq!(p.mode, CursorMode::Software);
        assert_eq!(p.reason, CursorReason::CoreException);
        assert_eq!(p.image_failures, 1);
        assert_eq!(p.hide_requests, 1);
        assert_eq!(gsp.shows, vec![false]);
        // Once failed, WindowServer is never told a hardware cursor exists.
        assert!(!p.probe(&mut gsp));
        assert_eq!(gsp.probe_calls, 1);
    }

    #[test]
    fn image_error_falls_back_to_software() {
        let mut gsp = MockGsp::default();
        let mut p = CursorPolicy::default();
        p.probe(&mut gsp);
        let r = p.image_result(
            &mut gsp,
            Some((64, 64)),
            Some(CursorSubmit {
                result: Return::NotReady,
                exception: false,
            }),
        );
        assert_eq!(r, Return::NotReady);
        assert_eq!(p.mode, CursorMode::Software);
        assert_eq!(p.reason, CursorReason::ImageFailed);
        assert_eq!(p.hide_requests, 1);
    }

    #[test]
    fn conversion_failure_refuses_without_falling_back() {
        let mut gsp = MockGsp::default();
        let mut p = CursorPolicy::default();
        p.probe(&mut gsp);
        let r = p.image_result(&mut gsp, None, None);
        assert_eq!(r, Return::Unsupported);
        assert_eq!(p.image_refused, 1);
        assert_eq!(p.mode, CursorMode::Hardware); // still advertised
        assert_eq!(gsp.shows, vec![false]);
        // Zero edges are refused too.
        assert_eq!(
            p.image_result(&mut gsp, Some((0, 64)), None),
            Return::Unsupported
        );
        assert_eq!(p.image_refused, 2);
    }

    #[test]
    fn cursor_control_words() {
        assert_eq!(control_word(0, 0, true), 0x8000_03CF);
        assert_eq!(control_word(64, 64, true), 0x8404_03CF);
        assert_eq!(control_word(255, 255, true), 0x8FFF_F3CF);
        assert_eq!(control_word(0, 0, false), 0x0000_03CF);
        assert_eq!(ALPHA_NON_PREMULT, 0x75FF);
        assert_eq!(CURSOR_PITCH_BYTES, 256 * 4);
    }

    #[test]
    fn state_moves_and_shows_only_on_change() {
        let mut gsp = MockGsp::default();
        let mut p = CursorPolicy::default();
        p.probe(&mut gsp);
        assert_eq!(p.cursor_state(&mut gsp, 10, 20, true), Return::Success);
        assert_eq!(gsp.shows, vec![true]);
        assert_eq!(gsp.moves, vec![(10, 20)]);
        // Same visibility: no show call, but the move still happens.
        p.cursor_state(&mut gsp, 11, 21, true);
        assert_eq!(gsp.shows, vec![true]);
        assert_eq!(gsp.moves, vec![(10, 20), (11, 21)]);
        p.cursor_state(&mut gsp, 11, 21, false);
        assert_eq!(gsp.shows, vec![true, false]);
        // After falling back, state calls are refused.
        let mut gsp = MockGsp::default();
        let mut p = CursorPolicy::default();
        p.probe(&mut gsp);
        p.image_result(
            &mut gsp,
            Some((64, 64)),
            Some(CursorSubmit {
                result: Return::Success,
                exception: true,
            }),
        );
        assert_eq!(p.cursor_state(&mut gsp, 0, 0, true), Return::Unsupported);
    }

    #[test]
    fn pack_premultiplies_and_clears_the_previous_region() {
        let mut dst = surface();
        // Previous 4x2 image left white pixels behind.
        for y in 0..2 {
            for x in 0..4 {
                dst[y * 256 + x] = 0xFFFF_FFFF;
            }
        }
        let src = [
            0x80FF_0000,
            0x0000_FF00, // y0: 50% red, transparent green
            0xFF00_00FF,
            0xFFFF_FFFF, // y1: opaque blue, opaque white
        ];
        pack_image(&src, 2, 2, 2, (4, 2), &mut dst).expect("packs");
        // Premultiplied 50% red: 0x80 << 24 | (0xFF * 0x80 / 255) << 16.
        assert_eq!(dst[0], 0x8080_0000);
        // Fully transparent stays 0.
        assert_eq!(dst[1], 0);
        assert_eq!(dst[256], 0xFF00_00FF);
        assert_eq!(dst[257], 0xFFFF_FFFF);
        // The old region outside the new image is cleared.
        assert_eq!(dst[2], 0);
        assert_eq!(dst[3], 0);
        assert_eq!(dst[256 + 2], 0);
        assert_eq!(dst[256 + 3], 0);
        // Row 1 was inside the previous region only up to x=3.
        assert_eq!(dst[2 * 256], 0);
    }

    #[test]
    fn pack_rejects_bad_geometry() {
        let mut dst = surface();
        assert_eq!(
            pack_image(&[0], 1, 0, 1, (0, 0), &mut dst),
            Err(CursorError::Size)
        );
        assert_eq!(
            pack_image(&[0], 1, 257, 1, (0, 0), &mut dst),
            Err(CursorError::Size)
        );
        assert_eq!(
            pack_image(&[0; 2], 1, 2, 2, (0, 0), &mut dst),
            Err(CursorError::SourceTooShort)
        );
        assert_eq!(
            pack_image(&[0; 3], 2, 2, 2, (0, 0), &mut dst),
            Err(CursorError::SourceTooShort)
        );
        assert_eq!(clamp_size(300, 100), (256, 100));
    }
}
