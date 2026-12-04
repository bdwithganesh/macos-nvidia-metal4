//! Input-buffer assembly for one NVDEC picture in flight.
//!
//! Port of `nvdec/nvdec_h264.c` lines 598-634 (`kEndSequence`,
//! `nvdec_h264_stream_begin`, `nvdec_h264_stream_slice`,
//! `nvdec_h264_stream_end`) and the `NVDEC_IN_*` constants of
//! `nvdec/nvdec_h264.h` lines 97-110.

use crate::error::{Error, Result};
use crate::h264::pic_setup::PicSetup;
use crate::nal::Nal;
use crate::util::put_u32;

/// `nvdec_h264_pic_s` (764 B).
pub const NVDEC_IN_SETUP: u32 = 0x0000;
/// `nvdec_status_s` (56 B).
pub const NVDEC_IN_STATUS: u32 = 0x0400;
/// Engine semaphore (per-picture fence).
pub const NVDEC_IN_SEM: u32 = 0x0500;
/// `u32` slice start offsets + end offset.
pub const NVDEC_IN_SLICES: u32 = 0x1000;
pub const NVDEC_IN_MAX_SLICES: u32 = 4095;
pub const NVDEC_IN_BITSTREAM: u32 = 0x8000;
/// `sizeof(nvdec_status_s)` (measured LP64 layout).
pub const NVDEC_STATUS_BYTES: usize = 56;

/// C: `kEndSequence` — `00 00 01 0b` + four zero bytes, twice.
pub const END_SEQUENCE: [u8; 16] = [
    0x00, 0x00, 0x01, 0x0b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x0b, 0x00, 0x00, 0x00, 0x00,
];

/// C: `nvdec_h264_stream`.
pub struct Stream<'a> {
    /// CPU view of the input buffer.
    pub buf: &'a mut [u8],
    /// Bitstream bytes so far.
    pub len: u32,
    pub slices: u32,
}

impl<'a> Stream<'a> {
    /// C: `nvdec_h264_stream_begin`.
    pub fn new(buf: &'a mut [u8]) -> Self {
        let mut s = Self {
            buf,
            len: 0,
            slices: 0,
        };
        s.reset();
        s
    }

    /// C: `nvdec_h264_stream_begin` again on the same buffer (the C driver
    /// re-arms the stream for every picture).
    pub fn reset(&mut self) {
        self.len = 0;
        self.slices = 0;
    }

    /// C: `nvdec_h264_stream_slice` — append `00 00 01` + NAL and record its
    /// start offset. Returns `Err(Error::NoSpace)` where C returns
    /// `NVDEC_H264_ESPACE`.
    pub fn push_slice(&mut self, nal: &Nal<'_>) -> Result<()> {
        let needed = NVDEC_IN_BITSTREAM as u64
            + self.len as u64
            + 3
            + nal.data.len() as u64
            + END_SEQUENCE.len() as u64;
        if self.slices >= NVDEC_IN_MAX_SLICES || needed > self.buf.len() as u64 {
            return Err(Error::NoSpace);
        }
        let off_at = (NVDEC_IN_SLICES + 4 * self.slices) as usize;
        if !put_u32(self.buf, off_at, self.len) {
            return Err(Error::NoSpace);
        }
        let bs = (NVDEC_IN_BITSTREAM + self.len) as usize;
        let end = bs + 3 + nal.data.len();
        match self.buf.get_mut(bs..end) {
            Some(dst) => {
                dst[0] = 0;
                dst[1] = 0;
                dst[2] = 1;
                dst[3..].copy_from_slice(nal.data);
            }
            None => return Err(Error::NoSpace),
        }
        self.slices += 1;
        self.len += 3 + nal.data.len() as u32;
        Ok(())
    }

    /// C: `nvdec_h264_stream_end` — append the end sequence, fill
    /// `stream_len`/`slice_count`, copy `setup` and clear the status block.
    pub fn end(&mut self, setup: &mut PicSetup) -> Result<()> {
        if self.slices == 0 {
            return Err(Error::Param);
        }
        let off_at = (NVDEC_IN_SLICES + 4 * self.slices) as usize;
        if !put_u32(self.buf, off_at, self.len) {
            return Err(Error::NoSpace);
        }
        let bs = (NVDEC_IN_BITSTREAM + self.len) as usize;
        if !crate::util::put_bytes(self.buf, bs, &END_SEQUENCE) {
            return Err(Error::NoSpace);
        }
        setup.stream_len = self.len + END_SEQUENCE.len() as u32;
        setup.slice_count = self.slices;
        let bytes = setup.to_bytes();
        if !crate::util::put_bytes(self.buf, NVDEC_IN_SETUP as usize, &bytes) {
            return Err(Error::NoSpace);
        }
        let status = NVDEC_IN_STATUS as usize;
        match self.buf.get_mut(status..status + NVDEC_STATUS_BYTES) {
            Some(s) => s.fill(0),
            None => return Err(Error::NoSpace),
        }
        Ok(())
    }
}
