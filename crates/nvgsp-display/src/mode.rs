//! Mode validation and head timing math.
//!
//! Ports the deterministic half of `NVGspControl::setMode`
//! (`NVGspControl.cpp:5508-5631`): the validation ladder, the head method
//! values packed from the EDID timing, the DP link budget, the VPLL
//! feasibility rule and the SST blank-symbol/watermark math. The remaining
//! half of `setMode` (surface allocation, `modesetHead0`, rollback on failure)
//! is hardware-boundary code and is not ported here.
//!
//! The input is the same ten-word array `NVDisplay::setDisplayMode` builds
//! (`NVDisplay.cpp:1405-1408`), so `ModeRequest::from_words` accepts an
//! existing caller unchanged.

use crate::dp::Dpcd;

/// Largest scroll-out width the window channel can take (`kMaxScanoutWidth`).
pub const MAX_SCANOUT_WIDTH: u32 = 8192;
/// Largest scan-out height (`kMaxScanoutHeight`).
pub const MAX_SCANOUT_HEIGHT: u32 = 4320;
/// `kMaxAllocBytes`: the private scan-out object is capped at 4 GiB.
pub const MAX_ALLOC_BYTES: u64 = 4 << 30;
/// `modesetHead0`: the firmware scan-out object is 4K, so a bigger mode gets a
/// private allocation capped at 256 MiB.
pub const BIG_SURFACE_MAX_BYTES: u64 = 256 << 20;

/// The firmware desktop surface the window channel starts with
/// (`kDesktopSurface`): 16384-byte pitch, 3840x2160, A8R8G8B8.
pub const DESKTOP_SURFACE_PITCH: u32 = 16384;
/// Firmware desktop surface width.
pub const DESKTOP_SURFACE_WIDTH: u32 = 3840;
/// Firmware desktop surface height.
pub const DESKTOP_SURFACE_HEIGHT: u32 = 2160;
/// Firmware desktop surface format (`kWndFormatA8R8G8B8`).
pub const DESKTOP_SURFACE_FORMAT: u32 = 0xCF;

/// `OUTPUT_RESOURCE` bit 2: hsync negative true.
pub const POLARITY_HSYNC_NEGATIVE: u32 = 4;
/// `OUTPUT_RESOURCE` bit 3: vsync negative true.
pub const POLARITY_VSYNC_NEGATIVE: u32 = 8;

/// VPLL VCO lower bound; `vpllPossible` accepts `[1.4 GHz, 1.7 GHz]`.
pub const VPLL_MIN_VCO_HZ: u64 = 1_400_000_000;
/// VPLL VCO upper bound.
pub const VPLL_MAX_VCO_HZ: u64 = 1_700_000_000;
/// Largest post divider the head accepts (`P < 15` in the programming path).
pub const VPLL_MAX_P: u32 = 15;
/// VPLL reference clock (27 MHz).
pub const VPLL_REF_HZ: u64 = 27_000_000;
/// `0xef04` bits 30:24 carry `0x40 | P`.
pub const VPLL_EF04_TAG: u32 = 0x40;
/// M divider written by `setMode` (`| 1U`).
pub const VPLL_M_DIVIDER: u32 = 1;

/// Pixel clocks at or above this are rejected before anything else
/// (`pclk >= 0x80000000`).
pub const PCLK_LIMIT_HZ: u64 = 0x8000_0000;
/// Guard against `hSO + hSW >= hB`. The C++ test uses 0x8000 as the largest
/// expressible blanking.
pub const MAX_BLANKING: u32 = 0x8000;
/// Raster fields are 16 bits wide.
pub const MAX_RASTER_TOTAL: u64 = 0xffff;

/// Bits per component used by the DP link budget (30 bpp).
pub const LINK_BITS_PER_PIXEL: u64 = 30;
/// 8b/10b expansion: the link carries `8/10` of its raw rate.
pub const LINK_DATA_NUMERATOR: u64 = 8;

/// Blank-symbol overhead per lane: 3 bytes of SDP header, two bursts of four
/// lanes plus one, all in bits, before the per-mode steering correction.
pub const BLANK_SYMBOL_BITS_BASE: u32 = 3 * 8 * 4 * 2 + 3 * 8 * 4;
/// Steering correction granularity: each pixel not divisible by four costs
/// 30 bits (`steer = (4 - hA % 4) * 30`).
pub const BLANK_STEER_BITS: u32 = 30;
/// `minHBlank` adds a fixed 12-symbol guard band.
pub const MIN_HBLANK_GUARD: u32 = 12;
/// `hs` subtracts 7 symbols, `vs` subtracts 13.
pub const HBLANK_SYMBOL_BIAS: i64 = 7;
/// Vertical blank-symbol bias.
pub const VBLANK_SYMBOL_BIAS: i64 = 13;
/// `vs` is computed from `hA - 40`.
pub const VBLANK_ACTIVE_BIAS: u32 = 40;

/// Bit meanings of the `flags` word in the ten-word mode array plus the
/// modeset-only bits the daemon adds.
pub mod flags {
    /// Hsync positive (else negative true).
    pub const HSYNC_POSITIVE: u32 = 0x1;
    /// Vsync positive (else negative true).
    pub const VSYNC_POSITIVE: u32 = 0x2;
    /// Request the 64x64 cursor size in the IMP check and usage bounds.
    pub const CURSOR_64: u32 = 0x4;
    /// Enable the output LUT inside the modeset.
    pub const OLUT: u32 = 0x8;
    /// Take window 0 out of composition bypass (identity ILUT).
    pub const COMPOSITE: u32 = 0x10;
    /// Dry run: publish the computed methods, touch no hardware.
    pub const DRY_RUN: u32 = 0x8000_0000;
}

/// DP link state the mode validation runs against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    /// Per-lane bit rate (`dpLaneBytes`).
    pub lane_bps: u64,
    /// Lane count (`dpLaneCount`).
    pub lanes: u32,
}

impl Link {
    /// The fallback used when DPCD was never read: HBR2 x4.
    pub const fn hbr2_x4() -> Self {
        Self {
            lane_bps: crate::dp::LANE_RATE_BPS_HBR2,
            lanes: 4,
        }
    }

    /// Builds the link state from the driver's DPCD mirror.
    pub fn from_dpcd(dpcd: &Dpcd) -> Self {
        Self {
            lane_bps: dpcd.lane_rate_bps(),
            lanes: dpcd.lanes(),
        }
    }

    /// `kLink`: lane rate times lane count.
    pub const fn total_bps(&self) -> u64 {
        self.lane_bps * self.lanes as u64
    }
}

impl Default for Link {
    fn default() -> Self {
        Self::hbr2_x4()
    }
}

/// A requested mode, in the exact order of the `t[10]` array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeRequest {
    /// Pixel clock in kHz (also the unit of `Timing::pixel_clock_khz`).
    pub pclk_khz: u32,
    /// Horizontal active.
    pub h_active: u32,
    /// Horizontal blanking.
    pub h_blank: u32,
    /// Horizontal sync offset (front porch).
    pub h_sync_offset: u32,
    /// Horizontal sync width.
    pub h_sync_width: u32,
    /// Vertical active.
    pub v_active: u32,
    /// Vertical blanking.
    pub v_blank: u32,
    /// Vertical sync offset (front porch).
    pub v_sync_offset: u32,
    /// Vertical sync width.
    pub v_sync_width: u32,
    /// `flags` bits above.
    pub flags: u32,
}

impl ModeRequest {
    /// Builds a request from the ten-word array `NVDisplay::setDisplayMode`
    /// passes to `nvgsp-set-mode`.
    pub const fn from_words(t: [u32; 10]) -> Self {
        Self {
            pclk_khz: t[0],
            h_active: t[1],
            h_blank: t[2],
            h_sync_offset: t[3],
            h_sync_width: t[4],
            v_active: t[5],
            v_blank: t[6],
            v_sync_offset: t[7],
            v_sync_width: t[8],
            flags: t[9],
        }
    }

    /// The ten-word array form, for round-trip tests and the shim boundary.
    pub const fn to_words(&self) -> [u32; 10] {
        [
            self.pclk_khz,
            self.h_active,
            self.h_blank,
            self.h_sync_offset,
            self.h_sync_width,
            self.v_active,
            self.v_blank,
            self.v_sync_offset,
            self.v_sync_width,
            self.flags,
        ]
    }

    /// Builds a request from a parsed EDID timing, mapping the EDID polarity
    /// flags onto the `flags` bit 0/1 form (`NVDisplay.cpp:1405-1408`).
    pub fn from_edid(t: &crate::edid::Timing) -> Self {
        let mut flag_word = 0;
        if t.flags & crate::edid::flags::HSYNC_POSITIVE != 0 {
            flag_word |= flags::HSYNC_POSITIVE;
        }
        if t.flags & crate::edid::flags::VSYNC_POSITIVE != 0 {
            flag_word |= flags::VSYNC_POSITIVE;
        }
        Self {
            pclk_khz: t.pixel_clock_khz,
            h_active: u32::from(t.h_active),
            h_blank: u32::from(t.h_blank),
            h_sync_offset: u32::from(t.h_sync_offset),
            h_sync_width: u32::from(t.h_sync_width),
            v_active: u32::from(t.v_active),
            v_blank: u32::from(t.v_blank),
            v_sync_offset: u32::from(t.v_sync_offset),
            v_sync_width: u32::from(t.v_sync_width),
            flags: flag_word,
        }
    }

    /// True when the request asks for the dry-run path.
    pub const fn dry_run(&self) -> bool {
        self.flags & flags::DRY_RUN != 0
    }

    /// True when the request enables the 64x64 cursor.
    pub const fn cursor64(&self) -> bool {
        self.flags & flags::CURSOR_64 != 0
    }

    /// True when the request enables the output LUT.
    pub const fn olut(&self) -> bool {
        self.flags & flags::OLUT != 0
    }

    /// True when window 0 leaves composition bypass.
    pub const fn composite(&self) -> bool {
        self.flags & flags::COMPOSITE != 0
    }
}

/// Why a mode was rejected. Variant order follows the C++ short-circuit
/// order, so a mode that violates several rules reports the first one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeError {
    /// `pclk == 0`.
    ZeroPixelClock,
    /// `hActive <= 60`.
    ActiveWidthTooSmall,
    /// `hActive > 8192`.
    ActiveWidthTooLarge,
    /// `vActive > 4320`.
    ActiveHeightTooLarge,
    /// `vActive == 0`.
    ZeroActiveHeight,
    /// `hSyncWidth == 0`.
    ZeroHSyncWidth,
    /// `vSyncWidth == 0`.
    ZeroVSyncWidth,
    /// `hBlank > 0x8000` or `vBlank > 0x8000`.
    BlankTooLarge,
    /// `hSyncOffset + hSyncWidth >= hBlank` (or the vertical equivalent).
    SyncOutsideBlank,
    /// `hActive + hBlank > 0xffff` (or the vertical equivalent).
    TotalTooLarge,
    /// `pclk * 30 >= 8 * link`: 30 bpp does not fit the trained link.
    LinkBudgetExceeded,
    /// `pclk >= 0x80000000`: not expressible in kHz in the 16-bit field.
    /// Unreachable with a real DPCD ladder, kept for parity with the C++.
    PixelClockTooLarge,
    /// No post divider in 1..=15 puts the VCO in `[1.4, 1.7] GHz`.
    VpllInfeasible,
    /// `lead < 2` or `vTotal < lead + vActive`. Provably unreachable once the
    /// sync-in-blank check passed; kept for parity with the C++.
    MinFrameIdle,
    /// `minHBlank > hBlank`: the SST blank symbols need more room than the
    /// timing offers.
    MinBlank,
}

/// The head method values computed by a successful `setMode`.
///
/// Field names match the C++ `HeadMode` and carry the same units.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadMode {
    /// `true` for a validated mode; the C++ also gates the modeset on this.
    pub valid: bool,
    /// Pixel clock in Hz (`pclkHz`), not kHz.
    pub pclk_hz: u32,
    /// Horizontal active.
    pub h_active: u32,
    /// Vertical active.
    pub v_active: u32,
    /// `rasterSize` = `hTotal | (vTotal << 16)`.
    pub raster_size: u32,
    /// `syncEnd` = `(hSW - 1) | ((vSW - 1) << 16)`.
    pub sync_end: u32,
    /// `blankEnd` = sync + back porch - 1.
    pub blank_end: u32,
    /// `blankStart` = blank end + active.
    pub blank_start: u32,
    /// `minFrameIdle` = `lead | ((vTotal - lead - vActive) << 16)`.
    pub min_frame_idle: u32,
    /// `OUTPUT_RESOURCE` polarity bits (4 = hsync negative, 8 = vsync
    /// negative).
    pub polarity: u32,
    /// SST horizontal blank symbols for 4 lanes at 30 bpp.
    pub h_blank_sym: u32,
    /// SST vertical blank symbols.
    pub v_blank_sym: u32,
    /// 64x64 cursor requested.
    pub cursor64: bool,
    /// Output LUT requested.
    pub olut: bool,
    /// Window 0 composition requested.
    pub composite: bool,
}

impl HeadMode {
    /// `hActive | (vActive << 16)`, the value written to 0x204c/0x2058.
    pub const fn active_size(&self) -> u32 {
        self.h_active | (self.v_active << 16)
    }

    /// The ten values `setMode` publishes for a dry run.
    pub const fn dry_run_words(&self) -> [u32; 10] {
        [
            self.pclk_hz,
            self.active_size(),
            self.raster_size,
            self.sync_end,
            self.blank_end,
            self.blank_start,
            self.min_frame_idle,
            self.polarity,
            self.h_blank_sym,
            self.v_blank_sym,
        ]
    }
}

/// `vpllPossible`: a post divider in 1..=15 must put the VCO in range.
pub fn vpll_possible(pclk_hz: u64) -> bool {
    let mut div = 1u32;
    while div <= VPLL_MAX_P {
        match pclk_hz.checked_mul(u64::from(div)) {
            Some(vco) if (VPLL_MIN_VCO_HZ..=VPLL_MAX_VCO_HZ).contains(&vco) => return true,
            Some(_) => {}
            None => return false,
        }
        div += 1;
    }
    false
}

/// VPLL0 programming values from `modesetHead0` (`:5865-5898`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vpll {
    /// Post divider P (1..=15; 15 means "no divider fits").
    pub p_divider: u32,
    /// Integer part of `VCO / 27 MHz`.
    pub n: u32,
    /// Signed fractional part, `fN = frac * 8192 - 4096`.
    pub f_n: i32,
    /// Resulting VCO in Hz.
    pub vco_hz: u64,
    /// `0xef04` value: `((0x40 | P) << 16) | (N << 8) | 1`.
    pub ef04: u32,
    /// True when the C++ would program the registers (`P < 15` and
    /// `vco <= 1.7 GHz`).
    pub programmable: bool,
}

/// Computes the VPLL0 values for a pixel clock.
///
/// `P` is the smallest divider that puts the VCO at or above 1.4 GHz, matching
/// the captured VBIOS values (P 3/5/6/10 for 4k60/4k30/1440p/1080p).
pub fn vpll(pclk_hz: u64) -> Vpll {
    let mut p = 1u32;
    while p < VPLL_MAX_P && pclk_hz.saturating_mul(u64::from(p)) < VPLL_MIN_VCO_HZ {
        p += 1;
    }
    let vco = pclk_hz.saturating_mul(u64::from(p));
    // x8192 = round(vco * 8192 / 27 MHz); the C++ adds half of 27 MHz.
    let x8192 = vco.saturating_mul(8192).saturating_add(VPLL_REF_HZ / 2) / VPLL_REF_HZ;
    let n = (x8192 / 8192) as u32;
    let f_n = (x8192 % 8192) as i32 - 4096;
    let ef04 = ((VPLL_EF04_TAG | p) << 16) | (n << 8) | VPLL_M_DIVIDER;
    Vpll {
        p_divider: p,
        n,
        f_n,
        vco_hz: vco,
        ef04,
        programmable: p < VPLL_MAX_P && vco <= VPLL_MAX_VCO_HZ,
    }
}

/// Pitch of a private scan-out object for a mode wider than the firmware
/// surface: `(hActive * 4 + 63) & ~63`.
pub const fn big_surface_pitch(h_active: u32) -> u32 {
    ((h_active as u64 * 4 + 63) & !63) as u32
}

/// Bytes needed by the private scan-out object.
pub const fn big_surface_bytes(h_active: u32, v_active: u32) -> u64 {
    big_surface_pitch(h_active) as u64 * v_active as u64
}

/// `setMode`'s private-surface limits: non-zero pitch, at most 256 MiB and at
/// most `kMaxAllocBytes`.
pub fn big_surface_fits(h_active: u32, v_active: u32) -> bool {
    let pitch = big_surface_pitch(h_active);
    let bytes = big_surface_bytes(h_active, v_active);
    pitch != 0 && bytes <= BIG_SURFACE_MAX_BYTES && bytes <= MAX_ALLOC_BYTES
}

/// True when `setMode` would allocate a private scan-out object instead of
/// using the firmware 4K surface.
pub const fn needs_private_surface(h_active: u32, v_active: u32) -> bool {
    h_active > DESKTOP_SURFACE_WIDTH || v_active > DESKTOP_SURFACE_HEIGHT
}

/// SCC blank-symbol math: the raw `blankBits` before the link-rate division.
pub fn blank_symbol_bits(h_active: u32) -> u32 {
    let steer = if h_active % 4 != 0 {
        (4 - h_active % 4) * BLANK_STEER_BITS
    } else {
        0
    };
    BLANK_SYMBOL_BITS_BASE + steer
}

/// `minHBlank` from `dp_watermark.cpp`'s SST path, truncated exactly like the
/// C++ expression `blankBits * 100000 / 32 * pclk / kLink / 100000 + 12`.
pub fn min_h_blank(h_active: u32, pclk_hz: u64, link_bps: u64) -> u32 {
    if link_bps == 0 {
        return u32::MAX;
    }
    let mut v = u64::from(blank_symbol_bits(h_active)) * 100_000;
    v /= 32;
    v = v.saturating_mul(pclk_hz);
    v /= link_bps;
    v /= 100_000;
    (v as u32).saturating_add(MIN_HBLANK_GUARD)
}

/// Validates a mode and computes its head method values.
///
/// This is `NVGspControl::setMode` minus the surface allocation, VPLL write and
/// `modesetHead0` call: the same checks in the same order, and the same
/// arithmetic on the same widths.
pub fn validate(req: &ModeRequest, link: Link) -> Result<HeadMode, ModeError> {
    let pclk = u64::from(req.pclk_khz) * 1000;
    let h_a = req.h_active;
    let h_b = req.h_blank;
    let h_so = req.h_sync_offset;
    let h_sw = req.h_sync_width;
    let v_a = req.v_active;
    let v_b = req.v_blank;
    let v_so = req.v_sync_offset;
    let v_sw = req.v_sync_width;

    if pclk == 0 {
        return Err(ModeError::ZeroPixelClock);
    }
    if h_a <= 60 {
        return Err(ModeError::ActiveWidthTooSmall);
    }
    if h_a > MAX_SCANOUT_WIDTH {
        return Err(ModeError::ActiveWidthTooLarge);
    }
    if v_a > MAX_SCANOUT_HEIGHT {
        return Err(ModeError::ActiveHeightTooLarge);
    }
    if v_a == 0 {
        return Err(ModeError::ZeroActiveHeight);
    }
    if h_sw == 0 {
        return Err(ModeError::ZeroHSyncWidth);
    }
    if v_sw == 0 {
        return Err(ModeError::ZeroVSyncWidth);
    }
    if h_b > MAX_BLANKING || v_b > MAX_BLANKING {
        return Err(ModeError::BlankTooLarge);
    }
    // 64-bit sums: malformed blanking must not wrap and program a different
    // mode than the one that was validated.
    let h_t = u64::from(h_a) + u64::from(h_b);
    let v_t = u64::from(v_a) + u64::from(v_b);
    if u64::from(h_so) + u64::from(h_sw) >= u64::from(h_b)
        || u64::from(v_so) + u64::from(v_sw) >= u64::from(v_b)
    {
        return Err(ModeError::SyncOutsideBlank);
    }
    if h_t > MAX_RASTER_TOTAL || v_t > MAX_RASTER_TOTAL {
        return Err(ModeError::TotalTooLarge);
    }
    let link_bps = link.total_bps();
    if pclk.saturating_mul(LINK_BITS_PER_PIXEL) >= LINK_DATA_NUMERATOR * link_bps {
        return Err(ModeError::LinkBudgetExceeded);
    }
    if pclk >= PCLK_LIMIT_HZ {
        return Err(ModeError::PixelClockTooLarge);
    }
    if !vpll_possible(pclk) {
        return Err(ModeError::VpllInfeasible);
    }

    let h_t = h_t as u32;
    let v_t = v_t as u32;
    // sync + back porch - 1
    let h_be = h_b - h_so - 1;
    let v_be = v_b - v_so - 1;
    let mut mode = HeadMode {
        valid: true,
        pclk_hz: pclk as u32,
        h_active: h_a,
        v_active: v_a,
        raster_size: h_t | (v_t << 16),
        sync_end: (h_sw - 1) | ((v_sw - 1) << 16),
        blank_end: h_be | (v_be << 16),
        blank_start: (h_be + h_a) | ((v_be + v_a) << 16),
        min_frame_idle: 0,
        polarity: if req.flags & flags::HSYNC_POSITIVE != 0 {
            0
        } else {
            POLARITY_HSYNC_NEGATIVE
        } | if req.flags & flags::VSYNC_POSITIVE != 0 {
            0
        } else {
            POLARITY_VSYNC_NEGATIVE
        },
        h_blank_sym: 0,
        v_blank_sym: 0,
        cursor64: req.cursor64(),
        olut: req.olut(),
        composite: req.composite(),
    };

    let lead = v_be + 1;
    if lead < 2 || v_t < lead + v_a {
        return Err(ModeError::MinFrameIdle);
    }
    mode.min_frame_idle = lead | ((v_t - lead - v_a) << 16);

    let min_h_blank = min_h_blank(h_a, pclk, link_bps);
    if min_h_blank > h_b {
        return Err(ModeError::MinBlank);
    }
    let hs = (u64::from(h_b - min_h_blank) * link_bps / pclk) as i64 - HBLANK_SYMBOL_BIAS;
    let vs = (u64::from(h_a - VBLANK_ACTIVE_BIAS) * link_bps / pclk) as i64 - VBLANK_SYMBOL_BIAS;
    mode.h_blank_sym = if hs < 0 { 0 } else { hs as u32 };
    mode.v_blank_sym = if vs < 0 { 0 } else { vs as u32 };
    Ok(mode)
}

/// Scan-out surface validator from `NVGspWindowSurface.hpp`: 32 bpp format,
/// 64-byte aligned pitch representable in 13 bits, and a row that fits.
pub fn window_surface_valid(
    pitch: u32,
    width: u32,
    height: u32,
    format: u32,
    max_width: u32,
    max_height: u32,
) -> bool {
    crate::params::window_format_valid(format)
        && width != 0
        && height != 0
        && width <= max_width
        && height <= max_height
        && pitch & 63 == 0
        && (pitch >> 6) <= 0x1fff
        && u64::from(width) * 4 <= u64::from(pitch)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BenQ PD2705U preferred DTD: 3840x2160, 533.250 MHz, 4000x2222,
    /// hSO 48 / hSW 32, vSO 3 / vSW 5, hsync positive, vsync negative.
    fn mode_4k60() -> ModeRequest {
        ModeRequest {
            pclk_khz: 533_250,
            h_active: 3840,
            h_blank: 160,
            h_sync_offset: 48,
            h_sync_width: 32,
            v_active: 2160,
            v_blank: 62,
            v_sync_offset: 3,
            v_sync_width: 5,
            flags: flags::HSYNC_POSITIVE,
        }
    }

    /// CEA-861 VIC 16: 1920x1080, 148.500 MHz, 2200x1125, 88/44, 4/5, +/+.
    fn mode_1080p60() -> ModeRequest {
        ModeRequest {
            pclk_khz: 148_500,
            h_active: 1920,
            h_blank: 280,
            h_sync_offset: 88,
            h_sync_width: 44,
            v_active: 1080,
            v_blank: 45,
            v_sync_offset: 4,
            v_sync_width: 5,
            flags: flags::HSYNC_POSITIVE | flags::VSYNC_POSITIVE,
        }
    }

    #[test]
    fn mode_words_round_trip() {
        let w = mode_4k60().to_words();
        assert_eq!(w[0], 533_250);
        assert_eq!(w[9], 1);
        assert_eq!(ModeRequest::from_words(w), mode_4k60());
    }

    #[test]
    fn edid_to_mode_words_matches_nvdisplay() {
        let t = crate::edid::Timing {
            pixel_clock_khz: 533_250,
            h_active: 3840,
            h_blank: 160,
            h_sync_offset: 48,
            h_sync_width: 32,
            v_active: 2160,
            v_blank: 62,
            v_sync_offset: 3,
            v_sync_width: 5,
            flags: crate::edid::flags::DETAILED | crate::edid::flags::HSYNC_POSITIVE,
            ..Default::default()
        };
        let req = ModeRequest::from_edid(&t);
        assert_eq!(req.flags, 1);
        assert_eq!(req.to_words(), mode_4k60().to_words());
    }

    #[test]
    fn vpll_4k60_golden() {
        // P=3 -> VCO 1.59975 GHz; x8192 = 485376; N=59; fN=2048-4096=-2048.
        let v = vpll(533_250_000);
        assert_eq!(v.p_divider, 3);
        assert_eq!(v.vco_hz, 1_599_750_000);
        assert_eq!(v.n, 59);
        assert_eq!(v.f_n, -2048);
        assert_eq!(v.ef04, 0x0043_3B01);
        assert!(v.programmable);
        assert!(vpll_possible(533_250_000));
    }

    #[test]
    fn vpll_1080p60_golden() {
        // P=10 -> VCO 1.485 GHz; x8192 = 450560; N=55, exact -> fN=-4096.
        let v = vpll(148_500_000);
        assert_eq!(v.p_divider, 10);
        assert_eq!(v.vco_hz, 1_485_000_000);
        assert_eq!(v.n, 55);
        assert_eq!(v.f_n, -4096);
        assert_eq!(v.ef04, 0x004A_3701);
        assert!(v.programmable);
    }

    #[test]
    fn vpll_steer_mode_boundary_golden() {
        // 100 MHz: 100e6 * 14 = 1.4 GHz exactly, the inclusive lower bound.
        let v = vpll(100_000_000);
        assert_eq!(v.p_divider, 14);
        assert_eq!(v.vco_hz, 1_400_000_000);
        assert_eq!(v.n, 51);
        assert_eq!(v.f_n, 2882);
        assert_eq!(v.ef04, 0x004E_3301);
        assert!(v.programmable);
    }

    #[test]
    fn vpll_low_clock_has_no_divider() {
        // 85.5 MHz * 15 = 1.2825 GHz < 1.4 GHz: no divider reaches the band.
        assert!(!vpll_possible(85_500_000));
        let v = vpll(85_500_000);
        assert_eq!(v.p_divider, 15);
        assert!(!v.programmable);
        assert_eq!(v.vco_hz, 1_282_500_000);
    }

    #[test]
    fn vpll_high_clock_steps_over_the_band() {
        // 576 MHz: P=2 -> 1.152 GHz (low), P=3 -> 1.728 GHz (high).
        assert!(!vpll_possible(576_000_000));
        let v = vpll(576_000_000);
        assert_eq!(v.p_divider, 3);
        assert!(!v.programmable); // vco > 1.7 GHz
    }

    #[test]
    fn vpll_possible_checks_every_divider_inclusive() {
        assert!(vpll_possible(100_000_000)); // 14 * 100 MHz = 1.4 GHz
        assert!(vpll_possible(1_700_000_000)); // 1 * 1.7 GHz
        assert!(!vpll_possible(1_700_000_001));
        assert!(!vpll_possible(0));
        assert!(!vpll_possible(u64::MAX));
    }

    #[test]
    fn mode_4k60_golden_methods() {
        let m = validate(&mode_4k60(), Link::hbr2_x4()).expect("4k60 must validate");
        assert!(m.valid);
        assert_eq!(m.pclk_hz, 533_250_000);
        assert_eq!(m.active_size(), 0x0870_0F00);
        assert_eq!(m.raster_size, 0x08AE_0FA0); // 4000x2222
        assert_eq!(m.sync_end, 0x0004_001F); // hSW 32, vSW 5
        assert_eq!(m.blank_end, 0x003A_006F); // hBE 111, vBE 58
        assert_eq!(m.blank_start, 0x08AA_0F6F); // 3951, 2218
        assert_eq!(m.min_frame_idle, 0x0003_003B); // lead 59, idle 3
        assert_eq!(m.polarity, POLARITY_VSYNC_NEGATIVE);
        assert_eq!(m.h_blank_sym, 584);
        assert_eq!(m.v_blank_sym, 15_379);
        assert_eq!(
            m.dry_run_words(),
            [
                533_250_000,
                0x0870_0F00,
                0x08AE_0FA0,
                0x0004_001F,
                0x003A_006F,
                0x08AA_0F6F,
                0x0003_003B,
                8,
                584,
                15_379
            ]
        );
    }

    #[test]
    fn mode_1080p60_golden_methods() {
        let m = validate(&mode_1080p60(), Link::hbr2_x4()).expect("1080p60 must validate");
        assert_eq!(m.pclk_hz, 148_500_000);
        assert_eq!(m.raster_size, 0x0465_0898); // 2200x1125
        assert_eq!(m.sync_end, 0x0004_002B); // hSW 44, vSW 5
        assert_eq!(m.blank_end, 0x0028_00BF); // hBE 191, vBE 40
        assert_eq!(m.blank_start, 0x0460_083F); // 2111, 1120
        assert_eq!(m.min_frame_idle, 0x0004_0029); // lead 41, idle 4
        assert_eq!(m.polarity, 0);
        assert_eq!(m.h_blank_sym, 3891);
        assert_eq!(m.v_blank_sym, 27_332);
    }

    #[test]
    fn mode_steered_blank_golden() {
        // hActive 1366 (not a multiple of 4) -> steer 60 bits, and 100 MHz
        // sits exactly on the VPLL lower bound.
        let req = ModeRequest {
            pclk_khz: 100_000,
            h_active: 1366,
            h_blank: 162,
            h_sync_offset: 24,
            h_sync_width: 32,
            v_active: 768,
            v_blank: 30,
            v_sync_offset: 3,
            v_sync_width: 5,
            flags: 0,
        };
        assert_eq!(blank_symbol_bits(1366), 348);
        let m = validate(&req, Link::hbr2_x4()).expect("steered mode must validate");
        assert_eq!(m.raster_size, 0x031E_05F8); // 1528x798
        assert_eq!(m.sync_end, 0x0004_001F);
        assert_eq!(m.blank_end, 0x001A_0089); // hBE 137, vBE 26
        assert_eq!(m.blank_start, 0x031A_05DF); // 1503, 794
        assert_eq!(m.min_frame_idle, 0x0003_001B); // lead 27, idle 3
        assert_eq!(
            m.polarity,
            POLARITY_HSYNC_NEGATIVE | POLARITY_VSYNC_NEGATIVE
        );
        assert_eq!(m.h_blank_sym, 3233);
        assert_eq!(m.v_blank_sym, 28_628);
        assert!(!m.cursor64);
        assert!(!m.olut);
        assert!(!m.composite);
    }

    #[test]
    fn min_h_blank_golden_values() {
        // 4k60 on HBR2 x4: ((288 * 100000 / 32) * 533250000) / 2160000000
        // / 100000 == 2, + 12 = 14.
        assert_eq!(min_h_blank(3840, 533_250_000, 2_160_000_000), 14);
        // 1080p60: 900000 * 148500000 / 2160000000 == 61875 -> /100000 == 0.
        assert_eq!(min_h_blank(1920, 148_500_000, 2_160_000_000), 12);
        // No link: the caller must not divide by zero.
        assert_eq!(min_h_blank(1920, 148_500_000, 0), u32::MAX);
    }

    #[test]
    fn validation_order_reports_the_first_violation() {
        let link = Link::hbr2_x4();
        let mut r = mode_4k60();
        r.pclk_khz = 0;
        assert_eq!(validate(&r, link), Err(ModeError::ZeroPixelClock));

        let mut r = mode_4k60();
        r.h_active = 60;
        assert_eq!(validate(&r, link), Err(ModeError::ActiveWidthTooSmall));

        let mut r = mode_4k60();
        r.h_active = 8193;
        assert_eq!(validate(&r, link), Err(ModeError::ActiveWidthTooLarge));

        let mut r = mode_4k60();
        r.v_active = 4321;
        assert_eq!(validate(&r, link), Err(ModeError::ActiveHeightTooLarge));

        let mut r = mode_4k60();
        r.v_active = 0;
        assert_eq!(validate(&r, link), Err(ModeError::ZeroActiveHeight));

        let mut r = mode_4k60();
        r.h_sync_width = 0;
        assert_eq!(validate(&r, link), Err(ModeError::ZeroHSyncWidth));

        let mut r = mode_4k60();
        r.v_sync_width = 0;
        assert_eq!(validate(&r, link), Err(ModeError::ZeroVSyncWidth));

        let mut r = mode_4k60();
        r.h_blank = 0x8001;
        assert_eq!(validate(&r, link), Err(ModeError::BlankTooLarge));

        let mut r = mode_4k60();
        r.v_blank = 0x8001;
        assert_eq!(validate(&r, link), Err(ModeError::BlankTooLarge));

        let mut r = mode_4k60();
        r.h_sync_offset = 128; // 128 + 32 == h_blank
        assert_eq!(validate(&r, link), Err(ModeError::SyncOutsideBlank));

        let mut r = mode_4k60();
        r.v_sync_offset = 57; // 57 + 5 == v_blank
        assert_eq!(validate(&r, link), Err(ModeError::SyncOutsideBlank));

        // The 16-bit total overflow cannot be reached through the public
        // limits: hActive <= 8192 plus hBlank <= 0x8000 is at most 40960, and
        // vActive <= 4320 plus vBlank <= 0x8000 is at most 37088. The check is
        // kept for parity with the C++ and is not asserted here.
    }

    #[test]
    fn link_budget_is_isolated_from_the_other_checks() {
        // 150 MHz on RBR x1: 4.5 Gbps needed, 1.296 Gbps available. The VPLL
        // would accept 150 MHz, so only the budget can reject it.
        let req = ModeRequest {
            pclk_khz: 150_000,
            ..mode_1080p60()
        };
        assert!(vpll_possible(150_000_000));
        assert_eq!(
            validate(
                &req,
                Link {
                    lane_bps: crate::dp::LANE_RATE_BPS_RBR,
                    lanes: 1
                }
            ),
            Err(ModeError::LinkBudgetExceeded)
        );
        // The same mode on HBR2 x4 passes (2.16e9 * 8 = 17.28 Gbps > 4.5).
        assert!(validate(&req, Link::hbr2_x4()).is_ok());
        // 4k60 needs 15.9975 Gbps: HBR2 x4 (17.28) fits, RBR x4 (5.184)
        // does not.
        assert_eq!(
            validate(
                &mode_4k60(),
                Link {
                    lane_bps: crate::dp::LANE_RATE_BPS_RBR,
                    lanes: 4
                }
            ),
            Err(ModeError::LinkBudgetExceeded)
        );
    }

    #[test]
    fn pixel_clock_limit_is_defensive_only() {
        // Unreachable through DPCD (the ladder tops out at 3.24 Gbps) but the
        // check exists in the C++, so it is ported and tested directly.
        let link = Link {
            lane_bps: 4_000_000_000,
            lanes: 4,
        };
        let req = ModeRequest {
            // 0x80000000 / 1000 truncates, so step up to the first kHz value
            // whose Hz form crosses the limit.
            pclk_khz: 0x8000_0000 / 1000 + 1,
            ..mode_1080p60()
        };
        assert_eq!(validate(&req, link), Err(ModeError::PixelClockTooLarge));
    }

    #[test]
    fn vpll_infeasible_mode_is_rejected() {
        let req = ModeRequest {
            pclk_khz: 85_500,
            ..mode_1080p60()
        };
        assert_eq!(
            validate(&req, Link::hbr2_x4()),
            Err(ModeError::VpllInfeasible)
        );
    }

    #[test]
    fn min_blank_is_rejected_when_blanking_is_too_small() {
        let req = ModeRequest {
            h_blank: 6,
            h_sync_offset: 1,
            h_sync_width: 2,
            ..mode_1080p60()
        };
        // minHBlank is 12 for this clock: 12 > 6.
        assert_eq!(validate(&req, Link::hbr2_x4()), Err(ModeError::MinBlank));
    }

    #[test]
    fn minimum_valid_width_and_blanking_pass() {
        // hActive 61 (the smallest allowed) with an 8-pixel blank.
        let req = ModeRequest {
            pclk_khz: 100_000,
            h_active: 61,
            h_blank: 200,
            h_sync_offset: 10,
            h_sync_width: 5,
            v_active: 240,
            v_blank: 40,
            v_sync_offset: 2,
            v_sync_width: 4,
            flags: 0,
        };
        let m = validate(&req, Link::hbr2_x4()).expect("boundary mode must validate");
        assert_eq!(m.h_active, 61);
        assert_eq!(m.blank_end & 0xffff, 189);
        assert!(m.h_blank_sym > 0);
    }

    #[test]
    fn private_surface_pitch_and_limits() {
        assert_eq!(big_surface_pitch(3840), 15360);
        assert_eq!(big_surface_pitch(3841), 15424);
        assert_eq!(big_surface_pitch(8192), 32768);
        assert_eq!(big_surface_bytes(3841, 2160), 33_315_840);
        assert_eq!(big_surface_bytes(8192, 4320), 141_557_760);
        assert!(big_surface_fits(8192, 4320));
        assert!(big_surface_fits(3841, 2160));
        assert!(!needs_private_surface(3840, 2160));
        assert!(needs_private_surface(3841, 2160));
        assert!(needs_private_surface(3840, 2161));
    }

    #[test]
    fn scanout_surface_validation_matches_the_header() {
        assert!(window_surface_valid(16384, 3840, 2160, 0xCF, 8192, 4320));
        assert!(window_surface_valid(32768, 8192, 4320, 0xCF, 8192, 4320));
        // Pitch must be 64-byte aligned.
        assert!(!window_surface_valid(16380, 3840, 2160, 0xCF, 8192, 4320));
        // Row must fit in the pitch.
        assert!(!window_surface_valid(15360, 3841, 2160, 0xCF, 8192, 4320));
        // 13-bit pitch field: 0x2000 << 6 is too large.
        assert!(!window_surface_valid(0x2000 << 6, 16, 16, 0xCF, 8192, 4320));
        assert!(window_surface_valid(0x1fff << 6, 16, 16, 0xCF, 8192, 4320));
        // Size and format gates.
        assert!(!window_surface_valid(16384, 3840, 2160, 0xCE, 8192, 4320));
        assert!(!window_surface_valid(16384, 0, 2160, 0xCF, 8192, 4320));
        assert!(!window_surface_valid(16384, 3840, 0, 0xCF, 8192, 4320));
        assert!(!window_surface_valid(16384, 8193, 2160, 0xCF, 8192, 4320));
    }

    #[test]
    fn link_from_dpcd_uses_the_fallback() {
        let d = Dpcd::unread();
        assert_eq!(Link::from_dpcd(&d), Link::hbr2_x4());
        let d = Dpcd::from_link_setup(0x1e, 0x02);
        assert_eq!(
            Link::from_dpcd(&d),
            Link {
                lane_bps: 810_000_000,
                lanes: 2
            }
        );
        assert_eq!(Link::from_dpcd(&d).total_bps(), 1_620_000_000);
    }
}
