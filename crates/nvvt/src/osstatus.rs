//! `OSStatus` values returned by the plug-in, with the exact numbers the C
//! code returns.
//!
//! Every constant here is read from the header that declares it, not guessed:
//!
//! | Rust | C | Value | Source |
//! |---|---|---|---|
//! | [`NO_ERR`] | `noErr` | `0` | `MacTypes.h` |
//! | [`PARAM_ERR`] | `kVTParameterErr` | `-12902` | `VTErrors.h` |
//! | [`ALLOCATION_FAILED`] | `kVTAllocationFailedErr` | `-12904` | `VTErrors.h` |
//! | [`DECODER_BAD_DATA`] | `kVTVideoDecoderBadDataErr` | `-12909` | `VTErrors.h` |
//! | [`DECODER_UNSUPPORTED_FORMAT`] | `kVTVideoDecoderUnsupportedDataFormatErr` | `-12910` | `VTErrors.h` |
//! | [`DECODER_MALFUNCTION`] | `kVTVideoDecoderMalfunctionErr` | `-12911` | `VTErrors.h` |
//! | [`DECODER_NOT_AVAILABLE_NOW`] | `kVTVideoDecoderNotAvailableNowErr` | `-12913` | `VTErrors.h` |
//! | [`VALUE_NOT_AVAILABLE`] | `kCMBaseObjectError_ValueNotAvailable` | `-12783` | `spi/CMBaseObjectSPI.h` |
//!
//! Two of these are easy to get wrong from memory: `kVTParameterErr` is
//! `-12902` (not `-12912`, which is `kVTVideoEncoderMalfunctionErr`) and
//! `kVTAllocationFailedErr` is `-12904` (not `-12914`, which is
//! `kVTImageRotationNotSupportedErr`). Both were checked in
//! `MacOSX.sdk/.../VideoToolbox.framework/Headers/VTErrors.h`.

use core::fmt;

/// `typedef int32_t OSStatus;`
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Status(i32);

impl Status {
    /// Wrap a raw `OSStatus`.
    #[inline]
    pub const fn new(raw: i32) -> Self {
        Self(raw)
    }

    /// The raw value a shim returns to VideoToolbox.
    #[inline]
    pub const fn raw(self) -> i32 {
        self.0
    }

    /// `noErr`.
    #[inline]
    pub const fn is_ok(self) -> bool {
        self.0 == 0
    }

    /// The C symbol name, when the value is one this crate returns.
    pub const fn name(self) -> Option<&'static str> {
        Some(match self.0 {
            0 => "noErr",
            -12902 => "kVTParameterErr",
            -12904 => "kVTAllocationFailedErr",
            -12909 => "kVTVideoDecoderBadDataErr",
            -12910 => "kVTVideoDecoderUnsupportedDataFormatErr",
            -12911 => "kVTVideoDecoderMalfunctionErr",
            -12913 => "kVTVideoDecoderNotAvailableNowErr",
            -12783 => "kCMBaseObjectError_ValueNotAvailable",
            _ => return None,
        })
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(n) => write!(f, "{n} ({})", self.0),
            None => write!(f, "OSStatus({})", self.0),
        }
    }
}

impl fmt::Debug for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for Status {}

// `MacTypes.h`
/// `noErr`.
pub const NO_ERR: Status = Status::new(0);
/// `kVTParameterErr` — a NULL out-parameter or an unknown codec type at
/// `create`. `VTErrors.h:31`.
pub const PARAM_ERR: Status = Status::new(-12902);
/// `kVTAllocationFailedErr` — the pixel-buffer pool or the NVDEC buffers could
/// not be allocated. `VTErrors.h:33`.
pub const ALLOCATION_FAILED: Status = Status::new(-12904);
/// `kVTVideoDecoderBadDataErr` — the sample cannot be turned into a picture.
/// `VTErrors.h:38`.
pub const DECODER_BAD_DATA: Status = Status::new(-12909);
/// `kVTVideoDecoderUnsupportedDataFormatErr` — the format description or the
/// picture is something this NVDEC path does not decode; VideoToolbox then
/// falls back to the software decoder. `VTErrors.h:39`.
pub const DECODER_UNSUPPORTED_FORMAT: Status = Status::new(-12910);
/// `kVTVideoDecoderMalfunctionErr` — the NVDEC client failed (open, submit,
/// fence timeout) or the session is already dead. `VTErrors.h:40`.
pub const DECODER_MALFUNCTION: Status = Status::new(-12911);
/// `kVTVideoDecoderNotAvailableNowErr` — the NVDEC client could not be opened.
/// `VTErrors.h:42`.
pub const DECODER_NOT_AVAILABLE_NOW: Status = Status::new(-12913);
/// `kCMBaseObjectError_ValueNotAvailable` — `copyProperty` for any key other
/// than `UsingHardwareAcceleratedVideoDecoder`.
/// `spi/CMBaseObjectSPI.h:47`.
pub const VALUE_NOT_AVAILABLE: Status = Status::new(-12783);

/// The `CFString` for `kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder`.
///
/// The plug-in compares the property key with `CFEqual`, i.e. by string value,
/// so the shim can match on this literal and answer [`PropertyValue::Boolean`]
/// `true` exactly as `copyProperty` does.
pub const USING_HARDWARE_ACCELERATED_VIDEO_DECODER: &str = "UsingHardwareAcceleratedVideoDecoder";

/// Answer of `copyProperty`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyValue {
    /// `kCFBooleanTrue` / `kCFBooleanFalse`.
    Boolean(bool),
    /// A `CFNumber`.
    Integer(i64),
}

/// What the plug-in's `copyProperty` does with a key.
///
/// C: `copyProperty` in `NVVTDecoder.cpp:181-188` — a NULL out-parameter is
/// `kVTParameterErr`, the hardware key is `kCFBooleanTrue`, everything else is
/// `kCMBaseObjectError_ValueNotAvailable`.
pub fn copy_property(key: PropertyKey) -> Result<PropertyValue, Status> {
    match key {
        PropertyKey::UsingHardwareAcceleratedVideoDecoder => Ok(PropertyValue::Boolean(true)),
        PropertyKey::Other => Err(VALUE_NOT_AVAILABLE),
    }
}

/// The keys `copyProperty` distinguishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropertyKey {
    /// `kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder`.
    UsingHardwareAcceleratedVideoDecoder,
    /// Every other key.
    Other,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_values() {
        assert_eq!(NO_ERR.raw(), 0);
        assert_eq!(PARAM_ERR.raw(), -12902);
        assert_eq!(ALLOCATION_FAILED.raw(), -12904);
        assert_eq!(DECODER_BAD_DATA.raw(), -12909);
        assert_eq!(DECODER_UNSUPPORTED_FORMAT.raw(), -12910);
        assert_eq!(DECODER_MALFUNCTION.raw(), -12911);
        assert_eq!(DECODER_NOT_AVAILABLE_NOW.raw(), -12913);
        assert_eq!(VALUE_NOT_AVAILABLE.raw(), -12783);
        assert_eq!(Status::default(), NO_ERR);
    }

    #[test]
    fn display_matches_the_c_symbol() {
        assert_eq!(
            DECODER_MALFUNCTION.to_string(),
            "kVTVideoDecoderMalfunctionErr (-12911)"
        );
        assert_eq!(Status::new(-1).to_string(), "OSStatus(-1)");
        assert_eq!(format!("{:?}", NO_ERR), "noErr (0)");
    }

    #[test]
    fn copy_property_answers_only_the_hardware_key() {
        assert_eq!(
            copy_property(PropertyKey::UsingHardwareAcceleratedVideoDecoder),
            Ok(PropertyValue::Boolean(true))
        );
        assert_eq!(copy_property(PropertyKey::Other), Err(VALUE_NOT_AVAILABLE));
    }
}
