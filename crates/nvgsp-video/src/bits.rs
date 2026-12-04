//! RBSP bit reader and writer.
//!
//! `BitReader` is a one-for-one port of `h264_bits` / `h264_u` / `h264_ue` /
//! `h264_se` / `h264_more_rbsp_data` from `nvdec/h264_parse.c` (lines 48-86),
//! shared by the HEVC parser exactly as the C code shares it
//! (`hevc_parse.c` includes `h264_parse.h`).
//!
//! The reader is total on arbitrary input: running off the end sets
//! [`BitReader::error`] and subsequent reads return 0, matching `b->err`.
//!
//! `BitWriter` is the port of `nvenc_h264.c`'s `bit_writer` / `bit` / `bits` /
//! `ue` / `se` (lines 154-167) used to emit the SPS/PPS the encoder needs.

/// Capacity of the RBSP scratch buffer in `h264_parse.c` (`RBSP_CAP`).
pub const H264_RBSP_CAP: usize = 4096;
/// Capacity of the RBSP scratch buffer in `hevc_parse.c` (`HEVC_RBSP_CAP`).
pub const HEVC_RBSP_CAP: usize = 8192;

/// Bounds-checked MSB-first RBSP bit reader (C: `h264_bits`).
#[derive(Debug, Clone, Copy)]
pub struct BitReader<'a> {
    p: &'a [u8],
    bits: usize,
    pos: usize,
    err: bool,
}

impl<'a> BitReader<'a> {
    /// C: `h264_bits_init`.
    pub const fn new(rbsp: &'a [u8]) -> Self {
        Self {
            p: rbsp,
            bits: rbsp.len() * 8,
            pos: 0,
            err: false,
        }
    }

    /// Number of bits consumed so far (C: `b->pos`).
    #[inline]
    pub const fn pos(&self) -> usize {
        self.pos
    }

    /// Total number of bits available (C: `b->bits`).
    #[inline]
    pub const fn len_bits(&self) -> usize {
        self.bits
    }

    /// Sticky error flag (C: `b->err`).
    #[inline]
    pub const fn error(&self) -> bool {
        self.err
    }

    /// Set the sticky error flag. Used where the C code assigns `b->err = 1`
    /// directly (`skip_ref_list_mod`).
    #[inline]
    pub fn force_error(&mut self) {
        self.err = true;
    }

    /// C: `h264_u(b, n)` — read `n` bits, MSB first.
    ///
    /// `n > 32` sets the error flag and returns 0; the C version would shift by
    /// 32+ (undefined), so this is the one deliberate deviation and it only
    /// triggers on malformed syntax.
    pub fn u(&mut self, n: u32) -> u32 {
        if n > 32 {
            self.err = true;
            return 0;
        }
        let mut v = 0u32;
        for _ in 0..n {
            if self.pos >= self.bits {
                self.err = true;
                return 0;
            }
            let bit = (self.p[self.pos >> 3] >> (7 - (self.pos & 7))) & 1;
            v = (v << 1) | bit as u32;
            self.pos += 1;
        }
        v
    }

    /// C: `h264_ue` — unsigned Exp-Golomb.
    pub fn ue(&mut self) -> u32 {
        let mut lz = 0u32;
        loop {
            if self.u(1) != 0 {
                break;
            }
            lz += 1;
            if self.err || lz > 31 {
                self.err = true;
                return 0;
            }
        }
        if lz == 0 {
            0
        } else {
            ((1u32 << lz) - 1) + self.u(lz)
        }
    }

    /// C: `h264_se` — signed Exp-Golomb, with the C code's `u32` arithmetic for
    /// the `k = 0xffffffff` corner (`(k + 1)` wraps to 0).
    pub fn se(&mut self) -> i32 {
        let k = self.ue();
        if k & 1 != 0 {
            (k.wrapping_add(1) / 2) as i32
        } else {
            -((k / 2) as i32)
        }
    }

    /// Skip `n` bits (C: `h264_u(b, n)` without using the value).
    #[inline]
    pub fn skip(&mut self, n: u32) {
        let _ = self.u(n);
    }

    /// C: `h264_more_rbsp_data` — is there anything before `rbsp_stop_one_bit`?
    pub fn more_rbsp_data(&self) -> bool {
        if self.pos >= self.bits {
            return false;
        }
        // The last 1 bit in the buffer is the rbsp_stop_one_bit.
        let mut last = self.bits;
        while last > 0 && (self.p[(last - 1) >> 3] >> (7 - ((last - 1) & 7))) & 1 == 0 {
            last -= 1;
        }
        last > 0 && self.pos < last - 1
    }
}

/// Capacity of `nvenc_h264.c`'s `bit_writer::b` (128 bytes).
pub const BIT_WRITER_CAP: usize = 128;

/// MSB-first bit writer (C: `bit_writer` in `nvenc_h264.c`).
#[derive(Clone, Copy)]
pub struct BitWriter {
    b: [u8; BIT_WRITER_CAP],
    bits: usize,
    overflow: bool,
}

impl Default for BitWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl BitWriter {
    pub const fn new() -> Self {
        Self {
            b: [0u8; BIT_WRITER_CAP],
            bits: 0,
            overflow: false,
        }
    }

    /// C: `bit(w, v)` — one bit.
    pub fn bit(&mut self, v: u32) {
        if self.bits / 8 >= BIT_WRITER_CAP {
            self.overflow = true;
            self.bits += 1;
            return;
        }
        self.b[self.bits / 8] |= ((v & 1) as u8) << (7 - self.bits % 8);
        self.bits += 1;
    }

    /// C: `bits(w, v, n)` — `n` bits, MSB first.
    pub fn bits(&mut self, v: u32, n: u32) {
        let mut n = n;
        while n > 0 {
            n -= 1;
            self.bit(v >> n);
        }
    }

    /// C: `ue(w, v)`.
    pub fn ue(&mut self, v: u32) {
        let n = v + 1;
        let mut t = n;
        let mut width = 0u32;
        while {
            t >>= 1;
            t != 0
        } {
            width += 1;
        }
        for _ in 0..width {
            self.bit(0);
        }
        self.bits(n, width + 1);
    }

    /// C: `se(w, v)`.
    pub fn se(&mut self, v: i32) {
        if v <= 0 {
            self.ue((-2i64 * v as i64) as u32);
        } else {
            self.ue((2 * v - 1) as u32);
        }
    }

    /// Number of complete bytes written (C: `w->bits / 8`).
    #[inline]
    pub const fn byte_len(&self) -> usize {
        self.bits / 8
    }

    /// Raw bytes written so far.
    #[inline]
    pub fn bytes(&self) -> &[u8] {
        &self.b[..self.byte_len().min(BIT_WRITER_CAP)]
    }

    /// True if the C implementation would have written past `b[128]`.
    #[inline]
    pub const fn overflowed(&self) -> bool {
        self.overflow
    }

    /// C: `nal(w, type, out, cap)` — append `rbsp_trailing_bits`, prefix the
    /// start code `00 00 00 01` and the NAL header byte, then insert emulation
    /// prevention bytes. Returns the number of bytes written, or 0 when the
    /// output does not fit (C returns 0 too).
    pub fn nal(&mut self, nal_type: u8, out: &mut [u8]) -> usize {
        self.bit(1);
        while self.bits % 8 != 0 {
            self.bit(0);
        }
        // C: `uint8_t temp[256] = {0,0,0,1}`; the worst case here (128 byte
        // payload with an EPB after every 2 zeros) is 261 bytes, so the port
        // uses a larger staging buffer instead of overflowing. The produced
        // SPS/PPS are ~25 bytes (see tests/nvenc_golden.rs).
        let mut temp = [0u8; 5 + 2 * BIT_WRITER_CAP];
        temp[0] = 0;
        temp[1] = 0;
        temp[2] = 0;
        temp[3] = 1;
        temp[4] = nal_type;
        let mut n = 5usize;
        let mut zeros = 0u32;
        for i in 0..self.byte_len() {
            let b = self.b[i];
            if zeros >= 2 && b <= 3 {
                temp[n] = 3;
                n += 1;
                zeros = 0;
            }
            temp[n] = b;
            n += 1;
            zeros = if b != 0 { 0 } else { zeros + 1 };
        }
        match out.get_mut(..n) {
            Some(dst) => {
                dst.copy_from_slice(&temp[..n]);
                n
            }
            None => 0,
        }
    }
}
