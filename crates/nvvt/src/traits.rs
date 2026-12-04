//! The VideoToolbox / CoreMedia boundary, as traits.
//!
//! The C plug-in is written against `CMBlockBuffer`, `CMSampleBuffer`,
//! `CVPixelBuffer`, `CMVideoFormatDescription` and `VTDecoderSession*`. None of
//! that is re-implemented here: the shim owns the Objective-C objects and this
//! crate owns the decisions. Each trait below is the exact set of calls the C
//! code makes, with the same preconditions:
//!
//! | Trait | C calls | Where |
//! |---|---|---|
//! | [`FormatDescription`] | `CMFormatDescriptionGetMediaSubType`, `CMVideoFormatDescriptionGetDimensions`, `CMVideoFormatDescriptionGetH264ParameterSetAtIndex` / `…GetHEVCParameterSetAtIndex` | `NVVTDecoder.cpp:193-239` |
//! | [`SampleBuffer`] | `CMSampleBufferGetDataBuffer`, `CMSampleBufferGetNumSamples` | `:387-388` |
//! | [`BlockBuffer`] | `CMBlockBufferGetDataLength`, `CMBlockBufferCopyDataBytes` | `:389-393` |
//! | [`PixelBuffer`] | `CVPixelBufferGetPixelFormatType/Width/Height/PlaneCount`, `Lock/UnlockBaseAddress`, `GetBaseAddressOfPlane`, `GetBytesPerRowOfPlane`, `GetIOSurface` + `IOSurfaceGetID` | `:139-147`, `:267-301` |
//! | [`VtSession`] | `VTDecoderSessionSetPixelBufferAttributes`, `VTDecoderSessionGetPixelBufferPool` + `CVPixelBufferPoolCreatePixelBuffer`, `VTDecoderSessionEmitDecodedFrame` | `:254`, `:269-271`, `:300`, `:338`, `:368` |
//!
//! The format trait carries the codec-specific parameter-set calls as two
//! defaulted methods, because C picks the HEVC variant when
//! `CMFormatDescriptionGetMediaSubType(format) == kCMVideoCodecType_HEVC`
//! (`NVVTDecoder.cpp:194-202`).
//!
//! `FrameToken` stands in for `VTVideoDecoderFrame` and [`Clock`] for
//! `mach_absolute_time` + `usleep`.

/// `CMVideoDimensions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Dimensions {
    pub width: i32,
    pub height: i32,
}

/// `VTVideoDecoderFrame` — an opaque token echoed back in
/// `VTDecoderSessionEmitDecodedFrame`. VideoToolbox owns the object; the crate
/// only carries the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FrameToken(pub u64);

/// `CMVideoFormatDescriptionRef` — the session format passed to `start`.
pub trait FormatDescription {
    /// `CMFormatDescriptionGetMediaSubType`.
    fn media_subtype(&self) -> u32;

    /// `CMVideoFormatDescriptionGetDimensions`.
    fn dimensions(&self) -> Dimensions;

    /// `nsets` from `…GetH264ParameterSetAtIndex(format, 0, …, &count, …)`.
    ///
    /// `None` when the call fails, which `start` maps to
    /// `kVTVideoDecoderBadDataErr`.
    fn parameter_set_count(&self) -> Option<usize>;

    /// `nalUnitHeaderLength` from the same call — 1, 2 or 4 on success.
    fn nal_length_size(&self) -> Option<usize>;

    /// Parameter set `index`, in VideoToolbox order (SPS list, then PPS list).
    fn parameter_set(&self, index: usize) -> Option<&[u8]>;

    /// `nsets` from `CMVideoFormatDescriptionGetHEVCParameterSetAtIndex`.
    ///
    /// C picks the call by codec (`NVVTDecoder.cpp:199-202`). A shim that
    /// holds the real `CMVideoFormatDescriptionRef` routes on
    /// `CMFormatDescriptionGetMediaSubType`; the default delegates so an
    /// existing H.264-only implementation keeps compiling.
    fn hevc_parameter_set_count(&self) -> Option<usize> {
        self.parameter_set_count()
    }

    /// `nalUnitHeaderLength` from the HEVC parameter-set call.
    ///
    /// Defaults to [`FormatDescription::nal_length_size`].
    fn hevc_nal_length_size(&self) -> Option<usize> {
        self.nal_length_size()
    }
}

/// `CMBlockBufferRef` — the sample's data buffer.
pub trait BlockBuffer {
    /// `CMBlockBufferGetDataLength`.
    fn data_length(&self) -> usize;

    /// `CMBlockBufferCopyDataBytes(block, 0, bytes, dst)`.
    ///
    /// `dst.len()` is the length reported by [`BlockBuffer::data_length`].
    /// Returns `false` on the C non-zero status. The copy is what makes
    /// non-contiguous block buffers work, so a shim must implement it with
    /// `CMBlockBufferCopyDataBytes` rather than by reading one pointer.
    fn copy_data(&self, dst: &mut [u8]) -> bool;
}

/// `CMSampleBufferRef` — one access unit handed to `decode`.
pub trait SampleBuffer {
    /// `CMSampleBufferGetNumSamples` — `decode` requires exactly 1.
    fn num_samples(&self) -> usize;

    /// `CMSampleBufferGetDataBuffer` — `None` when there is none.
    fn data_buffer(&self) -> Option<&dyn BlockBuffer>;
}

/// A writable plane of a locked pixel buffer.
pub struct PlaneMut<'a> {
    /// The whole plane, row 0 first.
    pub data: &'a mut [u8],
    /// `CVPixelBufferGetBytesPerRowOfPlane`.
    pub pitch: usize,
}

/// `CVPixelBufferRef` — the destination of one emitted frame.
pub trait PixelBuffer {
    /// `CVPixelBufferGetPixelFormatType`.
    fn pixel_format(&self) -> u32;

    /// `CVPixelBufferGetWidth`.
    fn width(&self) -> usize;

    /// `CVPixelBufferGetHeight`.
    fn height(&self) -> usize;

    /// `CVPixelBufferGetPlaneCount`.
    fn plane_count(&self) -> usize;

    /// `CVPixelBufferLockBaseAddress(pixel, 0)`, `false` on failure.
    fn lock(&mut self) -> bool;

    /// `CVPixelBufferUnlockBaseAddress(pixel, 0)`.
    fn unlock(&mut self);

    /// `CVPixelBufferGetBaseAddressOfPlane` + `GetBytesPerRowOfPlane`.
    fn plane(&mut self, index: usize) -> Option<PlaneMut<'_>>;

    /// `CVPixelBufferGetBytesPerRowOfPlane`, without locking.
    fn plane_pitch(&self, index: usize) -> usize;

    /// `CVPixelBufferGetBaseAddressOfPlane` as a number, for the kernel's
    /// CE-detile op (`NVVTDecoder.cpp:144-145`). Never dereferenced by this
    /// crate; `0` is fine for a mock.
    fn plane_address(&self, index: usize) -> u64;

    /// `IOSurfaceGetID(CVPixelBufferGetIOSurface(pixel))`, `None` when the
    /// buffer has no IOSurface (`ceDetile` returns `false` then).
    fn iosurface_id(&self) -> Option<u32>;
}

/// `VTDecoderSessionRef` — the VideoToolbox side of one session.
pub trait VtSession {
    /// `VTDecoderSessionSetPixelBufferAttributes`; its `OSStatus` is returned
    /// to VideoToolbox unchanged by `start`.
    fn set_pixel_buffer_attributes(
        &mut self,
        attributes: &crate::format::PixelBufferAttributes,
    ) -> crate::osstatus::Status;

    /// `VTDecoderSessionGetPixelBufferPool` + `CVPixelBufferPoolCreatePixelBuffer`.
    ///
    /// `None` when there is no pool or the creation failed — `emitSurface`
    /// answers `kVTAllocationFailedErr`.
    fn create_pixel_buffer(&mut self) -> Option<Box<dyn PixelBuffer>>;

    /// `VTDecoderSessionEmitDecodedFrame(session, frame, status, info, image)`.
    fn emit(
        &mut self,
        frame: FrameToken,
        status: crate::osstatus::Status,
        info: crate::flags::InfoFlags,
        image: Option<&mut dyn PixelBuffer>,
    ) -> crate::osstatus::Status;
}

/// `mach_absolute_time` + `usleep`, as used by `Decoder::execute`.
pub trait Clock {
    /// Monotonic nanoseconds. The C code converts `mach_absolute_time` with
    /// `mach_timebase_info`; only differences are used.
    fn now_ns(&self) -> u64;

    /// `usleep(us)`.
    fn sleep_us(&self, us: u32);
}

/// [`Clock`] over [`std::time::Instant`]; the shim substitutes
/// `mach_absolute_time`.
#[derive(Debug)]
pub struct StdClock {
    start: std::time::Instant,
}

impl StdClock {
    /// A clock whose zero is now.
    pub fn new() -> Self {
        Self {
            start: std::time::Instant::now(),
        }
    }
}

impl Default for StdClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for StdClock {
    fn now_ns(&self) -> u64 {
        self.start.elapsed().as_nanos() as u64
    }

    fn sleep_us(&self, us: u32) {
        std::thread::sleep(std::time::Duration::from_micros(us as u64));
    }
}
