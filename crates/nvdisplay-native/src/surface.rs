//! Scan-out surface validation, ported from `NVGspCore/NVGspWindowSurface.hpp`.
//!
//! These are the window-channel (C67E) rules NVGspControl applies to a
//! scan-out surface: a 32-bit format, a pitch in 64-byte units that fits the
//! 13-bit `PLANAR_STORAGE_PITCH` field, a full row, and a surface no larger
//! than the head's raster. The GOP fallback aperture does not pass through
//! this validator (it is handed to `IOFramebuffer` as-is); the same numbers
//! are used here to describe and bound it.

use crate::Range;

/// `NVC67E_SET_PARAMS_FORMAT_A8R8G8B8` (VK B8G8R8A8).
pub const FORMAT_A8R8G8B8: u32 = 0xCF;
/// `X8R8G8B8`.
pub const FORMAT_X8R8G8B8: u32 = 0xE6;
/// `A8B8G8R8` (VK R8G8B8A8).
pub const FORMAT_A8B8G8R8: u32 = 0xD5;
/// `X8B8G8R8`.
pub const FORMAT_X8B8G8R8: u32 = 0xF9;
/// `A2B10G10R10`.
pub const FORMAT_A2B10G10R10: u32 = 0xD1;

/// `windowFormatValid`.
pub fn window_format_valid(format: u32) -> bool {
    matches!(
        format,
        FORMAT_A8R8G8B8 | FORMAT_X8R8G8B8 | FORMAT_A8B8G8R8 | FORMAT_X8B8G8R8 | FORMAT_A2B10G10R10
    )
}

/// `windowSurfaceValid`: pitch-linear surface for window 0.
///
/// The pitch is in bytes, must be 64-byte aligned, and `pitch >> 6` must fit the
/// 13-bit field. `width * 4 <= pitch` and the surface must fit the head raster.
pub fn window_surface_valid(
    pitch: u32,
    width: u32,
    height: u32,
    format: u32,
    max_width: u32,
    max_height: u32,
) -> bool {
    window_format_valid(format)
        && width != 0
        && height != 0
        && width <= max_width
        && height <= max_height
        && pitch & 63 == 0
        && (pitch >> 6) <= 0x1FFF
        && u64::from(width) * 4 <= u64::from(pitch)
}

/// Bytes in a pitch x height surface, if it does not overflow.
pub fn scanout_bytes(pitch: u32, height: u32) -> Option<u64> {
    u64::from(pitch).checked_mul(u64::from(height))
}

/// `true` when a surface starting at `aperture.start` fits the aperture.
pub fn fits_aperture(aperture: Range, pitch: u32, height: u32) -> bool {
    scanout_bytes(pitch, height)
        .map(|bytes| aperture.contains(0, bytes))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Range;

    #[test]
    fn formats() {
        for f in [
            FORMAT_A8R8G8B8,
            FORMAT_X8R8G8B8,
            FORMAT_A8B8G8R8,
            FORMAT_X8B8G8R8,
            FORMAT_A2B10G10R10,
        ] {
            assert!(window_format_valid(f));
        }
        assert!(!window_format_valid(0));
        assert!(!window_format_valid(0xCE));
    }

    #[test]
    fn desktop_surface_is_valid() {
        // 3840x2160 at 32 bpp: 15360-byte pitch.
        assert!(window_surface_valid(
            15_360,
            3840,
            2160,
            FORMAT_A8R8G8B8,
            8192,
            4320
        ));
        // A padded pitch is fine as long as the row fits.
        assert!(window_surface_valid(
            15_424,
            3840,
            2160,
            FORMAT_A8R8G8B8,
            8192,
            4320
        ));
    }

    #[test]
    fn pitch_rules() {
        // Not 64-byte aligned.
        assert!(!window_surface_valid(
            15_364,
            3840,
            2160,
            FORMAT_A8R8G8B8,
            8192,
            4320
        ));
        // Row does not fit.
        assert!(!window_surface_valid(
            15_360,
            3841,
            2160,
            FORMAT_A8R8G8B8,
            8192,
            4320
        ));
        // (pitch >> 6) > 0x1fff: 0x2000 << 6 = 524288 is the first bad pitch.
        assert!(!window_surface_valid(
            524_288,
            3840,
            2160,
            FORMAT_A8R8G8B8,
            8192,
            4320
        ));
        assert!(window_surface_valid(
            524_224,
            3840,
            2160,
            FORMAT_A8R8G8B8,
            8192,
            4320
        ));
        // Zero geometry.
        assert!(!window_surface_valid(0, 0, 0, FORMAT_A8R8G8B8, 8192, 4320));
        // Larger than the head raster.
        assert!(!window_surface_valid(
            15_360,
            8193,
            2160,
            FORMAT_A8R8G8B8,
            8192,
            4320
        ));
    }

    #[test]
    fn aperture_bounds() {
        let aperture = Range::new(0x1_0000_0000, 64 << 20);
        assert_eq!(scanout_bytes(15_360, 2160), Some(33_177_600));
        assert!(fits_aperture(aperture, 15_360, 2160));
        assert!(!fits_aperture(aperture, 15_360, 5000));
        assert!(aperture.contains(0, 64 << 20));
        assert!(!aperture.contains(1, 64 << 20));
        assert_eq!(
            aperture.subrange(0x1000, 0x1000),
            Some(Range::new(0x1_0000_1000, 0x1000))
        );
        assert_eq!(aperture.subrange(64 << 20, 1), None);
    }
}
