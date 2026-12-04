//! Device limits and the validation predicates around them.
//!
//! Source: `NVMTLDriver/NVMTLDevice.m`
//!
//! * `maxThreadsPerThreadgroup` — D:6273 `(1024,1024,64)`
//! * `maxThreadgroupMemoryLength` — D:6274 `32768`
//! * `maxBufferLength` — D:8698 `4ull << 30`
//! * `supportsSampleCount:` — D:6286 `{1,2,4,8}`
//! * texture dimension/sample gates — D:1035-1036, 1116-1117, 7321-7336
//! * `nvDispatchSizeOK` — D:2519-2538
//! * `dispatchThreads` / `dispatchThreadgroups` — D:2698-2730
//! * `nvM4IndexSize` / `nvM4IndexCountFits` / `nvM4IndexRangeFits` — `NVMTL4.m:159-182`
//! * `nvTexRegionFits` — D:535-556
//! * `nvCopy2DFrom...` span guards — D:4733-4746
//! * `nvSampleLayout` — D:503-517
//! * `nvZetaPitch` / `nvZetaEnsure` block height — D:3016-3032
//! * counter sample buffer gate — D:6305-6310
//!
//! `MTLSize`/`NSRange` are plain integers here. `NSUInteger` is modelled as
//! `u64`, the width of the macOS build the driver targets.

use core::fmt;

/// `(1024, 1024, 64)` — `NVMTLDevice.m:6273`.
pub const MAX_THREADS_PER_THREADGROUP: Size3 = Size3 {
    width: 1024,
    height: 1024,
    depth: 64,
};

/// `32768` — `NVMTLDevice.m:6274`.
pub const MAX_THREADGROUP_MEMORY_LENGTH: u64 = 32768;

/// `4ull << 30` — `NVMTLDevice.m:8698` and the same gate at `6362-6368`.
pub const MAX_BUFFER_LENGTH: u64 = 4 << 30;

/// `n == 1 || n == 2 || n == 4 || n == 8` — `NVMTLDevice.m:6286`.
pub const SUPPORTED_SAMPLE_COUNTS: [u32; 4] = [1, 2, 4, 8];

/// `td.width > 16384 || td.height > 16384` — D:1035, 1116, 6522, 7321.
pub const MAX_TEXTURE_DIMENSION: u64 = 16384;
/// `td.depth > 2048` — D:1036, 1117, 7322.
pub const MAX_TEXTURE_DEPTH: u64 = 2048;
/// `td.arrayLength > 2048` — D:1036, 1117, 7322.
pub const MAX_TEXTURE_ARRAY_LENGTH: u64 = 2048;
/// `td.mipmapLevelCount > 16` — D:1036, 1117.
pub const MAX_TEXTURE_MIPMAP_LEVELS: u64 = 16;
/// `td.sampleCount > 8` or not a power of two — D:7335.
pub const MAX_TEXTURE_SAMPLES: u64 = 8;

/// `setBytes:` length limit — D:2591, 370, and the MTL4 encoder.
pub const MAX_SET_BYTES_LENGTH: u64 = 4096;
/// `nvDispatchSizeOK`'s total threads per group — D:2536.
pub const MAX_THREADS_PER_GROUP_TOTAL: u64 = 1024;
/// `kMaxCta = 99u * 1024` in `qmdShared` (`NVMTLGsp.m:1832`).
pub const MAX_SHARED_MEMORY_PER_CTA: u64 = 99 * 1024;
/// `d.sampleCount > (1u << 15)` — D:6306.
pub const MAX_COUNTER_SAMPLES: u64 = 1 << 15;
/// `NV_GT_N` ring size of the draw timer — `NVMTLGsp.m:2538` (diagnostic).
pub const GPU_TIME_RING: usize = 4096;

/// A three-component size, matching `MTLSize`'s field widths (`NSUInteger`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size3 {
    pub width: u64,
    pub height: u64,
    pub depth: u64,
}

impl Size3 {
    pub const fn new(width: u64, height: u64, depth: u64) -> Self {
        Self {
            width,
            height,
            depth,
        }
    }

    pub fn is_positive(self) -> bool {
        self.width != 0 && self.height != 0 && self.depth != 0
    }

    /// `width * height * depth`, checked.
    pub fn volume(self) -> Option<u64> {
        self.width.checked_mul(self.height)?.checked_mul(self.depth)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LimitError {
    /// `nvDispatchSizeOK` returned false.
    DispatchSize {
        grid: Size3,
        block: Size3,
    },
    /// `dispatchThreadgroups`' `groups * block` multiplication overflowed
    /// `NSUInteger` (D:2721-2727) or the product is not a usable grid.
    ThreadgroupProduct {
        groups: Size3,
        block: Size3,
    },
    /// A texture descriptor exceeds the hardware/allocation gate.
    TextureDimensions {
        width: u64,
        height: u64,
        depth: u64,
        array_length: u64,
        mipmaps: u64,
    },
    UnsupportedSampleCount(u64),
    BufferTooLong(u64),
    SetBytesTooLong(u64),
    IndexType,
    IndexRange,
    TextureRegion,
    CopySpan,
    CounterSamples(u64),
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LimitError::DispatchSize { grid, block } => write!(
                f,
                "dispatch rejected invalid grid {}x{}x{} block {}x{}x{}",
                grid.width, grid.height, grid.depth, block.width, block.height, block.depth
            ),
            LimitError::ThreadgroupProduct { groups, block } => write!(
                f,
                "dispatchThreadgroups rejected invalid/overflowing grid {}x{}x{} × {}x{}x{}",
                groups.width, groups.height, groups.depth, block.width, block.height, block.depth
            ),
            LimitError::TextureDimensions {
                width,
                height,
                depth,
                array_length,
                mipmaps,
            } => write!(
                f,
                "texture {width}x{height}x{depth} array {array_length} mips {mipmaps} over the device limits"
            ),
            LimitError::UnsupportedSampleCount(n) => {
                write!(f, "texture sample count {n} unsupported")
            }
            LimitError::BufferTooLong(n) => {
                write!(f, "buffer length {n} exceeds the 4 GiB device limit")
            }
            LimitError::SetBytesTooLong(n) => write!(f, "setBytes length {n} > 4096"),
            LimitError::IndexType => write!(f, "index type has no byte size"),
            LimitError::IndexRange => write!(f, "index draw does not fit the buffer"),
            LimitError::TextureRegion => write!(f, "texture region outside level/slice"),
            LimitError::CopySpan => write!(f, "2D copy span overflows or leaves the buffer"),
            LimitError::CounterSamples(n) => {
                write!(f, "counter sample count {n} outside 1..=32768")
            }
        }
    }
}

impl std::error::Error for LimitError {}

/// `nvDispatchSizeOK` (`NVMTLDevice.m:2522-2538`).
///
/// Every clause is copied in order. The last three guards prevent the
/// 32-bit `(grid + block - 1) / block` arithmetic in the native launch from
/// wrapping; `grid` components are `NSUInteger` at this point and are
/// narrowed to `u32` later by the caller.
pub fn dispatch_size_ok(grid: Size3, block: Size3) -> bool {
    if !grid.is_positive() || !block.is_positive() {
        return false;
    }
    if grid.width > u64::from(u32::MAX)
        || grid.height > u64::from(u32::MAX)
        || grid.depth > u64::from(u32::MAX)
    {
        return false;
    }
    if block.width > 1024 || block.height > 1024 || block.depth > 64 {
        return false;
    }
    if grid.width > u64::from(u32::MAX) - (block.width - 1)
        || grid.height > u64::from(u32::MAX) - (block.height - 1)
        || grid.depth > u64::from(u32::MAX) - (block.depth - 1)
    {
        return false;
    }
    // The C checks `block.width * block.height` against NSUIntegerMax; the
    // values are already ≤ 1024, so only the total is reachable.
    let Some(total) = block.volume() else {
        return false;
    };
    total <= MAX_THREADS_PER_GROUP_TOTAL
}

/// `-[NVMTLComputeEncoder dispatchThreadgroups:threadsPerThreadgroup:]`
/// (`NVMTLDevice.m:2720-2729`): multiply with an `NSUInteger` overflow gate,
/// then run [`dispatch_size_ok`].
pub fn dispatch_threadgroups_grid(groups: Size3, block: Size3) -> Result<Size3, LimitError> {
    if !groups.is_positive() || !block.is_positive() {
        return Err(LimitError::ThreadgroupProduct { groups, block });
    }
    let width = groups
        .width
        .checked_mul(block.width)
        .ok_or(LimitError::ThreadgroupProduct { groups, block })?;
    let height = groups
        .height
        .checked_mul(block.height)
        .ok_or(LimitError::ThreadgroupProduct { groups, block })?;
    let depth = groups
        .depth
        .checked_mul(block.depth)
        .ok_or(LimitError::ThreadgroupProduct { groups, block })?;
    let grid = Size3::new(width, height, depth);
    if !dispatch_size_ok(grid, block) {
        return Err(LimitError::ThreadgroupProduct { groups, block });
    }
    Ok(grid)
}

/// `nvM4SizeUsable` (`NVMTL4.m:184-187`): non-zero and each component inside
/// 32 bits.
pub fn size_usable(size: Size3) -> bool {
    size.is_positive()
        && size.width <= u64::from(u32::MAX)
        && size.height <= u64::from(u32::MAX)
        && size.depth <= u64::from(u32::MAX)
}

/// The gate shared by `newBufferWithLength:` and its byte/private variants
/// (`NVMTLDevice.m:6362-6368`).
pub fn max_buffer_length_ok(length: u64) -> bool {
    length <= MAX_BUFFER_LENGTH
}

/// `setBytes:` (`NVMTLDevice.m:2591`, `NVMTL4.m:370`). A null pointer with a
/// non-zero length is rejected too; `buf` models the pointer.
pub fn set_bytes_ok(buf_present: bool, length: u64) -> bool {
    (buf_present || length == 0) && length <= MAX_SET_BYTES_LENGTH
}

/// `supportsSampleCount:` (`NVMTLDevice.m:6286`).
pub fn device_supports_sample_count(n: u64) -> bool {
    SUPPORTED_SAMPLE_COUNTS.contains(&(n as u32)) && n <= u64::from(u32::MAX)
}

/// The texture-allocation gate at D:7335: sample count at most 8 and a power
/// of two. Zero is accepted here and defaulted to one later.
pub fn texture_sample_count_ok(n: u64) -> bool {
    n <= MAX_TEXTURE_SAMPLES && (n == 0 || n & (n - 1) == 0)
}

/// The descriptor gate at D:1035-1036 / 1116-1117: no round-trip to the
/// hardware for values over the readback/CTA limits.
pub fn texture_limits_ok(
    width: u64,
    height: u64,
    depth: u64,
    array_length: u64,
    mipmaps: u64,
) -> bool {
    width <= MAX_TEXTURE_DIMENSION
        && height <= MAX_TEXTURE_DIMENSION
        && depth <= MAX_TEXTURE_DEPTH
        && array_length <= MAX_TEXTURE_ARRAY_LENGTH
        && mipmaps <= MAX_TEXTURE_MIPMAP_LEVELS
}

/// The stricter allocation gate at D:7320-7322 and 6522, which additionally
/// requires a non-zero width and height.
pub fn texture_allocation_ok(
    width: u64,
    height: u64,
    depth: u64,
    array_length: u64,
    mipmaps: u64,
) -> bool {
    width != 0 && height != 0 && texture_limits_ok(width, height, depth, array_length, mipmaps)
}

/// `MTLIndexType` values the driver understands. Raw values are Metal's:
/// `MTLIndexTypeUInt16 = 0`, `MTLIndexTypeUInt32 = 1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexType {
    UInt16,
    UInt32,
}

impl IndexType {
    pub fn from_metal_raw(raw: u64) -> Option<Self> {
        match raw {
            0 => Some(Self::UInt16),
            1 => Some(Self::UInt32),
            _ => None,
        }
    }
}

/// `nvM4IndexSize` (`NVMTL4.m:159-161`): 2 or 4 bytes, 0 for an unknown type.
pub fn index_size(t: IndexType) -> u64 {
    match t {
        IndexType::UInt16 => 2,
        IndexType::UInt32 => 4,
    }
}

/// `nvM4IndexCountFits` (`NVMTL4.m:163-167`). `declared_length == 0` means
/// the caller supplied no length and only the type is checked.
pub fn index_count_fits(count: u64, t: IndexType, declared_length: u64) -> bool {
    let sz = index_size(t);
    !(declared_length != 0 && count > declared_length / sz)
}

/// `nvM4IndexRangeFits` (`NVMTL4.m:173-182`): the declared length **and** the
/// owning buffer, subtraction-based, with a `count * size` overflow gate.
pub fn index_range_fits(
    count: u64,
    t: IndexType,
    declared_length: u64,
    buffer_length: u64,
    offset: u64,
) -> bool {
    let sz = index_size(t);
    if offset > buffer_length {
        return false;
    }
    let Some(bytes) = count.checked_mul(sz) else {
        return false;
    };
    if declared_length != 0 && bytes > declared_length {
        return false;
    }
    bytes <= buffer_length - offset
}

/// Level dimensions of a mip chain: `max(w >> level, 1)` etc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelDims {
    pub width: u64,
    pub height: u64,
    pub depth: u64,
}

impl LevelDims {
    pub fn of_level(width: u64, height: u64, depth: u64, level: u32) -> Self {
        Self {
            width: (width >> level.min(63)).max(1),
            height: (height >> level.min(63)).max(1),
            depth: (depth >> level.min(63)).max(1),
        }
    }
}

/// `nvTexRegionFits` (`NVMTLDevice.m:539-556`).
///
/// `level == None` models a texture without a block-linear layout: any
/// non-zero level or slice is refused. `size.depth == 0` means one slice,
/// as in the C (`r.size.depth ? r.size.depth : 1`).
pub fn texture_region_fits(
    dims: LevelDims,
    region_origin: [u64; 3],
    region_size: [u64; 3],
) -> bool {
    let [x, y, z] = region_origin;
    let [w, h, d] = region_size;
    if x > dims.width || w > dims.width - x {
        return false;
    }
    if y > dims.height || h > dims.height - y {
        return false;
    }
    let zs = if d == 0 { 1 } else { d };
    !(z > dims.depth || zs > dims.depth - z)
}

/// Layout-aware wrapper: `levels`/`layers` bound the level/slice first.
pub fn texture_region_fits_level(
    base: LevelDims,
    levels: u32,
    layers: u32,
    level: u32,
    slice: u32,
    region_origin: [u64; 3],
    region_size: [u64; 3],
) -> bool {
    if level >= levels || slice >= layers {
        return false;
    }
    texture_region_fits(
        LevelDims::of_level(base.width, base.height, base.depth, level),
        region_origin,
        region_size,
    )
}

/// `nvCopy2DFrom...` span (`NVMTLDevice.m:4737-4743`): `(rows-1)*pitch +
/// row_bytes`, with the C's own overflow gate.
pub fn buffer_2d_span(rows: u64, pitch: u64, row_bytes: u64) -> Option<u64> {
    if rows == 0 {
        return None;
    }
    if rows > 1 && pitch > (u64::MAX - row_bytes) / (rows - 1) {
        return None;
    }
    (rows - 1).checked_mul(pitch)?.checked_add(row_bytes)
}

/// The full `nvCopy2DFrom` gate: both spans fit their buffers.
#[allow(clippy::too_many_arguments)]
pub fn copy_2d_fits(
    rows: u64,
    src_pitch: u64,
    dst_pitch: u64,
    row_bytes: u64,
    src_offset: u64,
    dst_offset: u64,
    src_len: u64,
    dst_len: u64,
) -> bool {
    if rows == 0 || row_bytes == 0 {
        return false;
    }
    let (Some(sspan), Some(dspan)) = (
        buffer_2d_span(rows, src_pitch, row_bytes),
        buffer_2d_span(rows, dst_pitch, row_bytes),
    ) else {
        return false;
    };
    src_offset <= src_len
        && sspan <= src_len - src_offset
        && dst_offset <= dst_len
        && dspan <= dst_len - dst_offset
}

/// `nvSampleLayout` (`NVMTLDevice.m:504-517`): samples per pixel in x/y and
/// the `SET_ANTI_ALIAS` mode (NIL's layouts: 2X1, 2X2, 4X2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleLayout {
    pub sx: u32,
    pub sy: u32,
    pub mode: u32,
}

pub const SAMPLE_LAYOUT_1X1: SampleLayout = SampleLayout {
    sx: 1,
    sy: 1,
    mode: 0,
};
pub const SAMPLE_LAYOUT_2X1: SampleLayout = SampleLayout {
    sx: 2,
    sy: 1,
    mode: 1,
};
pub const SAMPLE_LAYOUT_2X2: SampleLayout = SampleLayout {
    sx: 2,
    sy: 2,
    mode: 2,
};
pub const SAMPLE_LAYOUT_4X2: SampleLayout = SampleLayout {
    sx: 4,
    sy: 2,
    mode: 3,
};

pub fn sample_layout(samples: u64) -> Option<SampleLayout> {
    match samples {
        0 | 1 => Some(SAMPLE_LAYOUT_1X1),
        2 => Some(SAMPLE_LAYOUT_2X1),
        4 => Some(SAMPLE_LAYOUT_2X2),
        8 => Some(SAMPLE_LAYOUT_4X2),
        _ => None,
    }
}

/// `nvZetaPitch` (`NVMTLDevice.m:3016-3019`): `w * sx * bpp` rounded to 64
/// bytes, or 128 for the paired `ZF32_X24S8` GOBs on native615.
pub fn zeta_pitch(width: u64, sx: u64, bpp: u64, native615: bool, depth32f_s8: bool) -> u64 {
    let a: u64 = if depth32f_s8 && native615 { 127 } else { 63 };
    (width * sx * bpp + a) & !a
}

/// `nvZetaEnsure`'s block height (`NVMTLDevice.m:3022-3024`):
/// smallest `bh` in `0..=4` with `8 << bh >= h * sy`.
pub fn zeta_block_height_log2(height: u64, sy: u64) -> u32 {
    let mut bh = 0;
    while bh < 4 && (8u64 << bh) < height * sy {
        bh += 1;
    }
    bh
}

/// `nvZetaEnsure`'s row count: `height * sy` rounded up to the block height.
pub fn zeta_rows(height: u64, sy: u64, block_height_log2: u32) -> u64 {
    let block = 8u64 << block_height_log2;
    (height * sy + block - 1) & !(block - 1)
}

/// `-[NVMTLDevice newCounterSampleBufferWithDescriptor:error:]`
/// (`NVMTLDevice.m:6305-6310`): only the timestamp set, `1..=32768` samples.
pub fn counter_sample_buffer_ok(is_timestamp_set: bool, sample_count: u64) -> bool {
    is_timestamp_set && sample_count != 0 && sample_count <= MAX_COUNTER_SAMPLES
}

/// `isDepth24Stencil8PixelFormatSupported` (`NVMTLDevice.m:6343`).
pub fn depth24_stencil8_supported(native615: bool) -> bool {
    !native615
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_limits_are_accepted() {
        assert!(dispatch_size_ok(
            Size3::new(1024, 1024, 64),
            Size3::new(1024, 1, 1)
        ));
        assert!(!dispatch_size_ok(
            Size3::new(1024, 1024, 64),
            Size3::new(1024, 2, 1)
        ));
        assert!(max_buffer_length_ok(MAX_BUFFER_LENGTH));
        assert!(!max_buffer_length_ok(MAX_BUFFER_LENGTH + 1));
    }
}
