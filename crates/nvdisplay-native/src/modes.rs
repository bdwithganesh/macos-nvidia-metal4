//! Mode table construction, ordering and the `setDisplayMode` decision.
//!
//! Ported from `NVDisplay.cpp`:
//!
//! * `kNVDMode` (1) is the boot/native raster; extra EDID modes use
//!   `0x100 + timing index`; built-in scaled modes use `0x200 + index`.
//! * an extra mode must be a detailed, non-interlaced timing that fits
//!   `8192x4320` and `93400 <= pixel clock < 864000` kHz, and must not be the
//!   native timing (`extraModeOKLocked`, 8192x4320 and 864 MHz ceilings).
//! * `getDisplayModes` writes mode 1 first, then the scaled list on the
//!   native615 path or the extra modes on the GOP path, in EDID table order,
//!   never more than the count last advertised (`fModeCount`).
//! * `pickDefaultModeLocked` selects the first eligible extra timing of an
//!   NVRAM-requested `WxH`; otherwise the default flag stays on mode 1.
//! * scaled modes are downsampling only: at most 1.5667x per axis, width a
//!   multiple of 16, inside the aperture, no inset/rotation.

use crate::edid::{self, Info, Timing};

/// The boot/native display mode id (`kNVDisplayMode`).
pub const NATIVE_MODE_ID: u32 = 1;
/// Extra EDID timing modes start here (`kNVExtraModeBase`).
pub const EXTRA_MODE_BASE: u32 = 0x100;
/// Built-in/OS-installed scaled modes start here (`kNVScaledModeBase`).
pub const SCALED_MODE_BASE: u32 = 0x200;
/// Largest extra-mode width the scan-out allocator accepts.
pub const MAX_MODE_WIDTH: u32 = 8192;
/// Largest extra-mode height the scan-out allocator accepts.
pub const MAX_MODE_HEIGHT: u32 = 4320;
/// Lowest programmable pixel clock: the VPLL post divider floor.
pub const MIN_MODE_PCLK_KHZ: u32 = 93_400;
/// Highest extra-mode pixel clock: 4-lane HBR3 at 30 bpp, DSC excluded.
pub const MAX_MODE_PCLK_KHZ: u32 = 864_000;
/// Scaled-mode slots (`kNVMaxScaled`).
pub const MAX_SCALED: usize = 16;
/// Maximum mode-list entries: mode 1 plus the 32-entry EDID table plus scaled.
pub const MAX_MODES: usize = 1 + edid::MAX_TIMINGS + MAX_SCALED;
/// Per-axis scaled-mode limit, 1.5667x in ten-thousandths.
pub const SCALED_LIMIT_PER_10K: u64 = 15_667;

/// Which aperture the framebuffer is scanning out of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    /// `fNative615`: NVGspControl publishes a sysmem framebuffer that the head
    /// copies to VRAM; only the native raster and scaled modes are listed.
    Native615,
    /// The legacy path: the EFI GOP console aperture, with extra EDID modes.
    GopConsole,
}

/// The framebuffer's boot raster (`fBootW`/`fBootH`/`fRowBytes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BootRaster {
    /// Active width.
    pub width: u32,
    /// Active height.
    pub height: u32,
    /// Row stride in bytes.
    pub row_bytes: u32,
}

/// `IODisplayModeInformation` flags, as booleans (the shim maps them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ModeFlags {
    /// `kDisplayModeValidFlag`.
    pub valid: bool,
    /// `kDisplayModeSafeFlag`.
    pub safe: bool,
    /// `kDisplayModeDefaultFlag`.
    pub default: bool,
    /// `kDisplayModeNativeFlag`.
    pub native: bool,
}

/// The subset of `IODisplayModeInformation` the policy computes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeInfo {
    /// Nominal width in pixels.
    pub nominal_width: u32,
    /// Nominal height in lines.
    pub nominal_height: u32,
    /// Refresh as 16.16 fixed point.
    pub refresh_fixed16: u32,
    /// Mode flags.
    pub flags: ModeFlags,
}

/// The subset of `IODetailedTimingInformationV2` the policy computes.
///
/// `appleTimingID` is `kIOTimingIDInvalid` in every path that produces this
/// value, so it is not stored; the shim writes that constant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimingInfo {
    /// A detailed timing is present (`kIODetailedTimingValid`).
    pub detailed: bool,
    /// Pixel clock in Hz.
    pub pixel_clock_hz: u64,
    /// Minimum pixel clock in Hz (equal to the pixel clock).
    pub min_pixel_clock_hz: u64,
    /// Maximum pixel clock in Hz (equal to the pixel clock).
    pub max_pixel_clock_hz: u64,
    /// Horizontal active pixels.
    pub horizontal_active: u32,
    /// Horizontal blanking pixels.
    pub horizontal_blanking: u32,
    /// Horizontal front porch.
    pub horizontal_sync_offset: u32,
    /// Horizontal sync width.
    pub horizontal_sync_pulse_width: u32,
    /// Vertical active lines.
    pub vertical_active: u32,
    /// Vertical blanking lines.
    pub vertical_blanking: u32,
    /// Vertical front porch.
    pub vertical_sync_offset: u32,
    /// Vertical sync width.
    pub vertical_sync_pulse_width: u32,
    /// Digital separate sync with positive H polarity.
    pub h_sync_positive: bool,
    /// Digital separate sync with positive V polarity.
    pub v_sync_positive: bool,
    /// Scaling information valid, `(horizontalScaled, verticalScaled)`.
    pub scaled: Option<(u32, u32)>,
}

impl TimingInfo {
    /// A timing-less answer: `appleTimingID = kIOTimingIDInvalid`, no detailed
    /// timing, which is what `getTimingInfoForDisplayMode` returns before the
    /// EDID is known.
    pub const fn empty() -> Self {
        Self {
            detailed: false,
            pixel_clock_hz: 0,
            min_pixel_clock_hz: 0,
            max_pixel_clock_hz: 0,
            horizontal_active: 0,
            horizontal_blanking: 0,
            horizontal_sync_offset: 0,
            horizontal_sync_pulse_width: 0,
            vertical_active: 0,
            vertical_blanking: 0,
            vertical_sync_offset: 0,
            vertical_sync_pulse_width: 0,
            h_sync_positive: false,
            v_sync_positive: false,
            scaled: None,
        }
    }

    fn from_timing(t: &Timing) -> Self {
        let clock = u64::from(t.pixel_clock_khz) * 1000;
        Self {
            detailed: true,
            pixel_clock_hz: clock,
            min_pixel_clock_hz: clock,
            max_pixel_clock_hz: clock,
            horizontal_active: u32::from(t.h_active),
            horizontal_blanking: u32::from(t.h_blank),
            horizontal_sync_offset: u32::from(t.h_sync_offset),
            horizontal_sync_pulse_width: u32::from(t.h_sync_width),
            vertical_active: u32::from(t.v_active),
            vertical_blanking: u32::from(t.v_blank),
            vertical_sync_offset: u32::from(t.v_sync_offset),
            vertical_sync_pulse_width: u32::from(t.v_sync_width),
            h_sync_positive: t.h_sync_positive(),
            v_sync_positive: t.v_sync_positive(),
            scaled: None,
        }
    }
}

/// The subset of `IOPixelInformation` the policy computes.
///
/// `pixelType` is `kIORGBDirectPixels`, `bitsPerPixel` 32, three 8-bit
/// components with masks `0x00FF0000/0x0000FF00/0x000000FF` and
/// `IO32BitDirectPixels` as the format string; those constants live in the
/// shim because they are IOKit ABI, not policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelInfo {
    /// Row stride in bytes for the surface the OS should draw.
    pub bytes_per_row: u32,
    /// Active width.
    pub active_width: u32,
    /// Active height.
    pub active_height: u32,
}

/// A detailed timing installed by the OS through `setDetailedTimings`.
///
/// The id is `__reservedA[0]` (`detailedTimingModeID`). Built-in entries have
/// `pixel_clock_hz == 0` and reuse the native detailed timing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OsTiming {
    /// `detailedTimingModeID`.
    pub id: u32,
    /// Pixel clock in Hz (0 for built-ins).
    pub pixel_clock_hz: u64,
    /// Horizontal active.
    pub h_active: u32,
    /// Horizontal blanking.
    pub h_blank: u32,
    /// Horizontal front porch.
    pub h_sync_offset: u32,
    /// Horizontal sync width.
    pub h_sync_width: u32,
    /// Vertical active.
    pub v_active: u32,
    /// Vertical blanking.
    pub v_blank: u32,
    /// Vertical front porch.
    pub v_sync_offset: u32,
    /// Vertical sync width.
    pub v_sync_width: u32,
    /// Positive H polarity.
    pub h_sync_positive: bool,
    /// Positive V polarity.
    pub v_sync_positive: bool,
    /// Scan-out width the head scales down to the native raster.
    pub h_scaled: u32,
    /// Scan-out height.
    pub v_scaled: u32,
    /// Horizontal inset (`horizontalScaledInset`), refused.
    pub h_scaled_inset: bool,
    /// Vertical inset (`verticalScaledInset`), refused.
    pub v_scaled_inset: bool,
    /// Any rotation (`kIOScaleRotateFlags`), refused.
    pub rotate: bool,
}

impl OsTiming {
    /// The detailed-timing answer for an OS-installed entry.
    pub fn timing_info(&self) -> TimingInfo {
        TimingInfo {
            detailed: true,
            pixel_clock_hz: self.pixel_clock_hz,
            min_pixel_clock_hz: self.pixel_clock_hz,
            max_pixel_clock_hz: self.pixel_clock_hz,
            horizontal_active: self.h_active,
            horizontal_blanking: self.h_blank,
            horizontal_sync_offset: self.h_sync_offset,
            horizontal_sync_pulse_width: self.h_sync_width,
            vertical_active: self.v_active,
            vertical_blanking: self.v_blank,
            vertical_sync_offset: self.v_sync_offset,
            vertical_sync_pulse_width: self.v_sync_width,
            h_sync_positive: self.h_sync_positive,
            v_sync_positive: self.v_sync_positive,
            scaled: Some((self.h_scaled, self.v_scaled)),
        }
    }
}

/// One scaled-mode slot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScaledMode {
    /// Mode id (built-ins `0x200 + i`, OS entries their own id).
    pub id: u32,
    /// The timing as the OS gave it (or the built-in geometry).
    pub timing: OsTiming,
}

/// The scaled-mode table: built-ins first, then OS-installed timings.
#[derive(Clone, Copy, Debug)]
pub struct ScaledTable {
    /// Slots.
    pub modes: [ScaledMode; MAX_SCALED],
    /// `[0, builtin)` are the driver's own "looks like" modes.
    pub builtin: usize,
    /// Used slots.
    pub count: usize,
}

impl Default for ScaledTable {
    fn default() -> Self {
        Self {
            modes: [ScaledMode::default(); MAX_SCALED],
            builtin: 0,
            count: 0,
        }
    }
}

impl ScaledTable {
    /// The driver's own HiDPI sizes for the native raster, as 2x backing stores:
    /// `2560x1440`, `2304x1296`, `3008x1692` on a 4K panel (`addBuiltinScaled`).
    ///
    /// `horizontalScaled = looks_like_w * 2 * boot_w / 3840` and the same for
    /// the height; entries that fail [`scaled_ok`] or do not exceed the native
    /// raster are skipped, so the ids stay stable.
    pub fn builtin(boot: BootRaster, aperture_bytes: u64) -> Self {
        let mut table = Self::default();
        const LOOKS_LIKE: [(u32, u32); 3] = [(2560, 1440), (2304, 1296), (3008, 1692)];
        for (i, (w, h)) in LOOKS_LIKE.iter().enumerate() {
            let t = OsTiming {
                id: SCALED_MODE_BASE + i as u32,
                h_active: boot.width,
                v_active: boot.height,
                h_scaled: w * 2 * boot.width / 3840,
                v_scaled: h * 2 * boot.height / 2160,
                ..OsTiming::default()
            };
            if table.count < MAX_SCALED
                && scaled_ok(&t, boot, aperture_bytes)
                && t.h_scaled > boot.width
            {
                table.modes[table.count] = ScaledMode {
                    id: t.id,
                    timing: t,
                };
                table.count += 1;
            }
        }
        table.builtin = table.count;
        table
    }

    /// Installs OS timings after the built-ins (`setDetailedTimings`).
    ///
    /// Ids that collide with mode 0/1 or with `0x100..0x300` are dropped, as
    /// are timings that fail [`scaled_ok`]. Returns the number installed.
    pub fn install_os(
        &mut self,
        timings: &[OsTiming],
        aperture_bytes: u64,
        boot: BootRaster,
    ) -> usize {
        let mut installed = 0usize;
        for t in timings {
            if self.count >= MAX_SCALED {
                break;
            }
            let clash = t.id == 0
                || t.id == NATIVE_MODE_ID
                || (t.id >= EXTRA_MODE_BASE && t.id < SCALED_MODE_BASE + 0x100);
            if clash || !scaled_ok(t, boot, aperture_bytes) {
                continue;
            }
            self.modes[self.count] = ScaledMode {
                id: t.id,
                timing: *t,
            };
            self.count += 1;
            installed += 1;
        }
        installed
    }

    /// Lookup by mode id.
    pub fn get(&self, mode: u32) -> Option<&ScaledMode> {
        self.modes[..self.count].iter().find(|m| m.id == mode)
    }
}

/// `scaledOK`: what the head's postcomp scaler can scan out.
///
/// The window scans `w x h` unscaled; the head scales it down to the native
/// raster. Downsampling only, at most 1.5667x per axis (larger wedges GSP-RM),
/// width a multiple of 16, inside the aperture, no inset or rotation.
pub fn scaled_ok(t: &OsTiming, boot: BootRaster, aperture_bytes: u64) -> bool {
    let w = u64::from(t.h_scaled);
    let h = u64::from(t.v_scaled);
    let bw = u64::from(boot.width);
    let bh = u64::from(boot.height);
    boot.width != 0
        && boot.height != 0
        && w != 0
        && h != 0
        && t.h_active == boot.width
        && t.v_active == boot.height
        && w >= bw
        && h >= bh
        && w * 10_000 <= bw * SCALED_LIMIT_PER_10K
        && h * 10_000 <= bh * SCALED_LIMIT_PER_10K
        && t.h_scaled & 15 == 0
        && w * h * 4 <= aperture_bytes
        && !t.h_scaled_inset
        && !t.v_scaled_inset
        && !t.rotate
}

/// Index of the EDID detailed timing that matches the boot raster.
pub fn native_index(info: &Info, boot: BootRaster) -> Option<usize> {
    edid::find_detailed(info, boot.width, boot.height)
}

/// `extraModeOKLocked`: can the head drive this EDID timing as its own mode?
pub fn extra_mode_ok(info: &Info, index: usize, native: Option<usize>) -> bool {
    let Some(t) = info.timings().get(index) else {
        return false;
    };
    t.is_detailed()
        && !t.is_interlaced()
        && u32::from(t.h_active) <= MAX_MODE_WIDTH
        && u32::from(t.v_active) <= MAX_MODE_HEIGHT
        && t.h_active > 60
        && t.pixel_clock_khz >= MIN_MODE_PCLK_KHZ
        && t.pixel_clock_khz < MAX_MODE_PCLK_KHZ
        && Some(index) != native
}

/// `modeTimingLocked`: the timing for a mode id, if the mode is valid.
pub fn mode_timing(info: &Info, mode: u32, boot: BootRaster) -> Option<Timing> {
    let native = native_index(info, boot);
    if mode == 0 || mode == NATIVE_MODE_ID {
        return native.map(|i| info.timings()[i]);
    }
    if mode < EXTRA_MODE_BASE {
        return None;
    }
    let index = (mode - EXTRA_MODE_BASE) as usize;
    if !extra_mode_ok(info, index, native) {
        return None;
    }
    info.timings().get(index).copied()
}

/// `pickDefaultModeLocked`: the first eligible extra timing of `requested`
/// size, or 0 when no override applies.
pub fn default_mode(info: &Info, requested: Option<(u32, u32)>, boot: BootRaster) -> u32 {
    let Some((w, h)) = requested else {
        return 0;
    };
    let native = native_index(info, boot);
    for (i, t) in info.timings().iter().enumerate() {
        if extra_mode_ok(info, i, native)
            && u32::from(t.h_active) == w
            && u32::from(t.v_active) == h
        {
            return EXTRA_MODE_BASE + i as u32;
        }
    }
    0
}

/// Everything `getDisplayModes`/`getInformationForDisplayMode` need.
#[derive(Clone, Copy, Debug)]
pub struct ModeEnv<'a> {
    /// Parsed EDID (possibly [`Info::default`] before the first read).
    pub info: &'a Info,
    /// Scan-out path.
    pub path: Path,
    /// Scaled-mode table (empty on the GOP path).
    pub scaled: &'a ScaledTable,
    /// Boot raster.
    pub boot: BootRaster,
    /// `fRefresh`: the 60 Hz placeholder or the `nvdisp-hz` override.
    pub refresh_hz: u32,
    /// `fRefreshOverride`: the EDID rate must be ignored.
    pub refresh_override: bool,
    /// `fDefaultMode`.
    pub default_mode: u32,
    /// `fCurMode`, for `setDisplayMode`.
    pub current_mode: u32,
    /// `fWidth`, the current scan-out width.
    pub current_width: u32,
    /// `fHeight`, the current scan-out height.
    pub current_height: u32,
}

impl<'a> ModeEnv<'a> {
    /// Native timing index.
    pub fn native_index(&self) -> Option<usize> {
        native_index(self.info, self.boot)
    }

    /// `getDisplayModeCount`.
    pub fn mode_count(&self) -> u32 {
        match self.path {
            Path::Native615 => 1 + self.scaled.count as u32,
            Path::GopConsole => {
                let native = self.native_index();
                1 + self
                    .info
                    .timings()
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| extra_mode_ok(self.info, *i, native))
                    .count() as u32
            }
        }
    }

    /// `getDisplayModes`, capped at `advertised` (the last `mode_count` value
    /// handed to IOFramebuffer). Returns the number written, 0 if `out` is too
    /// small for even mode 1.
    pub fn fill_modes(&self, advertised: u32, out: &mut [u32]) -> usize {
        let cap = if advertised == 0 {
            1
        } else {
            advertised as usize
        };
        if out.is_empty() {
            return 0;
        }
        let mut n = 0usize;
        out[n] = NATIVE_MODE_ID;
        n += 1;
        match self.path {
            Path::Native615 => {
                for m in self.scaled.modes[..self.scaled.count].iter() {
                    if n >= cap || n >= out.len() {
                        break;
                    }
                    out[n] = m.id;
                    n += 1;
                }
            }
            Path::GopConsole => {
                let native = self.native_index();
                for (i, _) in self.info.timings().iter().enumerate() {
                    if n >= cap || n >= out.len() {
                        break;
                    }
                    if extra_mode_ok(self.info, i, native) {
                        out[n] = EXTRA_MODE_BASE + i as u32;
                        n += 1;
                    }
                }
            }
        }
        n
    }

    fn refresh_for(&self, t: Option<&Timing>) -> u32 {
        if let (Some(t), false) = (t, self.refresh_override) {
            edid::refresh_fixed16(t)
        } else {
            self.refresh_hz << 16
        }
    }

    /// `getInformationForDisplayMode`.
    pub fn information(&self, mode: u32) -> Option<ModeInfo> {
        if let Some(m) = self.scaled.get(mode) {
            return Some(ModeInfo {
                nominal_width: m.timing.h_scaled,
                nominal_height: m.timing.v_scaled,
                refresh_fixed16: self
                    .refresh_for(mode_timing(self.info, NATIVE_MODE_ID, self.boot).as_ref()),
                flags: ModeFlags {
                    valid: true,
                    safe: true,
                    default: false,
                    native: false,
                },
            });
        }
        let timing = mode_timing(self.info, mode, self.boot);
        if mode != 0 && mode != NATIVE_MODE_ID && timing.is_none() {
            return None;
        }
        if mode == 0 || mode == NATIVE_MODE_ID {
            return Some(ModeInfo {
                nominal_width: self.boot.width,
                nominal_height: self.boot.height,
                refresh_fixed16: self.refresh_for(timing.as_ref()),
                flags: ModeFlags {
                    valid: true,
                    safe: true,
                    default: self.default_mode == 0,
                    native: true,
                },
            });
        }
        let t = timing?;
        Some(ModeInfo {
            nominal_width: u32::from(t.h_active),
            nominal_height: u32::from(t.v_active),
            refresh_fixed16: edid::refresh_fixed16(&t),
            flags: ModeFlags {
                valid: true,
                safe: true,
                default: mode == self.default_mode,
                native: false,
            },
        })
    }

    /// `getTimingInfoForDisplayMode`.
    ///
    /// `None` means `kIOReturnBadArgument` (an unknown mode); a known mode with
    /// no EDID timing yet returns [`TimingInfo::empty`], which is the C++'s
    /// success-with-flags-0 answer.
    pub fn timing_info(&self, mode: u32) -> Option<TimingInfo> {
        if let Some(m) = self.scaled.get(mode) {
            if (SCALED_MODE_BASE..SCALED_MODE_BASE + 0x100).contains(&mode) {
                let mut info = match mode_timing(self.info, NATIVE_MODE_ID, self.boot) {
                    Some(t) => TimingInfo::from_timing(&t),
                    None => TimingInfo::empty(),
                };
                info.scaled = Some((m.timing.h_scaled, m.timing.v_scaled));
                return Some(info);
            }
            return Some(m.timing.timing_info());
        }
        if mode != 0 && mode != NATIVE_MODE_ID && self.scaled.get(mode).is_none() {
            mode_timing(self.info, mode, self.boot)?;
        }
        match mode_timing(self.info, mode, self.boot) {
            Some(t) => Some(TimingInfo::from_timing(&t)),
            None => Some(TimingInfo::empty()),
        }
    }

    /// `getPixelInformation` (depth 0, system aperture).
    pub fn pixel_information(&self, mode: u32, depth: u32) -> Option<PixelInfo> {
        if depth != 0 {
            return None;
        }
        if let Some(m) = self.scaled.get(mode) {
            return Some(PixelInfo {
                bytes_per_row: m.timing.h_scaled * 4,
                active_width: m.timing.h_scaled,
                active_height: m.timing.v_scaled,
            });
        }
        if mode == 0 || mode == NATIVE_MODE_ID {
            return Some(PixelInfo {
                bytes_per_row: self.boot.row_bytes,
                active_width: self.boot.width,
                active_height: self.boot.height,
            });
        }
        mode_timing(self.info, mode, self.boot).map(|t| PixelInfo {
            bytes_per_row: u32::from(t.h_active) * 4,
            active_width: u32::from(t.h_active),
            active_height: u32::from(t.v_active),
        })
    }

    /// `true` when a [`SetModePlan::Scaled`] result needs the
    /// `nvgsp-scaled-mode` call: the C++ compares the requested scan-out size
    /// with `fWidth`/`fHeight` before calling.
    pub fn scaled_call_needed(&self, width: u32, height: u32) -> bool {
        width != self.current_width || height != self.current_height
    }

    /// `setDisplayMode`: what the driver must do for this mode.
    pub fn set_mode_plan(&self, mode: u32, depth: u32) -> Result<SetModePlan, SetModeRejection> {
        if depth != 0 {
            return Err(SetModeRejection::Depth);
        }
        let scaled = self.scaled.get(mode);
        let native = mode == 0 || mode == NATIVE_MODE_ID;
        if self.path == Path::Native615 && (scaled.is_some() || native) {
            let (width, height) = match scaled {
                Some(m) => (m.timing.h_scaled, m.timing.v_scaled),
                None => (self.boot.width, self.boot.height),
            };
            return Ok(SetModePlan::Scaled { width, height });
        }
        let timing = mode_timing(self.info, mode, self.boot);
        if !native && timing.is_none() {
            return Err(SetModeRejection::NoTiming);
        }
        let same = (native && (self.current_mode == 0 || self.current_mode == NATIVE_MODE_ID))
            || mode == self.current_mode;
        if !same && self.path == Path::Native615 {
            return Err(SetModeRejection::Native615NoModeset);
        }
        if !same {
            let t = timing.ok_or(SetModeRejection::NoTimingToRestore)?;
            return Ok(SetModePlan::Program {
                timing: t.mode_words(),
            });
        }
        Ok(SetModePlan::Unchanged)
    }
}

/// The action `setDisplayMode` must take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetModePlan {
    /// Same mode and depth: only the bookkeeping changes.
    Unchanged,
    /// Native615: ask NVGspControl to scan out `width x height` (head scales it
    /// to the native raster). The caller compares with the current size and
    /// skips the call when equal.
    Scaled {
        /// Scan-out width.
        width: u32,
        /// Scan-out height.
        height: u32,
    },
    /// GOP path: program a new raster with `nvgsp-set-mode`.
    Program {
        /// The `UInt32[10]` timing word.
        timing: [u32; 10],
    },
}

/// Why `setDisplayMode` was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetModeRejection {
    /// Only depth 0 exists.
    Depth,
    /// Unknown mode id.
    NoTiming,
    /// The native615 path has no modeset for extra EDID modes.
    Native615NoModeset,
    /// Switching back to mode 1 without an EDID timing to program.
    NoTimingToRestore,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::BENQ_PD2705U;

    fn boot() -> BootRaster {
        BootRaster {
            width: 3840,
            height: 2160,
            row_bytes: 15_360,
        }
    }

    fn env<'a>(info: &'a Info, path: Path, scaled: &'a ScaledTable) -> ModeEnv<'a> {
        ModeEnv {
            info,
            path,
            scaled,
            boot: boot(),
            refresh_hz: 60,
            refresh_override: false,
            default_mode: 0,
            current_mode: NATIVE_MODE_ID,
            current_width: 3840,
            current_height: 2160,
        }
    }

    fn benq() -> Info {
        edid::parse(BENQ_PD2705U).expect("fixture must parse")
    }

    #[test]
    fn golden_mode_table_order() {
        let info = benq();
        let scaled = ScaledTable::default();
        let env = env(&info, Path::GopConsole, &scaled);
        assert_eq!(env.mode_count(), 9); // mode 1 + 8 eligible detailed timings
        let mut modes = [0u32; MAX_MODES];
        let n = env.fill_modes(env.mode_count(), &mut modes);
        assert_eq!(
            &modes[..n],
            &[1, 0x111, 0x112, 0x113, 0x114, 0x115, 0x116, 0x11d, 0x11e]
        );

        // The eight eligible entries are the 4K VICs (24/25/30/50), 1080p
        // 60/50 and the two CTA DTDs; established/standard entries carry no
        // pixel clock and interlaced entries are refused.
        let expected = [
            (3840, 2160, 297_000),
            (3840, 2160, 297_000),
            (3840, 2160, 297_000),
            (3840, 2160, 594_000),
            (1920, 1080, 148_500),
            (1920, 1080, 148_500),
            (2560, 1440, 241_500),
            (1920, 2160, 277_250),
        ];
        for (k, (w, h, pclk)) in expected.iter().enumerate() {
            let id = modes[k + 1];
            let t = mode_timing(&info, id, boot()).expect("eligible timing");
            assert_eq!(
                (
                    u32::from(t.h_active),
                    u32::from(t.v_active),
                    t.pixel_clock_khz
                ),
                (*w, *h, *pclk)
            );
        }
    }

    #[test]
    fn golden_native_and_preferred_choice() {
        let info = benq();
        assert_eq!(info.preferred(), Some(0));
        let native = native_index(&info, boot()).expect("native timing");
        assert_eq!(native, 0);
        let t = info.timings()[native];
        assert_eq!((t.h_active, t.v_active), (3840, 2160));
        // The native timing is never offered as an extra mode.
        assert!(!extra_mode_ok(&info, native, Some(native)));

        // No override: mode 1 is the default and native.
        let scaled = ScaledTable::default();
        let e = env(&info, Path::GopConsole, &scaled);
        let m1 = e.information(NATIVE_MODE_ID).expect("mode 1");
        assert_eq!((m1.nominal_width, m1.nominal_height), (3840, 2160));
        assert!(m1.flags.native && m1.flags.default);
        assert_eq!(m1.refresh_fixed16, 3_931_939);

        // An override moves the default flag to the first match.
        let mut e = e;
        e.default_mode = default_mode(&info, Some((3840, 2160)), boot());
        assert_eq!(e.default_mode, 0x111);
        let m1 = e.information(NATIVE_MODE_ID).expect("mode 1");
        assert!(!m1.flags.default);
        let extra = e.information(0x111).expect("extra");
        assert!(extra.flags.default && !extra.flags.native);
        assert!(!e.information(0x11e).expect("pbp").flags.default);

        // The PbP size picks its CTA DTD.
        assert_eq!(default_mode(&info, Some((1920, 2160)), boot()), 0x11e);
        // An unavailable size leaves the default on mode 1.
        assert_eq!(default_mode(&info, Some((1280, 720)), boot()), 0);
    }

    #[test]
    fn detail_timing_info_and_mode_0_alias() {
        let info = benq();
        let scaled = ScaledTable::default();
        let e = env(&info, Path::GopConsole, &scaled);
        let t = e.timing_info(NATIVE_MODE_ID).expect("native timing");
        assert!(t.detailed);
        assert_eq!(t.pixel_clock_hz, 533_250_000);
        assert_eq!((t.horizontal_active, t.horizontal_blanking), (3840, 160));
        assert_eq!(
            (t.horizontal_sync_offset, t.horizontal_sync_pulse_width),
            (48, 32)
        );
        assert_eq!((t.vertical_active, t.vertical_blanking), (2160, 62));
        assert_eq!(
            (t.vertical_sync_offset, t.vertical_sync_pulse_width),
            (3, 5)
        );
        assert!(t.h_sync_positive && !t.v_sync_positive);
        assert_eq!(t.scaled, None);

        // Mode 0 is accepted as an alias of the native mode.
        assert_eq!(e.timing_info(0), e.timing_info(NATIVE_MODE_ID));
        assert_eq!(e.information(0), e.information(NATIVE_MODE_ID));

        // CTA 2560x1440: 241.5 MHz over 2720x1510.
        let t = e.timing_info(0x11d).expect("2560 mode");
        assert_eq!(t.pixel_clock_hz, 241_500_000);
        assert_eq!(t.horizontal_active, 2560);
        assert_eq!(t.vertical_active, 1440);

        // Established timings are not modes.
        let established: std::vec::Vec<u32> = info
            .timings()
            .iter()
            .enumerate()
            .filter(|(_, t)| t.source == crate::edid::Source::Established)
            .map(|(i, _)| EXTRA_MODE_BASE + i as u32)
            .collect();
        for id in established {
            assert!(e.information(id).is_none());
            assert!(e.timing_info(id).is_none());
        }
    }

    #[test]
    fn mode_list_excludes_8k_and_864_mhz() {
        let mut info = Info::default();
        // index 0: native 4K60
        info.timings[0] = Timing {
            pixel_clock_khz: 533_250,
            h_active: 3840,
            h_blank: 160,
            v_active: 2160,
            v_blank: 62,
            flags: crate::edid::flags::DETAILED,
            ..Timing::EMPTY
        };
        // index 1: exactly 8192x4320, under the clock cap -> allowed
        info.timings[1] = Timing {
            pixel_clock_khz: 863_999,
            h_active: 8192,
            h_blank: 64,
            v_active: 4320,
            v_blank: 8,
            flags: crate::edid::flags::DETAILED,
            ..Timing::EMPTY
        };
        // index 2: 8193 wide -> refused
        info.timings[2] = Timing {
            h_active: 8193,
            ..info.timings[1]
        };
        // index 3: 4321 lines -> refused
        info.timings[3] = Timing {
            v_active: 4321,
            ..info.timings[1]
        };
        // index 4: exactly 864 MHz -> refused (>= cap)
        info.timings[4] = Timing {
            h_active: 4096,
            v_active: 2160,
            pixel_clock_khz: 864_000,
            ..info.timings[1]
        };
        // index 5: below the VPLL floor -> refused
        info.timings[5] = Timing {
            h_active: 1024,
            v_active: 768,
            pixel_clock_khz: 93_399,
            ..info.timings[1]
        };
        // index 6: exactly the floor -> allowed
        info.timings[6] = Timing {
            h_active: 1024,
            v_active: 768,
            pixel_clock_khz: 93_400,
            ..info.timings[1]
        };
        // index 7: interlaced -> refused
        info.timings[7] = Timing {
            h_active: 1920,
            v_active: 1080,
            pixel_clock_khz: 148_500,
            flags: crate::edid::flags::DETAILED | crate::edid::flags::INTERLACED,
            ..Timing::EMPTY
        };
        // index 8: an established entry (no pixel clock) -> refused
        info.timings[8] = Timing {
            h_active: 1920,
            v_active: 1080,
            ..Timing::EMPTY
        };
        info.count = 9;
        info.preferred = 0;

        assert!(extra_mode_ok(&info, 1, Some(0)));
        for i in [2usize, 3, 4, 5, 7, 8] {
            assert!(!extra_mode_ok(&info, i, Some(0)), "index {i}");
        }
        // Exactly the VPLL floor is programmable.
        assert!(extra_mode_ok(&info, 6, Some(0)));
        let scaled = ScaledTable::default();
        let e = env(&info, Path::GopConsole, &scaled);
        assert_eq!(e.mode_count(), 3); // mode 1, index 1, index 6
        let mut modes = [0u32; 8];
        let n = e.fill_modes(3, &mut modes);
        assert_eq!(&modes[..n], &[1, 0x101, 0x106]);
    }

    #[test]
    fn mode_list_is_capped_by_the_advertised_count() {
        let info = benq();
        let scaled = ScaledTable::default();
        let e = env(&info, Path::GopConsole, &scaled);
        let mut modes = [0u32; MAX_MODES];
        // A hotplug grew the table between count and list: never write past
        // the advertised count.
        assert_eq!(e.fill_modes(3, &mut modes), 3);
        assert_eq!(&modes[..3], &[1, 0x111, 0x112]);
        // An empty buffer is refused rather than written.
        assert_eq!(e.fill_modes(3, &mut []), 0);
    }

    #[test]
    fn set_mode_plan_programs_edid_timing() {
        let info = benq();
        let scaled = ScaledTable::default();
        let mut e = env(&info, Path::GopConsole, &scaled);
        e.current_mode = 0x115; // 1080p60
        assert_eq!(
            e.set_mode_plan(NATIVE_MODE_ID, 0),
            Ok(SetModePlan::Program {
                timing: [533_250, 3840, 160, 48, 32, 2160, 62, 3, 5, 1]
            })
        );
        // 1080p60 from the 4K native raster: both polarities positive.
        let mut e = env(&info, Path::GopConsole, &scaled);
        assert_eq!(
            e.set_mode_plan(0x115, 0),
            Ok(SetModePlan::Program {
                timing: [148_500, 1920, 280, 88, 44, 1080, 45, 4, 5, 3]
            })
        );
        // Mode 0 and 1 are the same mode.
        e.current_mode = 0;
        assert_eq!(
            e.set_mode_plan(NATIVE_MODE_ID, 0),
            Ok(SetModePlan::Unchanged)
        );
        assert_eq!(
            e.set_mode_plan(NATIVE_MODE_ID, 1),
            Err(SetModeRejection::Depth)
        );
        assert_eq!(e.set_mode_plan(0x120, 0), Err(SetModeRejection::NoTiming));
        // No EDID timing yet: switching away from native is impossible.
        let empty = Info::default();
        let e = env(&empty, Path::GopConsole, &scaled);
        assert_eq!(e.set_mode_plan(0x115, 0), Err(SetModeRejection::NoTiming));
        assert_eq!(e.set_mode_plan(0x115, 0), Err(SetModeRejection::NoTiming));
    }

    #[test]
    fn set_mode_plan_refuses_extra_modes_on_native615() {
        let info = benq();
        let scaled = ScaledTable::default();
        let mut e = env(&info, Path::Native615, &scaled);
        e.current_mode = NATIVE_MODE_ID;
        assert_eq!(
            e.set_mode_plan(0x111, 0),
            Err(SetModeRejection::Native615NoModeset)
        );
        assert_eq!(
            e.set_mode_plan(NATIVE_MODE_ID, 0),
            Ok(SetModePlan::Scaled {
                width: 3840,
                height: 2160
            })
        );
    }

    #[test]
    fn builtin_scaled_modes_respect_aperture_and_limits() {
        let b = boot();
        // 64 MiB accepts 5120x2880 and 4608x2592 but not 6016x3384.
        let table = ScaledTable::builtin(b, 64 << 20);
        assert_eq!(table.count, 2);
        assert_eq!(table.builtin, 2);
        assert_eq!(table.modes[0].id, 0x200);
        assert_eq!(
            (
                table.modes[0].timing.h_scaled,
                table.modes[0].timing.v_scaled
            ),
            (5120, 2880)
        );
        assert_eq!(
            (
                table.modes[1].timing.h_scaled,
                table.modes[1].timing.v_scaled
            ),
            (4608, 2592)
        );
        // The 80 MiB framebuffer of NVGspControl 0.180.202 admits 3008x1692
        // ("looks like") at 1.5667x.
        let table = ScaledTable::builtin(b, 80 << 20);
        assert_eq!(table.count, 3);
        assert_eq!(
            (
                table.modes[2].timing.h_scaled,
                table.modes[2].timing.v_scaled
            ),
            (6016, 3384)
        );
        // 1.5667x exactly is the boundary.
        assert_eq!(6016 * 10_000, 3840 * 15_667 - 1280);
        let too_wide = OsTiming {
            h_active: 3840,
            v_active: 2160,
            h_scaled: 6032,
            v_scaled: 3384,
            ..OsTiming::default()
        };
        assert!(!scaled_ok(&too_wide, b, 80 << 20));
        // Width must be a multiple of 16.
        let misaligned = OsTiming {
            h_scaled: 5121,
            ..too_wide
        };
        assert!(!scaled_ok(&misaligned, b, 80 << 20));
        // Insets and rotation are refused.
        assert!(!scaled_ok(
            &OsTiming {
                h_scaled: 5120,
                h_scaled_inset: true,
                ..too_wide
            },
            b,
            80 << 20
        ));
        assert!(!scaled_ok(
            &OsTiming {
                h_scaled: 5120,
                rotate: true,
                ..too_wide
            },
            b,
            80 << 20
        ));
        // Upscaling is refused.
        assert!(!scaled_ok(
            &OsTiming {
                h_scaled: 1920,
                v_scaled: 1080,
                ..too_wide
            },
            b,
            80 << 20
        ));
    }

    #[test]
    fn scaled_modes_are_listed_and_reported_on_native615() {
        let info = benq();
        let b = boot();
        let table = ScaledTable::builtin(b, 80 << 20);
        let e = env(&info, Path::Native615, &table);
        assert_eq!(e.mode_count(), 4);
        let mut modes = [0u32; MAX_MODES];
        let n = e.fill_modes(4, &mut modes);
        assert_eq!(&modes[..n], &[1, 0x200, 0x201, 0x202]);

        let m = e.information(0x200).expect("scaled mode");
        assert_eq!((m.nominal_width, m.nominal_height), (5120, 2880));
        assert!(m.flags.valid && m.flags.safe && !m.flags.native);
        assert_eq!(m.refresh_fixed16, 3_931_939); // native timing rate

        // Our own scaled modes report the native timing plus the scaled size.
        let t = e.timing_info(0x200).expect("scaled timing");
        assert!(t.detailed);
        assert_eq!((t.horizontal_active, t.vertical_active), (3840, 2160));
        assert_eq!(t.scaled, Some((5120, 2880)));
        // WindowServer draws a 5120x2880 surface.
        let p = e.pixel_information(0x200, 0).expect("pixel info");
        assert_eq!(p.bytes_per_row, 5120 * 4);
        assert_eq!((p.active_width, p.active_height), (5120, 2880));
        assert_eq!(
            e.set_mode_plan(0x200, 0),
            Ok(SetModePlan::Scaled {
                width: 5120,
                height: 2880
            })
        );
        assert!(e.scaled_call_needed(5120, 2880));
        assert!(!e.scaled_call_needed(3840, 2160));
        // Native scan-out goes back to 1:1.
        assert_eq!(
            e.set_mode_plan(NATIVE_MODE_ID, 0),
            Ok(SetModePlan::Scaled {
                width: 3840,
                height: 2160
            })
        );
    }

    #[test]
    fn os_installed_scaled_timings_keep_their_id_and_timing() {
        let info = benq();
        let b = boot();
        let mut table = ScaledTable::builtin(b, 80 << 20);
        let os = OsTiming {
            id: 0x300,
            pixel_clock_hz: 533_250_000,
            h_active: 3840,
            h_blank: 160,
            h_sync_offset: 48,
            h_sync_width: 32,
            v_active: 2160,
            v_blank: 62,
            v_sync_offset: 3,
            v_sync_width: 5,
            h_sync_positive: true,
            v_sync_positive: false,
            h_scaled: 5120,
            v_scaled: 2880,
            ..OsTiming::default()
        };
        // Ids in 0x100..0x300 collide with the driver's ranges.
        let clash = OsTiming { id: 0x150, ..os };
        assert_eq!(table.install_os(&[os, clash], 80 << 20, b), 1);
        assert_eq!(table.count, 4);
        let e = env(&info, Path::Native615, &table);
        let t = e.timing_info(0x300).expect("OS timing");
        assert_eq!(t.pixel_clock_hz, 533_250_000);
        assert_eq!(t.scaled, Some((5120, 2880)));
        assert!(t.h_sync_positive && !t.v_sync_positive);
    }

    #[test]
    fn pixel_information_matches_the_drawn_surface() {
        let info = benq();
        let scaled = ScaledTable::default();
        let e = env(&info, Path::GopConsole, &scaled);
        let p = e.pixel_information(NATIVE_MODE_ID, 0).expect("native");
        assert_eq!(p.bytes_per_row, 15_360);
        let p = e.pixel_information(0x11d, 0).expect("2560");
        assert_eq!(p.bytes_per_row, 2560 * 4);
        assert_eq!(e.pixel_information(0x11d, 1), None);
        assert_eq!(e.pixel_information(0x120, 0), None);
    }
}
