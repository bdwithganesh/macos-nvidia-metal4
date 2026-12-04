//! `VTDecodeFrameFlags` and `VTDecodeInfoFlags`.
//!
//! Values from `VTErrors.h:95-129`. The plug-in reads exactly one bit —
//! `kVTDecodeFrame_DoNotOutputFrame` — and never writes an info flag: `decode`
//! starts with `*info = 0` and leaves it. Dropped frames are signalled only in
//! the `VTDecoderSessionEmitDecodedFrame` call.

use core::fmt;

/// `VTDecodeFrameFlags` (`uint32_t`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct DecodeFlags(u32);

impl DecodeFlags {
    /// `kVTDecodeFrame_EnableAsynchronousDecompression` (`1 << 0`).
    pub const ENABLE_ASYNCHRONOUS_DECOMPRESSION: Self = Self(1 << 0);
    /// `kVTDecodeFrame_DoNotOutputFrame` (`1 << 1`) — the only bit the plug-in
    /// reads.
    pub const DO_NOT_OUTPUT_FRAME: Self = Self(1 << 1);
    /// `kVTDecodeFrame_1xRealTimePlayback` (`1 << 2`).
    pub const ONE_X_REAL_TIME_PLAYBACK: Self = Self(1 << 2);
    /// `kVTDecodeFrame_EnableTemporalProcessing` (`1 << 3`) — accepted and
    /// ignored: the plug-in emits every frame from inside `decode`.
    pub const ENABLE_TEMPORAL_PROCESSING: Self = Self(1 << 3);

    /// Empty set.
    pub const fn empty() -> Self {
        Self(0)
    }

    /// From the raw bit pattern VideoToolbox passes.
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// The raw bit pattern.
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// `flags & flag`.
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    /// Union.
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl fmt::Debug for DecodeFlags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (bit, name) in [
            (
                Self::ENABLE_ASYNCHRONOUS_DECOMPRESSION,
                "EnableAsynchronousDecompression",
            ),
            (Self::DO_NOT_OUTPUT_FRAME, "DoNotOutputFrame"),
            (Self::ONE_X_REAL_TIME_PLAYBACK, "1xRealTimePlayback"),
            (Self::ENABLE_TEMPORAL_PROCESSING, "EnableTemporalProcessing"),
        ] {
            if self.contains(bit) {
                if !first {
                    f.write_str("|")?;
                }
                f.write_str(name)?;
                first = false;
            }
        }
        if first {
            f.write_str("DecodeFlags(0)")?;
        }
        Ok(())
    }
}

/// `VTDecodeInfoFlags` (`uint32_t`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct InfoFlags(u32);

impl InfoFlags {
    /// `kVTDecodeInfo_Asynchronous`.
    pub const ASYNCHRONOUS: Self = Self(1 << 0);
    /// `kVTDecodeInfo_FrameDropped`.
    pub const FRAME_DROPPED: Self = Self(1 << 1);
    /// `kVTDecodeInfo_ImageBufferModifiable`.
    pub const IMAGE_BUFFER_MODIFIABLE: Self = Self(1 << 2);
    /// `kVTDecodeInfo_SkippedLeadingFrameDropped`.
    pub const SKIPPED_LEADING_FRAME_DROPPED: Self = Self(1 << 3);
    /// `kVTDecodeInfo_FrameInterrupted`.
    pub const FRAME_INTERRUPTED: Self = Self(1 << 4);

    /// Empty set — the only value `decode` ever returns through `*info`.
    pub const fn empty() -> Self {
        Self(0)
    }

    /// The raw bit pattern.
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// `flags & flag`.
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }
}

impl fmt::Debug for InfoFlags {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for (bit, name) in [
            (Self::ASYNCHRONOUS, "Asynchronous"),
            (Self::FRAME_DROPPED, "FrameDropped"),
            (Self::IMAGE_BUFFER_MODIFIABLE, "ImageBufferModifiable"),
            (
                Self::SKIPPED_LEADING_FRAME_DROPPED,
                "SkippedLeadingFrameDropped",
            ),
            (Self::FRAME_INTERRUPTED, "FrameInterrupted"),
        ] {
            if self.contains(bit) {
                if !first {
                    f.write_str("|")?;
                }
                f.write_str(name)?;
                first = false;
            }
        }
        if first {
            f.write_str("InfoFlags(0)")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_flag_values() {
        assert_eq!(DecodeFlags::ENABLE_ASYNCHRONOUS_DECOMPRESSION.bits(), 1);
        assert_eq!(DecodeFlags::DO_NOT_OUTPUT_FRAME.bits(), 2);
        assert_eq!(DecodeFlags::ONE_X_REAL_TIME_PLAYBACK.bits(), 4);
        assert_eq!(DecodeFlags::ENABLE_TEMPORAL_PROCESSING.bits(), 8);
        let both = DecodeFlags::DO_NOT_OUTPUT_FRAME.union(DecodeFlags::ENABLE_TEMPORAL_PROCESSING);
        assert_eq!(both.bits(), 10);
        assert!(both.contains(DecodeFlags::DO_NOT_OUTPUT_FRAME));
        assert!(!both.contains(DecodeFlags::ONE_X_REAL_TIME_PLAYBACK));
        assert_eq!(
            format!("{both:?}"),
            "DoNotOutputFrame|EnableTemporalProcessing"
        );
    }

    #[test]
    fn info_flag_values() {
        assert_eq!(InfoFlags::ASYNCHRONOUS.bits(), 1);
        assert_eq!(InfoFlags::FRAME_DROPPED.bits(), 2);
        assert_eq!(InfoFlags::IMAGE_BUFFER_MODIFIABLE.bits(), 4);
        assert_eq!(format!("{:?}", InfoFlags::empty()), "InfoFlags(0)");
        assert_eq!(format!("{:?}", InfoFlags::FRAME_DROPPED), "FrameDropped");
    }
}
