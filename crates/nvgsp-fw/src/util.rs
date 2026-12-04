//! Bounds-checked little-endian field access. Every helper returns `None`
//! instead of panicking, so parsers stay total on arbitrary input.

#[inline]
pub(crate) fn u16_at(bytes: &[u8], off: usize) -> Option<u16> {
    let s = bytes.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

#[inline]
pub(crate) fn u32_at(bytes: &[u8], off: usize) -> Option<u32> {
    let s = bytes.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
pub(crate) fn u64_at(bytes: &[u8], off: usize) -> Option<u64> {
    let s = bytes.get(off..off.checked_add(8)?)?;
    let mut v = [0u8; 8];
    v.copy_from_slice(s);
    Some(u64::from_le_bytes(v))
}

#[inline]
pub(crate) fn put_u16(out: &mut [u8], off: usize, v: u16) -> bool {
    match out.get_mut(off..off + 2) {
        Some(s) => {
            s.copy_from_slice(&v.to_le_bytes());
            true
        }
        None => false,
    }
}

#[inline]
pub(crate) fn put_u32(out: &mut [u8], off: usize, v: u32) -> bool {
    match out.get_mut(off..off + 4) {
        Some(s) => {
            s.copy_from_slice(&v.to_le_bytes());
            true
        }
        None => false,
    }
}

#[inline]
pub(crate) fn put_u64(out: &mut [u8], off: usize, v: u64) -> bool {
    match out.get_mut(off..off + 8) {
        Some(s) => {
            s.copy_from_slice(&v.to_le_bytes());
            true
        }
        None => false,
    }
}

#[inline]
pub(crate) fn put_u8(out: &mut [u8], off: usize, v: u8) -> bool {
    match out.get_mut(off) {
        Some(b) => {
            *b = v;
            true
        }
        None => false,
    }
}
