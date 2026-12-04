//! Byte and bit-field access helpers.
//!
//! The C structures (`nvdec_h264_pic_s`, `nvdec_h264_drv_pic_setup_s`, ...) are
//! C bit-field aggregates whose layout was measured with clang
//! `-target x86_64-apple-darwin -fdump-record-layouts` (the LP64 ABI the driver
//! is built for; `venc_h264.c` asserts the same sizes under `__LP64__`). This
//! module does the explicit little-endian bit packing those layouts require, so
//! no `unsafe` pointer casts are needed and every write is bounds-checked.

/// Read a `u16` at `off`.
#[inline]
pub fn u16_at(bytes: &[u8], off: usize) -> Option<u16> {
    let s = bytes.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

/// Read a `u32` at `off`.
#[inline]
pub fn u32_at(bytes: &[u8], off: usize) -> Option<u32> {
    let s = bytes.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Read a `u64` at `off`.
#[inline]
pub fn u64_at(bytes: &[u8], off: usize) -> Option<u64> {
    let s = bytes.get(off..off.checked_add(8)?)?;
    let mut v = [0u8; 8];
    v.copy_from_slice(s);
    Some(u64::from_le_bytes(v))
}

/// Write a `u16` at `off`; `false` when out of bounds.
#[inline]
pub fn put_u16(out: &mut [u8], off: usize, v: u16) -> bool {
    match out.get_mut(off..off.wrapping_add(2)) {
        Some(s) => {
            s.copy_from_slice(&v.to_le_bytes());
            true
        }
        None => false,
    }
}

/// Write a `u32` at `off`; `false` when out of bounds.
#[inline]
pub fn put_u32(out: &mut [u8], off: usize, v: u32) -> bool {
    match out.get_mut(off..off.wrapping_add(4)) {
        Some(s) => {
            s.copy_from_slice(&v.to_le_bytes());
            true
        }
        None => false,
    }
}

/// Write a `u64` at `off`; `false` when out of bounds.
#[inline]
pub fn put_u64(out: &mut [u8], off: usize, v: u64) -> bool {
    match out.get_mut(off..off.wrapping_add(8)) {
        Some(s) => {
            s.copy_from_slice(&v.to_le_bytes());
            true
        }
        None => false,
    }
}

/// Load `width` bits (`1..=32`) starting at absolute bit offset `bit_off`,
/// least-significant bit of the first byte first (the LP64 bit-field order).
///
/// Returns `None` when the range leaves `buf` or `width` is 0 or > 32.
pub fn get_bits(buf: &[u8], bit_off: usize, width: u32) -> Option<u32> {
    if width == 0 || width > 32 {
        return None;
    }
    let mut v = 0u32;
    for i in 0..width as usize {
        let bit = bit_off.checked_add(i)?;
        let byte = *buf.get(bit >> 3)?;
        let b = (byte >> (bit & 7)) & 1;
        v |= (b as u32) << i;
    }
    Some(v)
}

/// Store the low `width` bits of `value` at absolute bit offset `bit_off`
/// (LP64 bit-field order: first field occupies the least-significant bits).
///
/// Returns `false` when the range leaves `buf` or `width` is 0 or > 32.
pub fn set_bits(buf: &mut [u8], bit_off: usize, width: u32, value: u32) -> bool {
    if width == 0 || width > 32 {
        return false;
    }
    if bit_off
        .checked_add(width as usize)
        .is_none_or(|end| end > buf.len() * 8)
    {
        return false;
    }
    for i in 0..width as usize {
        let bit = bit_off + i;
        let idx = bit >> 3;
        let mask = 1u8 << (bit & 7);
        if (value >> i) & 1 != 0 {
            buf[idx] |= mask;
        } else {
            buf[idx] &= !mask;
        }
    }
    true
}

/// Store a signed value as a two's-complement bit field of `width` bits.
#[inline]
pub fn set_bits_signed(buf: &mut [u8], bit_off: usize, width: u32, value: i32) -> bool {
    let mask = if width >= 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    };
    set_bits(buf, bit_off, width, (value as u32) & mask)
}

/// Sign-extend `width` bits to `i32`.
#[inline]
pub fn sign_extend(value: u32, width: u32) -> i32 {
    if width == 0 || width >= 32 {
        return value as i32;
    }
    let shift = 32 - width;
    ((value << shift) as i32) >> shift
}

/// Absolute bit offset of `(byte_off, bit_in_byte)`.
#[inline]
pub const fn bit_at(byte_off: usize, bit_in_byte: u32) -> usize {
    byte_off * 8 + bit_in_byte as usize
}

/// Copy `src` into `dst[off..]`, returning `false` if it does not fit.
pub fn put_bytes(dst: &mut [u8], off: usize, src: &[u8]) -> bool {
    match dst.get_mut(off..off.wrapping_add(src.len())) {
        Some(s) => {
            s.copy_from_slice(src);
            true
        }
        None => false,
    }
}
