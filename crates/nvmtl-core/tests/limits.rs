//! Boundary tests for every limit the device validates before it encodes or
//! allocates. Expected values come from `NVMTLDevice.m` / `NVMTL4.m`.

use nvmtl_core::limits::*;

fn s3(w: u64, h: u64, d: u64) -> Size3 {
    Size3::new(w, h, d)
}

#[test]
fn dispatch_grid_boundaries() {
    // Block limits are per axis, then 1024 total.
    assert!(dispatch_size_ok(s3(1, 1, 1), s3(1024, 1, 1)));
    assert!(dispatch_size_ok(s3(1, 1, 1), s3(1, 1024, 1)));
    assert!(dispatch_size_ok(s3(1, 1, 1), s3(1, 1, 64)));
    assert!(!dispatch_size_ok(s3(1, 1, 1), s3(1, 1, 65)));
    assert!(!dispatch_size_ok(s3(1, 1, 1), s3(1024, 2, 1)));
    assert!(!dispatch_size_ok(s3(1, 1, 1), s3(1025, 1, 1)));
    assert!(!dispatch_size_ok(s3(1, 1, 1), s3(0, 1, 1)));
    assert!(!dispatch_size_ok(s3(0, 1, 1), s3(1, 1, 1)));

    // Grid components must fit 32 bits and the `(grid + block - 1)` add.
    assert!(dispatch_size_ok(s3(u32::MAX as u64, 1, 1), s3(1, 1, 1)));
    assert!(!dispatch_size_ok(
        s3(u32::MAX as u64 + 1, 1, 1),
        s3(1, 1, 1)
    ));
    assert!(!dispatch_size_ok(s3(u32::MAX as u64, 1, 1), s3(2, 1, 1)));
    assert!(dispatch_size_ok(s3(u32::MAX as u64 - 1, 1, 1), s3(2, 1, 1)));

    // Volume overflow is refused rather than wrapping.
    assert!(!dispatch_size_ok(s3(1, 1, 1), s3(1024, 1024, 64)));
}

#[test]
fn threadgroups_multiply_then_validate() {
    let g = dispatch_threadgroups_grid(s3(1, 1024, 64), s3(1024, 1, 1)).unwrap();
    assert_eq!(g, s3(1024, 1024, 64));
    assert!(dispatch_threadgroups_grid(s3(1, 1, 1), s3(1024, 1024, 1)).is_err());
    assert!(dispatch_threadgroups_grid(s3(0, 1, 1), s3(1, 1, 1)).is_err());
    assert!(dispatch_threadgroups_grid(s3(u64::MAX, 1, 1), s3(2, 1, 1)).is_err());
    // Product still inside u64 but above u32: rejected by dispatch_size_ok.
    assert!(dispatch_threadgroups_grid(s3(1 << 40, 1, 1), s3(1, 1, 1)).is_err());
}

#[test]
fn metal4_size_usable() {
    assert!(size_usable(s3(1, 1, 1)));
    assert!(size_usable(s3(
        u32::MAX as u64,
        u32::MAX as u64,
        u32::MAX as u64
    )));
    assert!(!size_usable(s3(0, 1, 1)));
    assert!(!size_usable(s3(1, 0, 1)));
    assert!(!size_usable(s3(1, 1, 0)));
    assert!(!size_usable(s3(u32::MAX as u64 + 1, 1, 1)));
}

#[test]
fn buffer_and_bytes_limits() {
    assert!(max_buffer_length_ok(0));
    assert!(max_buffer_length_ok(MAX_BUFFER_LENGTH));
    assert!(!max_buffer_length_ok(MAX_BUFFER_LENGTH + 1));
    assert_eq!(MAX_BUFFER_LENGTH, 0x1_0000_0000);

    assert!(set_bytes_ok(true, 0));
    assert!(set_bytes_ok(false, 0));
    assert!(set_bytes_ok(true, 4096));
    assert!(!set_bytes_ok(true, 4097));
    assert!(!set_bytes_ok(false, 1));
}

#[test]
fn sample_count_gates() {
    for n in [1, 2, 4, 8] {
        assert!(device_supports_sample_count(n));
        assert!(texture_sample_count_ok(n));
    }
    for n in [0, 3, 5, 16] {
        assert!(!device_supports_sample_count(n));
    }
    // The texture gate accepts 0 (defaulted later) and any power of two ≤ 8.
    assert!(texture_sample_count_ok(0));
    assert!(texture_sample_count_ok(1));
    assert!(texture_sample_count_ok(2));
    assert!(texture_sample_count_ok(4));
    assert!(texture_sample_count_ok(8));
    assert!(!texture_sample_count_ok(16));
    assert!(!texture_sample_count_ok(6));
}

#[test]
fn sample_layout_table() {
    assert_eq!(sample_layout(0), Some(SAMPLE_LAYOUT_1X1));
    assert_eq!(sample_layout(1), Some(SAMPLE_LAYOUT_1X1));
    assert_eq!(sample_layout(2), Some(SAMPLE_LAYOUT_2X1));
    assert_eq!(sample_layout(4), Some(SAMPLE_LAYOUT_2X2));
    assert_eq!(sample_layout(8), Some(SAMPLE_LAYOUT_4X2));
    assert_eq!(sample_layout(3), None);
    assert_eq!(sample_layout(16), None);
    assert_eq!((SAMPLE_LAYOUT_4X2.sx, SAMPLE_LAYOUT_4X2.sy), (4, 2));
    assert_eq!(SAMPLE_LAYOUT_4X2.mode, 3);
}

#[test]
fn texture_dimension_limits() {
    assert!(texture_limits_ok(16384, 16384, 2048, 2048, 16));
    assert!(!texture_limits_ok(16385, 1, 1, 1, 1));
    assert!(!texture_limits_ok(1, 16385, 1, 1, 1));
    assert!(!texture_limits_ok(1, 1, 2049, 1, 1));
    assert!(!texture_limits_ok(1, 1, 1, 2049, 1));
    assert!(!texture_limits_ok(1, 1, 1, 1, 17));
    // Zero width passes the "limits" helper but not allocation.
    assert!(texture_limits_ok(0, 16, 1, 1, 1));
    assert!(!texture_allocation_ok(0, 16, 1, 1, 1));
    assert!(!texture_allocation_ok(16, 0, 1, 1, 1));
    assert!(texture_allocation_ok(16, 16, 1, 1, 1));
}

#[test]
fn index_sizes_and_ranges() {
    assert_eq!(index_size(IndexType::UInt16), 2);
    assert_eq!(index_size(IndexType::UInt32), 4);
    assert_eq!(IndexType::from_metal_raw(0), Some(IndexType::UInt16));
    assert_eq!(IndexType::from_metal_raw(1), Some(IndexType::UInt32));
    assert_eq!(IndexType::from_metal_raw(2), None);

    // A zero declared length means "no caller length".
    assert!(index_count_fits(1000, IndexType::UInt32, 0));
    assert!(index_count_fits(1000, IndexType::UInt32, 4000));
    assert!(!index_count_fits(1001, IndexType::UInt32, 4000));
    assert!(index_count_fits(2000, IndexType::UInt16, 4000));
    assert!(!index_count_fits(2001, IndexType::UInt16, 4000));

    // Range: offset == len is allowed only for a zero count.
    assert!(index_range_fits(0, IndexType::UInt32, 0, 16, 16));
    assert!(!index_range_fits(1, IndexType::UInt32, 0, 16, 16));
    assert!(!index_range_fits(4, IndexType::UInt32, 0, 16, 1));
    assert!(index_range_fits(4, IndexType::UInt32, 16, 16, 0));
    assert!(!index_range_fits(5, IndexType::UInt32, 16, 16, 0));
    assert!(!index_range_fits(1, IndexType::UInt32, 0, 16, 17));
    // `count * size` overflow.
    assert!(!index_range_fits(u64::MAX, IndexType::UInt32, 0, 16, 0));
    // The declared length is an upper bound in addition to the buffer.
    assert!(!index_range_fits(4, IndexType::UInt32, 12, 64, 0));
}

#[test]
fn texture_region_fits_exactly() {
    let dims = LevelDims::of_level(256, 128, 4, 0);
    assert_eq!(
        dims,
        LevelDims {
            width: 256,
            height: 128,
            depth: 4
        }
    );
    assert!(texture_region_fits(dims, [0, 0, 0], [256, 128, 4]));
    assert!(texture_region_fits(dims, [255, 127, 3], [1, 1, 1]));
    assert!(!texture_region_fits(dims, [1, 0, 0], [256, 1, 1]));
    assert!(!texture_region_fits(dims, [0, 1, 0], [1, 128, 1]));
    assert!(!texture_region_fits(dims, [0, 0, 1], [1, 1, 4]));
    // A zero depth means one slice.
    assert!(texture_region_fits(dims, [0, 0, 3], [1, 1, 0]));
    assert!(!texture_region_fits(dims, [0, 0, 4], [1, 1, 0]));
    // Subtraction-based: origin+size near usize::MAX cannot wrap.
    assert!(!texture_region_fits(dims, [u64::MAX - 1, 0, 0], [4, 1, 1]));

    // Mip level dimensions are `max(w >> level, 1)`.
    assert_eq!(LevelDims::of_level(256, 128, 4, 1).width, 128);
    assert_eq!(LevelDims::of_level(256, 128, 4, 7).width, 2);
    assert_eq!(LevelDims::of_level(256, 128, 4, 20).width, 1);
    assert_eq!(LevelDims::of_level(256, 128, 4, 20).depth, 1);

    assert!(texture_region_fits_level(
        LevelDims::of_level(256, 128, 1, 0),
        9,
        1,
        8,
        0,
        [0, 0, 0],
        [1, 1, 1]
    ));
    assert!(!texture_region_fits_level(
        LevelDims::of_level(256, 128, 1, 0),
        9,
        1,
        9,
        0,
        [0, 0, 0],
        [1, 1, 1]
    ));
    assert!(!texture_region_fits_level(
        LevelDims::of_level(256, 128, 1, 0),
        9,
        1,
        0,
        1,
        [0, 0, 0],
        [1, 1, 1]
    ));
}

#[test]
fn two_d_copy_spans() {
    assert_eq!(buffer_2d_span(1, 256, 256), Some(256));
    assert_eq!(buffer_2d_span(4, 256, 256), Some(1024));
    assert_eq!(buffer_2d_span(0, 256, 256), None);
    // C gate: pitch > (MAX - rb) / (rows - 1).
    assert_eq!(buffer_2d_span(2, u64::MAX, 1), None);

    assert!(copy_2d_fits(4, 256, 256, 256, 0, 0, 1024, 1024));
    assert!(copy_2d_fits(4, 256, 256, 256, 0, 0, 1024, 1024));
    assert!(!copy_2d_fits(4, 256, 256, 256, 1, 0, 1024, 1024));
    assert!(!copy_2d_fits(4, 256, 256, 256, 0, 1, 1024, 1024));
    // Last row ends exactly at the buffer length.
    assert!(copy_2d_fits(2, 512, 512, 16, 0, 0, 528, 528));
    assert!(!copy_2d_fits(2, 512, 512, 17, 0, 0, 528, 528));
    assert!(!copy_2d_fits(0, 1, 1, 1, 0, 0, 1, 1));
    assert!(!copy_2d_fits(1, 1, 1, 0, 0, 0, 1, 1));
}

#[test]
fn zeta_geometry() {
    // 64-byte rounding for colour, 128 for paired ZF32_X24S8 on native615.
    assert_eq!(zeta_pitch(10, 1, 4, false, false), 64);
    assert_eq!(zeta_pitch(16, 1, 4, false, false), 64);
    assert_eq!(zeta_pitch(17, 1, 4, false, false), 128);
    assert_eq!(zeta_pitch(10, 2, 4, false, false), 128);
    assert_eq!(zeta_pitch(10, 1, 8, true, true), 128);
    assert_eq!(zeta_pitch(6, 1, 8, false, true), 64);
    assert_eq!(zeta_pitch(6, 1, 8, true, true), 128);

    assert_eq!(zeta_block_height_log2(1, 1), 0);
    assert_eq!(zeta_block_height_log2(8, 1), 0);
    assert_eq!(zeta_block_height_log2(9, 1), 1);
    assert_eq!(zeta_block_height_log2(64, 2), 4);
    assert_eq!(zeta_block_height_log2(128, 2), 4); // clamped at 4
    assert_eq!(zeta_block_height_log2(1, 8), 0);
    assert_eq!(zeta_block_height_log2(2, 8), 1);

    assert_eq!(zeta_rows(1, 1, 0), 8);
    assert_eq!(zeta_rows(8, 1, 0), 8);
    assert_eq!(zeta_rows(9, 1, 0), 16);
    assert_eq!(zeta_rows(9, 2, 1), 32);
}

#[test]
fn counter_descriptor_gate() {
    assert!(counter_sample_buffer_ok(true, 1));
    assert!(counter_sample_buffer_ok(true, 32768));
    assert!(!counter_sample_buffer_ok(true, 0));
    assert!(!counter_sample_buffer_ok(true, 32769));
    assert!(!counter_sample_buffer_ok(false, 1));
    assert!(!depth24_stencil8_supported(true));
    assert!(depth24_stencil8_supported(false));
}

#[test]
fn error_text_matches_the_driver() {
    assert!(
        LimitError::DispatchSize {
            grid: s3(1, 1, 1),
            block: s3(0, 1, 1)
        }
        .to_string()
        .starts_with("dispatch rejected invalid grid")
    );
    assert_eq!(
        LimitError::BufferTooLong(1).to_string(),
        "buffer length 1 exceeds the 4 GiB device limit"
    );
}
