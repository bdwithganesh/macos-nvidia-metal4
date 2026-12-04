//! H.264: parser, DPB state, NVDEC picture setup, input buffer and methods.
//!
//! Sources:
//! - `nvdec/h264_parse.c` / `.h` — Annex B split, SPS/PPS/slice parsing
//! - `nvdec/nvdec_h264.c` / `.h` — POC, marking, bumping, layout, methods
//! - `nvdec/nvdec_drv.h` — `nvdec_h264_pic_s`, `nvdec_dpb_entry_s`

pub mod dpb;
pub mod parse;
pub mod pic_setup;
pub mod push;
pub mod stream;
pub mod tile;

pub use dpb::{H264Decoder, H264Frame, NVDEC_H264_MAX_OUT, NVDEC_H264_SURFACES};
pub use parse::{
    H264_MAX_MMCO, H264_MAX_PPS, H264_MAX_SPS, Mmco, NAL_AUD, NAL_EOSEQ, NAL_EOSTREAM, NAL_IDR,
    NAL_PPS, NAL_SEI, NAL_SLICE, NAL_SPS, Pps, SLICE_B, SLICE_I, SLICE_P, SLICE_SI, SLICE_SP,
    Slice, Sps, dpb_frames, parse_pps, parse_slice, parse_sps,
};
pub use pic_setup::{DPB_ENTRY_BYTES, DpbEntry, Layout, PIC_SETUP_BYTES, PicSetup, layout_for};
pub use push::{Addrs, PUSH_WORDS, addr_ok, hdr};
pub use stream::{
    END_SEQUENCE, NVDEC_IN_BITSTREAM, NVDEC_IN_MAX_SLICES, NVDEC_IN_SEM, NVDEC_IN_SETUP,
    NVDEC_IN_SLICES, NVDEC_IN_STATUS, NVDEC_STATUS_BYTES, Stream,
};
