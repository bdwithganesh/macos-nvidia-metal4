//! NVENC (NVC9B7) H.264 bring-up.
//!
//! Source: `nvenc/nvenc_h264.c` / `.h`, structures from `nvenc/nvenc_drv.h`
//! (NVENC 8.2). Only H.264 is ported: the C tree contains no HEVC/AV1 encoder
//! builder, so none is invented here (`nvenc_drv.h` has the H.265/AV1 structure
//! definitions, but no driver code that fills them).

pub mod h264;

pub use h264::{
    Addresses, CLASS, COLOC_MB_BYTES, Config, H264_HIST_BLOCK_SIZE, Layout, MAGIC, MD_OFF, ME_OFF,
    MdControl, MeControl, PIC_SETUP_BYTES, PIC_STAT_BYTES, PUSH_MAX_WORDS, PicControl, PpsData,
    PushSkip, QUANT_OFF, RateControl, SEM_OFFSET, SETUP_BUFFER_BYTES, SETUP_BYTES, SLICE_OFF,
    SLICE_STAT_BYTES, STATUS_BUFFER_BYTES, Setup, SliceControl, SpsData, SurfaceCfg, WP_OFF,
    addr_ok, bl_offset, headers, layout_init, pack, push, result, setup_init, surface,
};
