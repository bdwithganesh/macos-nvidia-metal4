//! Cursor packing and control words.
//!
//! Ports `NVGspControl::cursorImage` (`NVGspControl.cpp:5137-5207`),
//! `cursorShow` (`:5209-5234`) and `cursorMove` (`:5255-5281`).
//!
//! The head is armed with `HEAD_USAGE_BOUNDS = 0x1014` (`W256_H256`), so the
//! hardware surface is 256x256 at a 1024-byte pitch even though the driver only
//! ever receives a 64x64 image. `cursorImage` builds one 64 KiB staging block
//! with the real pitch (the rest of the 256x256 surface is already transparent)
//! and uploads it in 4 KiB pieces.
//!
//! The 0.180.13 change notes that the earlier code wrote 16 KiB packed as
//! 64-pixel rows, so the hardware read four image rows per cursor row and the
//! image was garbled. The packing here is the fixed layout.

/// Cursor image edge in pixels.
pub const IMAGE_SIZE: u32 = 64;
/// Pixels per image (64x64).
pub const IMAGE_PIXELS: usize = (IMAGE_SIZE * IMAGE_SIZE) as usize;
/// Hardware surface width (`W256_H256`).
pub const SURFACE_WIDTH: u32 = 256;
/// Hardware surface height (`W256_H256`).
pub const SURFACE_HEIGHT: u32 = 256;
/// Hardware surface pitch in bytes (256 pixels at 32 bpp).
pub const SURFACE_PITCH: u32 = 1024;
/// One cursor buffer (256 KiB), the ctxdma span of both buffers.
pub const SURFACE_BYTES: u64 = 0x40000;
/// Double buffering: `cursorBuf_ ^ 1`.
pub const BUFFER_COUNT: u32 = 2;
/// Total ctxdma span of the two buffers (512 KiB).
pub const CTXDMA_BYTES: u64 = SURFACE_BYTES * BUFFER_COUNT as u64;
/// Staging block size: 64 image rows at the surface pitch.
pub const PACKED_BYTES: usize = (IMAGE_SIZE * SURFACE_PITCH) as usize;
/// Upload granularity (`vramAccess` chunk).
pub const UPLOAD_CHUNK: usize = 0x1000;
/// Number of 4 KiB uploads in one image.
pub const UPLOAD_CHUNKS: usize = PACKED_BYTES / UPLOAD_CHUNK;

/// `CURSOR_CONTROL_ENABLE` bit 31.
pub const CONTROL_ENABLE: u32 = 0x8000_0000;
/// Cursor size field bits 9:8: 3 = `W256_H256`.
pub const SIZE_W256_H256: u32 = 3;
/// Pixel format `A8R8G8B8` (same value as the window format).
pub const FORMAT_A8R8G8B8: u32 = 0xCF;
/// `nvkms NON_PREMULT_ALPHA` K1/K2 word.
pub const ALPHA_NON_PREMULT: u32 = 0x75FF;
/// The armed `HEAD_USAGE_BOUNDS` value: `W256_H256` (never rewritten on a live
/// head; writing it tore the head down on 7 Nov).
pub const USAGE_BOUNDS_W256_H256: u32 = 0x1014;
/// Hotspot mask: each coordinate is eight bits wide.
pub const HOTSPOT_MASK: u32 = 0xFF;

/// `PRESENT_CONTROL_CURSOR` method offset (0x209C).
pub const METHOD_CONTROL_CURSOR: u32 = 0x209C;
/// Cursor DMA handle method offset (0x2088, both slots).
pub const METHOD_CURSOR_DMA: u32 = 0x2088;
/// Cursor offset method offset (0x2090, both slots).
pub const METHOD_CURSOR_OFFSET: u32 = 0x2090;
/// Cursor alpha method offset (0x20A0).
pub const METHOD_CURSOR_ALPHA: u32 = 0x20A0;

/// Why a cursor image was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorError {
    /// The source slice does not hold 64x64 pixels.
    ImageSize,
    /// The staging/output slice is not at least 64 KiB (65,536 bytes).
    PackedSize,
}

/// Packs a 64x64 ARGB image into the 256x256 pitch-1024 staging block.
///
/// Row `y` of the image goes to bytes `y * 1024 .. y * 1024 + 256`; the
/// remaining 768 bytes of each row stay zero (transparent), and rows 64..255
/// are not part of the staging block at all. Pixels are written as
/// little-endian 32-bit words, matching the C++ `UInt32` copy.
pub fn pack_into(argb: &[u32], out: &mut [u8]) -> Result<(), CursorError> {
    if argb.len() < IMAGE_PIXELS {
        return Err(CursorError::ImageSize);
    }
    if out.len() < PACKED_BYTES {
        return Err(CursorError::PackedSize);
    }
    for b in out[..PACKED_BYTES].iter_mut() {
        *b = 0;
    }
    for y in 0..IMAGE_SIZE as usize {
        let row = y * SURFACE_PITCH as usize;
        for x in 0..IMAGE_SIZE as usize {
            let px = argb[y * IMAGE_SIZE as usize + x];
            let off = row + x * 4;
            out[off..off + 4].copy_from_slice(&px.to_le_bytes());
        }
    }
    Ok(())
}

/// Convenience wrapper returning the staging block by value.
pub fn pack(argb: &[u32]) -> Result<[u8; PACKED_BYTES], CursorError> {
    let mut out = [0u8; PACKED_BYTES];
    pack_into(argb, &mut out)?;
    Ok(out)
}

/// Extracts the 64x64 image back out of a staging block.
pub fn unpack_into(packed: &[u8], out: &mut [u32]) -> Result<(), CursorError> {
    if out.len() < IMAGE_PIXELS {
        return Err(CursorError::ImageSize);
    }
    if packed.len() < PACKED_BYTES {
        return Err(CursorError::PackedSize);
    }
    for y in 0..IMAGE_SIZE as usize {
        let row = y * SURFACE_PITCH as usize;
        for x in 0..IMAGE_SIZE as usize {
            let off = row + x * 4;
            out[y * IMAGE_SIZE as usize + x] = u32::from_le_bytes([
                packed[off],
                packed[off + 1],
                packed[off + 2],
                packed[off + 3],
            ]);
        }
    }
    Ok(())
}

/// Convenience wrapper returning the image by value.
pub fn unpack(packed: &[u8]) -> Result<[u32; IMAGE_PIXELS], CursorError> {
    let mut out = [0u32; IMAGE_PIXELS];
    unpack_into(packed, &mut out)?;
    Ok(out)
}

/// Builds the `PRESENT_CONTROL_CURSOR` word:
/// `ENABLE | hotspot | W256_H256 | A8R8G8B8`.
pub fn control_word(hot_x: u32, hot_y: u32) -> u32 {
    CONTROL_ENABLE
        | ((hot_y & HOTSPOT_MASK) << 20)
        | ((hot_x & HOTSPOT_MASK) << 12)
        | (SIZE_W256_H256 << 8)
        | FORMAT_A8R8G8B8
}

/// Turns the enable bit off (`control & 0x7fffffff`), the hide/failure path.
pub fn control_disabled(control: u32) -> u32 {
    control & 0x7fff_ffff
}

/// The control word a submit should carry, taking visibility into account.
pub fn control_for(visible: bool, control: u32) -> u32 {
    if visible {
        control
    } else {
        control_disabled(control)
    }
}

/// Byte offset of buffer `index` from the cursor base.
pub fn buffer_offset_bytes(index: u32) -> u64 {
    u64::from(index % BUFFER_COUNT) * SURFACE_BYTES
}

/// Absolute surface address of buffer `index` (`(surf - base) >> 8` is the
/// method value).
pub fn buffer_surface(base: u64, index: u32) -> u64 {
    base + buffer_offset_bytes(index)
}

/// The `(surf - cursorBase_) >> 8` value for buffer `index`: 0 or 0x400.
pub fn surface_offset_words(index: u32) -> u32 {
    (buffer_offset_bytes(index) >> 8) as u32
}

/// Next buffer index (`cursorBuf_ ^ 1`).
pub fn next_buffer(index: u32) -> u32 {
    index ^ 1
}

/// Cursor position word: `(y & 0xffff) << 16 | (x & 0xffff)`.
pub fn move_word(x: i32, y: i32) -> u32 {
    ((y as u32 & 0xffff) << 16) | (x as u32 & 0xffff)
}

/// Byte range of upload chunk `chunk` inside the staging block.
pub fn upload_chunk(chunk: usize) -> Option<(usize, usize)> {
    if chunk >= UPLOAD_CHUNKS {
        return None;
    }
    let start = chunk * UPLOAD_CHUNK;
    Some((start, start + UPLOAD_CHUNK))
}

/// Test image from `cursorTest` op 1: red frame, translucent blue inside.
///
/// The C++ uses `0xffff0000` for the border and `0x800000ff` inside, i.e.
/// ARGB with alpha in bits 31:24 and blue in bits 7:0.
pub fn border_test_image() -> [u32; IMAGE_PIXELS] {
    let mut img = [0u32; IMAGE_PIXELS];
    let n = IMAGE_SIZE as usize;
    for y in 0..n {
        for x in 0..n {
            img[y * n + x] = if x < 4 || y < 4 || x > 59 || y > 59 {
                0xffff_0000
            } else {
                0x8000_00ff
            };
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern() -> [u32; IMAGE_PIXELS] {
        let mut img = [0u32; IMAGE_PIXELS];
        for y in 0..64u32 {
            for x in 0..64u32 {
                // Distinct alpha/r/g/b so byte order mistakes show up.
                img[(y * 64 + x) as usize] =
                    0x0100_0000 | ((y & 0xff) << 16) | ((x & 0xff) << 8) | ((x ^ y) & 0xff);
            }
        }
        img
    }

    #[test]
    fn pack_round_trips() {
        let img = pattern();
        let packed = pack(&img).unwrap();
        let back = unpack(&packed).unwrap();
        assert_eq!(back, img);
        assert_eq!(packed.len(), 0x10000);
        assert_eq!(PACKED_BYTES, 65_536);
        assert_eq!(UPLOAD_CHUNKS, 16);
    }

    #[test]
    fn pack_places_rows_at_the_hardware_pitch() {
        let img = pattern();
        let packed = pack(&img).unwrap();
        // Pixel (0,0) at byte 0.
        assert_eq!(
            u32::from_le_bytes([packed[0], packed[1], packed[2], packed[3]]),
            img[0]
        );
        // Pixel (63,0) at byte 252.
        assert_eq!(
            u32::from_le_bytes([packed[252], packed[253], packed[254], packed[255]]),
            img[63]
        );
        // Row 1 starts at 1024, not 256.
        assert_eq!(
            u32::from_le_bytes([packed[1024], packed[1025], packed[1026], packed[1027]]),
            img[64]
        );
        // The 768 bytes after each image row are transparent.
        for b in &packed[256..1024] {
            assert_eq!(*b, 0);
        }
        // Last image pixel:
        let last = 63 * 1024 + 63 * 4;
        assert_eq!(
            u32::from_le_bytes([
                packed[last],
                packed[last + 1],
                packed[last + 2],
                packed[last + 3]
            ]),
            img[4095]
        );
        // Nothing beyond the 64 image rows exists in the staging block.
        assert_eq!(63 * 1024 + 256, 64_768);
        assert_eq!(64 * 1024, PACKED_BYTES);
        // The last image row's padding is zero as well.
        assert!(packed[64_768..].iter().all(|b| *b == 0));
    }

    #[test]
    fn pack_zeroes_a_dirty_output() {
        let mut out = [0xFFu8; PACKED_BYTES];
        let img = [0u32; IMAGE_PIXELS];
        pack_into(&img, &mut out).unwrap();
        assert!(out.iter().all(|b| *b == 0));
    }

    #[test]
    fn size_checks() {
        let img = [0u32; IMAGE_PIXELS];
        let mut short = [0u8; PACKED_BYTES - 1];
        assert_eq!(pack_into(&img, &mut short), Err(CursorError::PackedSize));
        let mut small = [0u32; IMAGE_PIXELS - 1];
        let mut out = [0u8; PACKED_BYTES];
        assert_eq!(pack_into(&small, &mut out), Err(CursorError::ImageSize));
        assert_eq!(unpack_into(&out, &mut small), Err(CursorError::ImageSize));
        let tiny = [0u8; 16];
        let mut dst = [0u32; IMAGE_PIXELS];
        assert_eq!(unpack_into(&tiny, &mut dst), Err(CursorError::PackedSize));
    }

    #[test]
    fn control_word_golden_values() {
        // enable | W256_H256 (3 << 8) | A8R8G8B8 (0xcf)
        assert_eq!(control_word(0, 0), 0x8000_03CF);
        assert_eq!(control_word(64, 64), 0x8404_03CF);
        assert_eq!(control_word(0xFF, 0xFF), 0x8FFF_F3CF);
        // The hotspot is eight bits per axis: high bits are masked away.
        assert_eq!(control_word(0x1FF, 0x1AB), control_word(0xFF, 0xAB));
        assert_eq!(control_word(0x100, 0), control_word(0, 0));
        // Hiding clears only bit 31.
        assert_eq!(control_disabled(0x8404_03CF), 0x0404_03CF);
        assert_eq!(control_for(false, 0x8404_03CF), 0x0404_03CF);
        assert_eq!(control_for(true, 0x8404_03CF), 0x8404_03CF);
        // Alpha word and usage bounds are the captured constants.
        assert_eq!(ALPHA_NON_PREMULT, 0x75FF);
        assert_eq!(USAGE_BOUNDS_W256_H256, 0x1014);
        assert_eq!(SIZE_W256_H256, 3);
    }

    #[test]
    fn buffer_offsets_and_alternation() {
        assert_eq!(buffer_offset_bytes(0), 0);
        assert_eq!(buffer_offset_bytes(1), 0x40000);
        assert_eq!(surface_offset_words(0), 0);
        assert_eq!(surface_offset_words(1), 0x400);
        assert_eq!(buffer_surface(0xFF00000, 0), 0xFF00000);
        assert_eq!(buffer_surface(0xFF00000, 1), 0xFF40000);
        assert_eq!(CTXDMA_BYTES, 0x80000);
        assert_eq!(next_buffer(0), 1);
        assert_eq!(next_buffer(1), 0);
        // The double-buffer index is a single bit, so 2 wraps back to 0.
        assert_eq!(buffer_offset_bytes(2), 0);
    }

    #[test]
    fn move_word_encoding() {
        assert_eq!(move_word(0, 0), 0);
        assert_eq!(move_word(64, 64), 0x0040_0040);
        assert_eq!(move_word(1920, 1080), 0x0438_0780);
        // Negative coordinates are truncated to 16 bits, like the C++ cast.
        assert_eq!(move_word(-1, -1), 0xFFFF_FFFF);
        assert_eq!(move_word(-1, 3), 0x0003_FFFF);
        assert_eq!(move_word(0x1_0000, 0), 0);
    }

    #[test]
    fn upload_chunks_cover_the_staging_block() {
        assert_eq!(upload_chunk(0), Some((0, 0x1000)));
        assert_eq!(upload_chunk(15), Some((0xF000, 0x10000)));
        assert_eq!(upload_chunk(16), None);
        let mut covered = 0usize;
        for c in 0..UPLOAD_CHUNKS {
            let (s, e) = upload_chunk(c).unwrap();
            assert_eq!(s, covered);
            assert_eq!(e - s, UPLOAD_CHUNK);
            covered = e;
        }
        assert_eq!(covered, PACKED_BYTES);
    }

    #[test]
    fn test_image_matches_the_cpp_border() {
        let img = border_test_image();
        assert_eq!(img[0], 0xffff_0000); // top-left corner
        assert_eq!(img[63], 0xffff_0000); // top-right
        assert_eq!(img[63 * 64], 0xffff_0000); // bottom-left
        assert_eq!(img[63 * 64 + 63], 0xffff_0000); // bottom-right
        assert_eq!(img[4 * 64 + 4], 0x8000_00ff); // first inner pixel
        assert_eq!(img[5 * 64 + 5], 0x8000_00ff);
        assert_eq!(img[4 * 64 + 59], 0x8000_00ff);
        // Row 3 is all border, row 4 is border only at x < 4 and x > 59.
        assert!((0..64).all(|x| img[3 * 64 + x] == 0xffff_0000));
        assert_eq!(img[4 * 64 + 3], 0xffff_0000);
        assert_eq!(img[4 * 64 + 60], 0xffff_0000);
    }
}
