//! HEVC: parser, DPB state, NVDEC picture setup and methods.
//!
//! Sources:
//! - `nvdec/hevc_parse.c` / `.h` — SPS/PPS/slice-segment header parsing
//! - `nvdec/nvdec_hevc.c` / `.h` — POC, RPS marking, bumping, layout, methods
//! - `nvdec/nvdec_drv.h` — `nvdec_hevc_pic_s`
//! - `NVGspCore/NVGspVideo.hpp` — engine/chunk constants used for the input
//!   buffer offsets shared with H.264

pub mod dpb;
pub mod parse;
pub mod pic_setup;
pub mod push;

pub use dpb::{
    HevcDecoder, HevcFrame, NVDEC_HEVC_IN_SCALING, NVDEC_HEVC_IN_TILES, NVDEC_HEVC_MAX_OUT,
    NVDEC_HEVC_MISC_BYTES, NVDEC_HEVC_SURFACES,
};
pub use parse::{
    HEVC_MAX_DPB, HEVC_MAX_PPS, HEVC_MAX_SPS, HEVC_MAX_ST_RPS, NAL_AUD, NAL_BLA_N_LP, NAL_BLA_W_LP,
    NAL_CRA, NAL_EOB, NAL_EOS, NAL_IDR_N_LP, NAL_IDR_W_RADL, NAL_PPS, NAL_RASL_N, NAL_RASL_R,
    NAL_SPS, NAL_TRAIL_N, NAL_VPS, Pps, SLICE_B, SLICE_I, SLICE_P, Scaling, Slice, Sps, StRps,
    diag_scan, parse_pps, parse_slice, parse_sps, pps_tiles, scaling_default,
};
pub use pic_setup::{
    Layout, PIC_SETUP_BYTES, PicSetup, SCALING_BYTES, TILES_BYTES, layout_for, write_scaling,
    write_tiles,
};
pub use push::{Addrs, PUSH_NEED, PUSH_WORDS};
