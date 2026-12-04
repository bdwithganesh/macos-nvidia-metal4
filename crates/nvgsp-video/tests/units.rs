//! Unit tests for the ABI layouts, constants and builders that the golden
//! vectors cannot cover (they only exercise the paths the C driver runs).
//!
//! The expected offsets are the ones clang `-target x86_64-apple-darwin
//! -fdump-record-layouts` printed for the same headers; they are re-checked
//! against the C headers by `tools/oracle/lp64_layout.c`.
#![allow(
    clippy::field_reassign_with_default,
    clippy::drop_non_drop,
    clippy::unnecessary_map_or
)]

use nvgsp_video::Error;
use nvgsp_video::bits::BitReader;
use nvgsp_video::engine;
use nvgsp_video::h264::{self, DpbEntry, PicSetup, layout_for, tile};
use nvgsp_video::hevc;
use nvgsp_video::nvenc;
use nvgsp_video::util::{get_bits, sign_extend};

// ---------------------------------------------------------------------------
// bit reader
// ---------------------------------------------------------------------------

#[test]
fn bit_reader_matches_c_semantics() {
    // 0b1010_0110, 0b0101_1111, 0b1xxxxxxx (rbsp_stop_one_bit)
    let data = [0xa6, 0x5f, 0x80];
    let mut b = BitReader::new(&data);
    assert_eq!(b.u(1), 1);
    assert_eq!(b.u(3), 2);
    assert_eq!(b.u(4), 6);
    assert_eq!(b.ue(), 1); // '010' -> 1
    assert_eq!(b.pos(), 8 + 3);
    b.skip(1);
    assert!(!b.error());
    // run past the end: sticky error, zero result
    assert_eq!(b.u(32), 0);
    assert!(b.error());
}

#[test]
fn exp_golomb_round_trip() {
    // ue(v) for 0..=5 is 1, 010, 011, 00100, 00101, 00110
    // ue(0..=5) = 1, 010, 011, 00100, 00101, 00110
    let data = [0xa6, 0x42, 0x98];
    let mut b = BitReader::new(&data);
    for want in 0..=5u32 {
        assert_eq!(b.ue(), want, "ue({want})");
    }
    // se(1), se(-1), se(2) = ue(1), ue(2), ue(3)
    let mut b = BitReader::new(&[0x4c, 0x80]);
    assert_eq!(b.se(), 1); // ue 1
    assert_eq!(b.se(), -1); // ue 2
    assert_eq!(b.se(), 2); // ue 3
    assert_eq!(sign_extend(0b1111_1111, 4), -1);
}

#[test]
fn more_rbsp_data_stops_at_stop_bit() {
    // 0x80 = 1 followed by zeros: only the stop bit, so no data
    let data = [0x80];
    let b = BitReader::new(&data);
    assert!(!b.more_rbsp_data());
    // 0xc0 = 1100 0000: the last 1 bit is at index 1, so bit 0 is data
    let data = [0xc0];
    let mut b = BitReader::new(&data);
    assert!(b.more_rbsp_data());
    b.skip(1);
    assert!(!b.more_rbsp_data());
}

// ---------------------------------------------------------------------------
// H.264 picture setup (LP64 layout)
// ---------------------------------------------------------------------------

#[test]
fn h264_pic_setup_layout() {
    let mut s = PicSetup::default();
    s.stream_len = 0x1122_3344;
    s.slice_count = 0x5566_7788;
    s.pic_width_in_mbs = 120;
    s.frame_height_in_mbs = 68;
    s.tile_format = 1;
    s.gob_height = 0;
    s.entropy_coding_mode_flag = 1;
    s.pitch_luma = 1920;
    s.mbaff_frame_flag = 1;
    s.direct_8x8_inference_flag = 1;
    s.log2_max_frame_num_minus4 = 12;
    s.chroma_format_idc = 1;
    s.pic_order_cnt_type = 0;
    s.pic_init_qp_minus26 = -8;
    s.chroma_qp_index_offset = -12;
    s.second_chroma_qp_index_offset = 12;
    s.weighted_bipred_idc = 2;
    s.curr_pic_idx = 16;
    s.curr_col_idx = 5;
    s.frame_num = 0xabcd;
    s.output_memory_layout = 1;
    s.curr_field_order_cnt = [-7, 9];
    s.dpb[3] = DpbEntry {
        index: 17,
        col_idx: 3,
        state: 3,
        is_long_term: 1,
        not_existing: 1,
        is_field: 1,
        top_field_marking: 2,
        bottom_field_marking: 1,
        output_memory_layout: 1,
        field_order_cnt: [11, 22],
        frame_idx: -5,
    };
    s.weight_scale[0][0][0] = 0xaa;
    s.weight_scale8x8[1][7][7] = 0xbb;
    s.lossless_ipred8x8_filter_enable = 1;
    s.qpprime_y_zero_transform_bypass_flag = 1;
    let b = s.to_bytes();
    assert_eq!(b.len(), 764);

    assert_eq!(get_bits(&b, 72 * 8, 32), Some(0x1122_3344));
    assert_eq!(get_bits(&b, 76 * 8, 32), Some(0x5566_7788));
    assert_eq!(get_bits(&b, 100 * 8, 32), Some(120));
    assert_eq!(get_bits(&b, 104 * 8, 32), Some(68));
    assert_eq!(get_bits(&b, 108 * 8, 2), Some(1)); // tileFormat
    assert_eq!(get_bits(&b, 108 * 8 + 2, 3), Some(0)); // gob_height
    assert_eq!(get_bits(&b, 112 * 8, 32), Some(1)); // entropy
    assert_eq!(get_bits(&b, 140 * 8, 32), Some(1920));
    // byte 176 flag cluster
    assert_eq!(get_bits(&b, 176 * 8, 1), Some(1)); // MbaffFrameFlag
    assert_eq!(get_bits(&b, 176 * 8 + 1, 1), Some(1)); // direct_8x8
    // byte 177
    assert_eq!(get_bits(&b, 177 * 8, 4), Some(12));
    assert_eq!(get_bits(&b, 177 * 8 + 4, 2), Some(1)); // chroma_format_idc
    assert_eq!(get_bits(&b, 177 * 8 + 6, 2), Some(0)); // pic_order_cnt_type
    // signed 6/5 bit fields
    assert_eq!(sign_extend(get_bits(&b, 178 * 8, 6).unwrap(), 6), -8);
    assert_eq!(sign_extend(get_bits(&b, 178 * 8 + 6, 5).unwrap(), 5), -12);
    assert_eq!(sign_extend(get_bits(&b, 179 * 8 + 3, 5).unwrap(), 5), 12);
    // byte 180..183
    assert_eq!(get_bits(&b, 180 * 8, 2), Some(2)); // weighted_bipred_idc
    assert_eq!(get_bits(&b, 180 * 8 + 2, 7), Some(16)); // CurrPicIdx
    assert_eq!(get_bits(&b, 180 * 8 + 9, 5), Some(5)); // CurrColIdx
    assert_eq!(get_bits(&b, 180 * 8 + 14, 16), Some(0xabcd)); // frame_num
    assert_eq!(get_bits(&b, 183 * 8 + 7, 1), Some(1)); // output_memory_layout
    assert_eq!(get_bits(&b, 184 * 8, 32), Some((-7i32) as u32));
    assert_eq!(get_bits(&b, 188 * 8, 32), Some(9));
    // dpb[3] starts at 192 + 3*16
    let d = 192 + 3 * 16;
    assert_eq!(get_bits(&b, d * 8, 7), Some(17));
    assert_eq!(get_bits(&b, d * 8 + 7, 5), Some(3));
    assert_eq!(get_bits(&b, d * 8 + 12, 2), Some(3));
    assert_eq!(get_bits(&b, d * 8 + 14, 1), Some(1));
    assert_eq!(get_bits(&b, d * 8 + 15, 1), Some(1));
    assert_eq!(get_bits(&b, d * 8 + 16, 1), Some(1));
    assert_eq!(get_bits(&b, d * 8 + 17, 4), Some(2));
    assert_eq!(get_bits(&b, d * 8 + 21, 4), Some(1));
    assert_eq!(get_bits(&b, d * 8 + 25, 1), Some(1));
    assert_eq!(get_bits(&b, (d + 4) * 8, 32), Some(11));
    assert_eq!(get_bits(&b, (d + 8) * 8, 32), Some(22));
    assert_eq!(get_bits(&b, (d + 12) * 8, 32), Some((-5i32) as u32));
    assert_eq!(b[448], 0xaa);
    assert_eq!(b[544 + 64 + 63], 0xbb);
    assert_eq!(get_bits(&b, 720 * 8, 1), Some(1));
    assert_eq!(get_bits(&b, 720 * 8 + 1, 1), Some(1));
}

#[test]
fn h264_layout_matches_c() {
    // 176x144, 11x9 MBs, as in base_ip.h264
    let mut sps = h264::Sps::default();
    sps.pic_width_in_mbs = 11;
    sps.frame_height_in_mbs = 9;
    let l = layout_for(&sps);
    assert_eq!(l.width, 176);
    assert_eq!(l.height, 144);
    assert_eq!(l.pitch, 192);
    assert_eq!(l.aligned_height, 160);
    assert_eq!(l.luma_bytes, 30720);
    assert_eq!(l.surface_bytes, 46080);
    assert_eq!(l.coloc_frame_bytes, 7168);
    assert_eq!(l.coloc_bytes, 121856);
    assert_eq!(l.mbhist_bytes, 1280);
    assert_eq!(l.history_bytes, 10240);
}

// ---------------------------------------------------------------------------
// block-linear tiling
// ---------------------------------------------------------------------------

#[test]
fn tile_detile_roundtrip_and_crop() {
    let pitch = 256u32;
    let rows = 64u32;
    let mut src = vec![0u8; (pitch * rows) as usize];
    for y in 0..rows {
        for x in 0..pitch {
            src[(y * pitch + x) as usize] = (x ^ y) as u8;
        }
    }
    let mut bl = vec![0u8; (pitch * rows) as usize];
    tile::tile(&src, pitch, &mut bl, pitch, pitch, rows);
    let mut back = vec![0u8; (pitch * rows) as usize];
    tile::detile(&bl, pitch, &mut back, pitch, pitch, rows);
    assert_eq!(src, back);
    // detile_crop of the whole plane equals detile
    let mut crop = vec![0u8; (pitch * rows) as usize];
    tile::detile_crop(&bl, pitch, &mut crop, pitch, 0, 0, pitch, rows).unwrap();
    assert_eq!(src, crop);
    // an unaligned destination pitch is refused like the C code
    assert!(tile::detile_crop(&bl, pitch, &mut crop, pitch, 8, 0, pitch, rows).is_err());
    assert!(tile::detile_crop(&bl, 250, &mut crop, pitch, 0, 0, pitch, rows).is_err());
    assert!(tile::detile_crop(&bl, pitch, &mut crop, pitch - 16, 0, 0, pitch, rows).is_err());
}

// ---------------------------------------------------------------------------
// HEVC picture setup (LP64 layout)
// ---------------------------------------------------------------------------

#[test]
fn hevc_pic_setup_layout() {
    let mut s = hevc::PicSetup::default();
    s.stream_len = 0xdead_beef;
    s.tileformat = 1;
    s.gob_height = 0;
    s.sw_start_code_e = 1;
    s.disp_output_mode = 1;
    s.framestride = [1920, 1920];
    s.col_mv_buffer_size = 1234;
    s.hevc_sao_buffer_offset = 56;
    s.hevc_bsd_ctrl_offset = 789;
    s.pic_width_in_luma_samples = 1920;
    s.pic_height_in_luma_samples = 1080;
    s.chroma_format_idc = 1;
    s.bit_depth_luma = 10;
    s.bit_depth_chroma = 10;
    s.log2_min_luma_coding_block_size = 3;
    s.log2_max_luma_coding_block_size = 6;
    s.num_ref_frames = 3;
    s.longtermflag = 0x8001;
    s.initreflistidxl0[0] = 4;
    s.ref_diff_pic_order_cnts[1] = -128;
    s.idr_picture_flag = 1;
    s.curr_pic_idx = 15;
    s.pattern_id = 2;
    s.sw_hdr_skip_length = 17;
    s.num_short_term_ref_pic_sets = 5;
    let b = s.to_bytes();
    assert_eq!(b.len(), 276);
    assert_eq!(get_bits(&b, 48 * 8, 32), Some(0xdead_beef));
    assert_eq!(get_bits(&b, 64 * 8, 2), Some(1)); // tileformat
    assert_eq!(b[65], 1); // sw_start_code_e
    assert_eq!(b[66], 1); // disp_output_mode
    assert_eq!(get_bits(&b, 68 * 8, 32), Some(1920));
    assert_eq!(get_bits(&b, 72 * 8, 32), Some(1920));
    assert_eq!(get_bits(&b, 88 * 8, 16), Some(1920));
    assert_eq!(get_bits(&b, 90 * 8, 16), Some(1080));
    assert_eq!(get_bits(&b, 92 * 8, 4), Some(1));
    assert_eq!(get_bits(&b, 92 * 8 + 4, 4), Some(10));
    assert_eq!(get_bits(&b, 93 * 8, 4), Some(10));
    assert_eq!(get_bits(&b, 93 * 8 + 4, 4), Some(3));
    assert_eq!(b[112], 3);
    assert_eq!(get_bits(&b, 114 * 8, 16), Some(0x8001));
    assert_eq!(b[116], 4);
    assert_eq!(b[148 + 2], 0x80); // -128 as i16
    assert_eq!(b[180], 1);
    assert_eq!(b[182], 15);
    assert_eq!(b[183], 2);
    assert_eq!(get_bits(&b, 184 * 8, 16), Some(17));
    assert_eq!(get_bits(&b, 212 * 8 + 5, 7), Some(5));
}

#[test]
fn hevc_layout_matches_c() {
    let mut sps = hevc::Sps::default();
    sps.width = 176;
    sps.height = 144;
    sps.bit_depth_luma = 8;
    let l = hevc::layout_for(&sps);
    assert_eq!(l.pitch, 192);
    assert_eq!(l.aligned_height, 192);
    assert_eq!(l.luma_bytes, 36864);
    assert_eq!(l.surface_bytes, 55296);
    assert_eq!(l.coloc_frame_bytes, 2304);
    assert_eq!(l.coloc_bytes, 39168);
    assert_eq!(l.sao_offset, 92160);
    assert_eq!(l.bsd_offset, 829440);
    assert_eq!(l.filter_bytes, 840960);
}

#[test]
fn hevc_scaling_and_tile_tables() {
    let sc = hevc::Scaling::default();
    let mut table = [0u8; hevc::SCALING_BYTES];
    hevc::write_scaling(&sc, &mut table);
    assert_eq!(&table[0..6], &[16u8; 6]);
    assert_eq!(table[6], 16);
    assert_eq!(table[7], 16);
    assert_eq!(table[16], 16);
    // default intra 8x8 raster [7][7] = 115 at 112 + 63
    assert_eq!(table[112 + 63], 115);
    // default inter 8x8 raster [7][7] = 91 at 112 + 3*64 + 63
    assert_eq!(table[112 + 3 * 64 + 63], 91);
    assert_eq!(table[880 + 63], 115); // list32x32[0] = intra
    assert_eq!(table[944 + 63], 91); // list32x32[3] = inter

    let mut sps = hevc::Sps::default();
    sps.ctb_width = 11;
    sps.ctb_height = 9;
    sps.log2_max_cb = 6;
    let mut pps = hevc::Pps::default();
    pps.tiles_enabled_flag = 1;
    pps.num_tile_columns = 3;
    pps.num_tile_rows = 2;
    pps.uniform_spacing_flag = 1;
    hevc::pps_tiles(&mut pps, &sps);
    // ((i+1)*11)/3 - (i*11)/3
    assert_eq!(pps.column_width[..3], [3, 4, 4]);
    assert_eq!(pps.row_height[..2], [4, 5]);
    let mut t = [0u8; hevc::TILES_BYTES];
    hevc::write_tiles(&pps, &sps, &mut t);
    // entry (r*cols+c) x 2 u16 at 0
    assert_eq!(get_bits(&t, 0, 16), Some(3));
    assert_eq!(get_bits(&t, 16, 16), Some(4)); // (0,1) row_height[0]
    assert_eq!(get_bits(&t, 32, 16), Some(4)); // (0,2) column_width[1]
    // boundary table at 0x700, in 16-sample units: sum*1 (shift = 6-4 = 2)
    assert_eq!(get_bits(&t, 0x380 * 16, 16), Some(3 << 2));
    assert_eq!(get_bits(&t, 0x381 * 16, 16), Some(7 << 2));
    assert_eq!(get_bits(&t, 0x382 * 16, 16), Some(11 << 2));
}

// ---------------------------------------------------------------------------
// NVENC
// ---------------------------------------------------------------------------

#[test]
fn nvenc_setup_layout_is_lp64() {
    let cfg = nvenc::Config {
        width: 320,
        height: 240,
        qp: 26,
        fps: 30,
        ipcm: 0,
        block_height: 0,
    };
    let l = nvenc::layout_init(&cfg).unwrap();
    let s = nvenc::setup_init(&cfg, &l, 1).unwrap();
    assert_eq!(s.pic_control.slice_control_offset, 512);
    assert_eq!(s.pic_control.me_control_offset, 640);
    assert_eq!(s.pic_control.md_control_offset, 832);
    assert_eq!(s.pic_control.q_control_offset, 960);
    assert_eq!(s.pic_control.wp_control_offset, 1152);
    let b = s.to_bytes();
    assert_eq!(b.len(), nvenc::SETUP_BYTES);
    assert_eq!(b.len(), 1604);
    assert_eq!(get_bits(&b, 0, 32), Some(nvenc::MAGIC));
    // input surface: width-1/height-1, pitch, chroma offset, tiled = 0
    assert_eq!(get_bits(&b, 36 * 8, 16), Some(319));
    assert_eq!(get_bits(&b, 38 * 8, 16), Some(239));
    assert_eq!(get_bits(&b, 40 * 8, 16), Some(320));
    assert_eq!(get_bits(&b, 44 * 8, 16), Some(0)); // sfc_trans_mode
    assert_eq!(get_bits(&b, 56 * 8, 32), Some(l.luma_bytes >> 8));
    assert_eq!(get_bits(&b, (36 + 28) * 8, 7), Some(0)); // block_height
    assert_eq!(get_bits(&b, (36 + 28) * 8 + 7, 1), Some(0)); // tiled_16x16 = 0
    assert_eq!(get_bits(&b, (4 + 28) * 8 + 7, 1), Some(1)); // refpic tiled
    // sps/pps data
    assert_eq!(get_bits(&b, 100 * 8, 8), Some(66));
    assert_eq!(get_bits(&b, 101 * 8, 8), Some(52));
    assert_eq!(get_bits(&b, 102 * 8, 2), Some(1));
    assert_eq!(get_bits(&b, 102 * 8 + 2, 2), Some(2));
    assert_eq!(get_bits(&b, 103 * 8 + 4, 1), Some(1)); // frame_mbs_only
    assert_eq!(sign_extend(get_bits(&b, 106 * 8 + 5, 6).unwrap(), 6), 0);
    assert_eq!(get_bits(&b, 108 * 8 + 6, 1), Some(1)); // deblocking present
    // rate control
    assert_eq!(b[113], 26);
    assert_eq!(get_bits(&b, 124 * 8, 32), Some(256));
    assert_eq!(get_bits(&b, 136 * 8, 32), Some(30));
    assert_eq!(get_bits(&b, 160 * 8, 32), Some(1));
    assert_eq!(b[197], 51);
    // pic control
    assert_eq!(&b[200..208], &[0xffu8; 8]);
    assert_eq!(&b[208..216], &[0xffu8; 8]);
    assert_eq!(b[384], 1); // idr_pic_id = picture & 1
    assert_eq!(get_bits(&b, 424 * 8 + 2, 2), Some(3)); // pic_type IDR
    assert_eq!(get_bits(&b, 424 * 8 + 4, 1), Some(1)); // ref_pic_flag
    assert_eq!(get_bits(&b, 424 * 8 + 5, 1), Some(1)); // slice_mode
    assert_eq!(get_bits(&b, 430 * 8, 3), Some(3)); // codec H.264
    assert_eq!(get_bits(&b, 430 * 8 + 3, 1), Some(1)); // 4-byte start codes
    assert_eq!(get_bits(&b, 436 * 8, 32), Some(128));
    assert_eq!(get_bits(&b, 440 * 8, 32), Some(256));
    assert_eq!(get_bits(&b, 464 * 8, 32), Some(512)); // aq_stat_offset
    assert_eq!(get_bits(&b, 472 * 8, 32), Some(768)); // stats_fifo_offset
    assert_eq!(b[451], 1); // strips_in_frame
    assert_eq!(get_bits(&b, 454 * 8, 16), Some(15)); // padded_height/16
    // slice control at 512
    assert_eq!(get_bits(&b, 512 * 8, 19), Some(20 * 15));
    assert_eq!(get_bits(&b, 512 * 8 + 19, 8), Some(26)); // qp_avr
    assert_eq!(b[521], 26);
    assert_eq!(get_bits(&b, 522 * 8, 8), Some(26));
    assert_eq!(get_bits(&b, 522 * 8 + 8, 1), Some(1)); // force_intra
    assert_eq!(get_bits(&b, 522 * 8 + 9, 2), Some(1)); // disable_deblocking
    // me/md
    assert_eq!(get_bits(&b, 794 * 8, 3), Some(0));
    assert_eq!(get_bits(&b, 794 * 8 + 3, 3), Some(1));
    assert_eq!(get_bits(&b, 794 * 8 + 6, 3), Some(2));
    assert_eq!(get_bits(&b, 795 * 8 + 1, 3), Some(3));
    assert_eq!(get_bits(&b, 795 * 8 + 4, 3), Some(4));
    assert_eq!(get_bits(&b, 836 * 8, 9), Some(0x1ff));
    assert_eq!(get_bits(&b, 838 * 8 + 2, 4), Some(0xf));
    assert_eq!(get_bits(&b, 838 * 8 + 6, 4), Some(0xf));
    assert_eq!(get_bits(&b, 886 * 8 + 2, 1), Some(1));
    assert_eq!(get_bits(&b, 886 * 8 + 3, 2), Some(3));
    assert_eq!(get_bits(&b, 887 * 8 + 2, 3), Some(5));
    assert_eq!(get_bits(&b, 508 * 8, 32), Some(0xffff_ffff));
}

#[test]
fn nvenc_layout_and_limits() {
    let ok = nvenc::Config {
        width: 320,
        height: 240,
        qp: 26,
        fps: 30,
        ipcm: 0,
        block_height: 0,
    };
    let l = nvenc::layout_init(&ok).unwrap();
    assert_eq!(l.padded_width, 320);
    assert_eq!(l.padded_height, 240);
    assert_eq!(l.pitch, 320);
    assert_eq!(l.luma_bytes, 76800);
    assert_eq!(l.surface_bytes, 115200);
    assert_eq!(l.bitstream_bytes, 237568);
    assert_eq!(l.history_bytes, 8192);
    assert_eq!(l.coloc_bytes, 20480);
    // every bound from nvenc_h264_layout_init
    let base = ok;
    for bad in [
        nvenc::Config { width: 8, ..base },
        nvenc::Config {
            width: 4098,
            ..base
        },
        nvenc::Config { width: 321, ..base },
        nvenc::Config { qp: 52, ..base },
        nvenc::Config { fps: 0, ..base },
        nvenc::Config { fps: 61, ..base },
        nvenc::Config { ipcm: 2, ..base },
        nvenc::Config {
            block_height: 6,
            ..base
        },
    ] {
        assert_eq!(nvenc::layout_init(&bad), Err(Error::Param), "{bad:?}");
    }
    // Level 5.2: 4096x4096 at 60 fps is refused (mbs * fps > 2073600)
    assert_eq!(
        nvenc::layout_init(&nvenc::Config {
            width: 4096,
            height: 4096,
            qp: 26,
            fps: 60,
            ipcm: 0,
            block_height: 0
        }),
        Err(Error::Param)
    );
    // setup_init re-derives the layout and refuses a stale one
    let mut stale = l;
    stale.pitch += 64;
    assert_eq!(nvenc::setup_init(&ok, &stale, 0), Err(Error::Param));
}

#[test]
fn nvenc_pack_replicates_edges() {
    let cfg = nvenc::Config {
        width: 320,
        height: 240,
        qp: 26,
        fps: 30,
        ipcm: 0,
        block_height: 0,
    };
    let l = nvenc::layout_init(&cfg).unwrap();
    let mut raw = vec![0u8; (l.width * l.height * 3 / 2) as usize];
    // fill luma with x so the padding columns are easy to check
    for y in 0..l.height {
        for x in 0..l.width {
            raw[(y * l.width + x) as usize] = (x & 0xff) as u8;
        }
    }
    for i in 0..(l.width * l.height / 2) {
        raw[(l.width * l.height) as usize + i as usize] = 0x77;
    }
    let mut out = vec![0u8; l.surface_bytes as usize];
    nvenc::pack(&l, &raw, &mut out).unwrap();
    // padded width equals width here, so check the last row of the last GOB
    // block and a chroma row instead
    let at = nvenc::bl_offset(319, 239, &l);
    assert_eq!(out[at], (319 & 0xff) as u8);
    let c = l.luma_bytes as usize + nvenc::bl_offset(318, 119, &l);
    assert_eq!(out[c], 0x77);
    // wrong raw size is refused
    assert_eq!(
        nvenc::pack(&l, &raw[..raw.len() - 1], &mut out),
        Err(Error::Param)
    );
}

#[test]
fn nvenc_headers_and_result_edges() {
    let cfg = nvenc::Config {
        width: 320,
        height: 240,
        qp: 26,
        fps: 30,
        ipcm: 0,
        block_height: 0,
    };
    let mut buf = [0u8; 128];
    let n = nvenc::headers(&cfg, &mut buf);
    assert!(n > 0);
    // 4-byte start code + SPS 0x67, then PPS 0x68
    assert_eq!(&buf[..5], &[0, 0, 0, 1, 0x67]);
    let pps_at = buf
        .windows(5)
        .position(|w| w == [0, 0, 0, 1, 0x68])
        .unwrap();
    assert!(pps_at > 4);
    // a too-small output yields 0, like the C code
    let mut tiny = [0u8; 4];
    assert_eq!(nvenc::headers(&cfg, &mut tiny), 0);

    // status: zeroed block is rejected (no picture index, no bits)
    let status = [0u8; 4096];
    assert_eq!(nvenc::result(&status, 0, &[0u8; 64]), Err(Error::Param));
    // a 3-byte start code is accepted as well as a 4-byte one
    let mut st = [0u8; 4096];
    st[0..4].copy_from_slice(&7u32.to_le_bytes());
    st[8..12].copy_from_slice(&(8u32 * 8).to_le_bytes());
    st[16..18].copy_from_slice(&3u16.to_le_bytes());
    st[18..20].copy_from_slice(&1u16.to_le_bytes());
    st[128..132].copy_from_slice(&0u32.to_le_bytes());
    st[132..136].copy_from_slice(&8u32.to_le_bytes());
    let bs3 = [0u8, 0, 1, 0x65, 1, 2, 3, 4];
    assert_eq!(nvenc::result(&st, 7, &bs3), Ok((0, 8)));
    let mut bs4 = [0u8; 9];
    bs4[..4].copy_from_slice(&[0, 0, 0, 1]);
    bs4[4] = 0x65;
    st[132..136].copy_from_slice(&9u32.to_le_bytes());
    st[8..12].copy_from_slice(&(9u32 * 8).to_le_bytes());
    assert_eq!(nvenc::result(&st, 7, &bs4), Ok((0, 9)));
}

#[test]
fn nvenc_push_requires_fence_and_alignment() {
    let cfg = nvenc::Config {
        width: 320,
        height: 240,
        qp: 26,
        fps: 30,
        ipcm: 0,
        block_height: 0,
    };
    let l = nvenc::layout_init(&cfg).unwrap();
    let mut a = nvenc::Addresses::default();
    a.setup = 0x1000;
    a.status = 0x2000;
    a.bitstream = 0x3000;
    a.input = 0x4000;
    a.recon = 0x5000;
    a.history = 0x6000;
    a.coloc = 0x7000;
    a.scratch = 0x8000;
    a.mepred = 0x9000;
    a.subchannel = 3;
    let mut out = [0u32; 128];
    assert_eq!(
        nvenc::push(&a, &l, 0, 0, nvenc::PushSkip(0), &mut out),
        Err(Error::Param)
    );
    a.status = 0x2004; // unaligned
    assert_eq!(
        nvenc::push(&a, &l, 0, 1, nvenc::PushSkip(0), &mut out),
        Err(Error::Param)
    );
    a.status = 0x2000;
    let n = nvenc::push(&a, &l, 0, 1, nvenc::PushSkip(0), &mut out).unwrap();
    assert_eq!(n, 52);
    // the first method is SET_OBJECT(class): header 0x20016000, value 0xc9b7
    assert_eq!(out[0], 0x2001_6000);
    assert_eq!(out[1], nvenc::CLASS);
}

// ---------------------------------------------------------------------------
// video engine constants (NVGspVideo.hpp / NVGspChannel.hpp)
// ---------------------------------------------------------------------------

#[test]
fn engine_table_and_handles() {
    assert_eq!(engine::VIDEO_ENGINES.len(), 3);
    let nvdec = engine::video_engine(0).unwrap();
    assert_eq!(nvdec.name, "nvdec0");
    assert_eq!(nvdec.engine_type, 0x13);
    assert_eq!(nvdec.obj_class, 0xc9b0);
    assert_eq!(nvdec.eng_desc, 0x8f99_e100);
    assert_eq!(nvdec.chid, 5);
    assert_eq!(engine::video_channel_handle(nvdec), 0xc0d2_006f);
    assert_eq!(engine::video_backing_handle(nvdec, 0), 0xc0d2_0043);
    assert_eq!(engine::video_backing_handle(nvdec, 1), 0xc0d2_0044);
    assert_eq!(engine::video_backing_handle(nvdec, 2), 0xc0d2_0045);
    assert_eq!(engine::video_object_handle(nvdec), 0xc0d2_00b0);
    assert_eq!(engine::video_channel_flags(nvdec), 0x0020_0500);
    assert_eq!(
        engine::video_channel_flags(engine::video_engine(1).unwrap()),
        0x0020_0600
    );
    assert_eq!(
        engine::video_channel_flags(engine::video_engine(2).unwrap()),
        0x0020_0700
    );
    // chid 8 spills into USERD_INDEX_PAGE_VALUE (0.149.0 note)
    assert_eq!(engine::video_channel_flags(&engine::KERNEL_CE), 0x0020_1000);
    assert!(engine::video_engine(3).is_none());
}

#[test]
fn chunk_and_context_geometry() {
    assert_eq!(engine::video_ctx_offset(0), 0x10_0000);
    assert_eq!(engine::video_ctx_offset(0x10_0000), 0x10_0000);
    assert_eq!(engine::video_ctx_offset(0x10_0001), 0x20_0000);
    assert_eq!(engine::video_chunk_bytes(0), 0x20_0000);
    assert_eq!(engine::video_chunk_bytes(0x10_0000), 0x20_0000);
    assert_eq!(engine::video_chunk_bytes(0x11_0000), 0x40_0000);
    assert_eq!(engine::VIDEO_GPFIFO_OFF, 0);
    assert_eq!(engine::VIDEO_SEM_OFF, 0x1000);
    assert_eq!(engine::VIDEO_PB_OFF, 0x10000);
    assert_eq!(engine::VIDEO_PB_BYTES, 0x10000);
}

#[test]
fn falcon_info_and_promote_payloads() {
    // GET_CONSTRUCTED_FALCON_INFO reply: u32 count then 20-byte entries
    let mut p = vec![0u8; 4 + 3 * 20];
    p[0..4].copy_from_slice(&3u32.to_le_bytes());
    for (i, (desc, size)) in [
        (0x8f99_e100u32, 0x1234u32),
        (0xe97b_6c00, 0x2000),
        (0xdd77_ab00, 0x3000),
    ]
    .iter()
    .enumerate()
    {
        p[4 + i * 20..8 + i * 20].copy_from_slice(&desc.to_le_bytes());
        p[12 + i * 20..16 + i * 20].copy_from_slice(&size.to_le_bytes());
    }
    assert_eq!(engine::falcon_ctx_bytes(&p, 0x8f99_e100), Some(0x1234));
    assert_eq!(engine::falcon_ctx_bytes(&p, 0xe97b_6c00), Some(0x2000));
    assert_eq!(engine::falcon_ctx_bytes(&p, 0xdead_beef), None);
    assert_eq!(engine::falcon_ctx_bytes(&p[..4], 0x8f99_e100), None);
    // a count above the 0x40 limit is refused
    let mut bad = p.clone();
    bad[0..4].copy_from_slice(&0x41u32.to_le_bytes());
    assert_eq!(engine::falcon_ctx_bytes(&bad, 0x8f99_e100), None);

    let phys = 0x1234_5000u64;
    let va = 0x2b00_0000u64;
    let size = 0x2000u64;
    for (variant, mapped, top) in [
        (engine::PromoteVariant::RmExternal, false, true),
        (engine::PromoteVariant::GrStyle, true, false),
        (engine::PromoteVariant::Full, true, true),
    ] {
        let mut out = [0u8; 560];
        assert!(engine::build_falcon_promote(
            0x13,
            0xc0d0_0001,
            5,
            0xc0d2_006f,
            phys,
            va,
            size,
            &mut out,
            variant
        ));
        assert_eq!(get_bits(&out, 0, 32), Some(0x13));
        if top {
            assert_eq!(get_bits(&out, 32, 32), Some(0xc0d0_0001));
            assert_eq!(get_bits(&out, 64, 32), Some(5));
        } else {
            assert_eq!(out[4..9], [0u8; 5]);
            assert_eq!(get_bits(&out, 64, 32), Some(0));
        }
        assert_eq!(get_bits(&out, 96, 32), Some(0xc0d0_0001)); // hChanClient
        assert_eq!(get_bits(&out, 128, 32), Some(0xc0d2_006f)); // hObject
        if variant == engine::PromoteVariant::Full {
            assert_eq!(get_bits(&out, 192, 32), Some(va as u32));
        } else {
            assert_eq!(out[24..32], [0u8; 8]);
        }
        assert_eq!(get_bits(&out, 320, 32), Some(1)); // entryCount
        assert_eq!(get_bits(&out, 384, 32), Some(phys as u32));
        assert_eq!(get_bits(&out, 384 + 32, 32), Some((phys >> 32) as u32));
        let entry_va = if mapped { va } else { 0 };
        assert_eq!(get_bits(&out, 448, 32), Some(entry_va as u32));
        assert_eq!(get_bits(&out, 512, 32), Some(size as u32));
        assert_eq!(get_bits(&out, 576, 32), Some(4)); // VIDMEM | GPU_CACHEABLE_NO
        assert_eq!(out[48 + 28], 0); // bufferId 0
        assert_eq!(out[48 + 30], 1); // bInitialize
        assert_eq!(out[48 + 31], if mapped { 0 } else { 1 }); // bNonmapped
    }
    // alignment / size / variant guards
    let mut out = [0u8; 560];
    assert!(!engine::build_falcon_promote(
        0x13,
        1,
        5,
        2,
        phys + 1,
        va,
        size,
        &mut out,
        engine::PromoteVariant::Full
    ));
    assert!(!engine::build_falcon_promote(
        0x13,
        1,
        5,
        2,
        phys,
        va,
        0,
        &mut out,
        engine::PromoteVariant::Full
    ));

    // second promote binds only the VA
    assert!(engine::build_falcon_promote_va(
        0x13,
        0xc0d0_0001,
        0xc0d2_006f,
        va,
        &mut out
    ));
    assert_eq!(get_bits(&out, 0, 32), Some(0x13));
    assert_eq!(get_bits(&out, 96, 32), Some(0xc0d0_0001));
    assert_eq!(get_bits(&out, 128, 32), Some(0xc0d2_006f));
    assert_eq!(get_bits(&out, 320, 32), Some(1));
    assert_eq!(get_bits(&out, 448, 32), Some(va as u32));
    assert_eq!(get_bits(&out, 384, 32), Some(0)); // no physical entry
}

#[test]
fn object_params_and_semaphore_release() {
    assert_eq!(
        engine::build_video_object_params(0),
        [12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    let p = engine::build_video_object_params(0x1122_3344);
    assert_eq!(&p[0..4], &12u32.to_le_bytes());
    assert_eq!(&p[4..8], &[0, 0, 0, 0]);
    assert_eq!(&p[8..12], &0x1122_3344u32.to_le_bytes());

    let mut out = [0u32; 8];
    let n = engine::build_video_sem_release(4, 0xc9b0, 0x2b00_1000, 7, &mut out);
    assert_eq!(n, 8);
    // SET_OBJECT: 1<<29 | count 1<<16 | subch 4<<13 | mthd 0>>2
    assert_eq!(out[0], 0x2001_8000);
    assert_eq!(out[1], 0xc9b0);
    // SEMAPHORE_A/B/C at 0x240
    assert_eq!(out[2], 0x2003_8090); // SEMAPHORE_A/B/C, count 3
    assert_eq!(out[3], 0);
    assert_eq!(out[4], 0x2b00_1000);
    assert_eq!(out[5], 7);
    assert_eq!(out[6], 0x2001_80c1); // SEMAPHORE_D 0x304
    assert_eq!(out[7], 0);
    // guards
    assert_eq!(engine::build_video_sem_release(8, 0, 0, 0, &mut out), 0);
    assert_eq!(engine::build_video_sem_release(0, 0, 2, 0, &mut out), 0);
    assert_eq!(
        engine::build_video_sem_release(0, 0, 0, 0, &mut out[..4]),
        0
    );
    assert_eq!(engine::pb_inc(0, 0x0, 1), 0x2001_0000);
    assert_eq!(engine::pb_inc(4, 0x300, 1), 0x2001_80c0);
}

#[test]
fn channel_alloc_params_abi() {
    let p = engine::build_channel_alloc_params(
        engine::H_VASPACE,
        0xc0d2_0043,
        0x2000_0001_0000,
        engine::VIDEO_GPFIFO_ENTRIES,
        engine::ENGINE_TYPE_NVDEC0,
    )
    .unwrap();
    let b = p.to_bytes();
    assert_eq!(b.len(), 368);
    assert_eq!(get_bits(&b, 8 * 8, 32), Some(0x0001_0000)); // gpFifoOffset low
    assert_eq!(get_bits(&b, 12 * 8, 32), Some(0x0000_2000)); // gpFifoOffset high
    assert_eq!(get_bits(&b, 16 * 8, 32), Some(512));
    assert_eq!(get_bits(&b, 28 * 8, 32), Some(engine::H_VASPACE));
    assert_eq!(get_bits(&b, 32 * 8, 32), Some(0xc0d2_0043));
    assert_eq!(get_bits(&b, 64 * 8, 32), Some(0));
    assert_eq!(get_bits(&b, 128 * 8, 32), Some(engine::ENGINE_TYPE_NVDEC0));
    // every accepted engine type and the rejections
    for t in [1u32, 9, 0, 0x13, 0x1b, 0x33] {
        assert!(engine::build_channel_alloc_params(engine::H_VASPACE, 0, 0x1000, 512, t).is_some());
    }
    assert!(engine::build_channel_alloc_params(engine::H_VASPACE, 0, 0x1000, 512, 2).is_none());
    assert!(engine::build_channel_alloc_params(0, 0, 0x1000, 512, 1).is_none());
    assert!(engine::build_channel_alloc_params(engine::H_VASPACE, 0, 0, 255, 1).is_none());
    assert!(engine::build_channel_alloc_params(engine::H_VASPACE, 0, 0, 257, 1).is_none());
}

#[test]
fn runlist_and_chram_walk() {
    // three DEVICE_INFO2 records: (type 0x10, inst 0), (0x0e, 0), (0x33, 0).
    // Each record is 3 dwords; the last one has bit 31 clear.
    // bit 31 set means "record continues"; the last dword of a record clears it
    let mk = |ty: u32, inst: u32, runlist: u32| -> [u32; 3] {
        [
            (ty << 24) | (inst << 16) | 0x8000_0000,
            0x8000_0000,
            runlist,
        ]
    };
    let mut rows: Vec<u32> = Vec::new();
    rows.extend_from_slice(&mk(0x10, 0, 0x0020_0000));
    rows.extend_from_slice(&mk(0x0e, 0, 0x0020_0800));
    rows.extend_from_slice(&mk(0x16, 0, 0x0020_1000)); // OFA device type
    assert_eq!(engine::find_runlist(&rows, 0x10, 0), Some(0x0020_0000));
    assert_eq!(engine::find_runlist(&rows, 0x0e, 0), Some(0x0020_0800));
    assert_eq!(engine::find_runlist(&rows, 0x16, 0), Some(0x0020_1000));
    assert_eq!(engine::find_runlist(&rows, 0x13, 0), None);

    // CHCFG packs the CHRAM base and log2(channels); DBCFG the doorbell id
    let chcfg = 0x0080_0004 | 4; // base 0x00800004? masked to 0x00800000, log2 = 4
    let base = engine::chram_base(chcfg);
    assert_eq!(base, 0x0080_0000);
    assert_eq!(engine::chram_max_channels_log2(chcfg), 4);
    assert_eq!(engine::chram_entry(chcfg, 5), Some(base + 20));
    assert_eq!(engine::chram_entry(chcfg, 16), None);
    let dbcfg = 3 << 16;
    assert_eq!(engine::runlist_doorbell_id(dbcfg), 3);
    assert_eq!(engine::runlist_token(dbcfg, 5), 0x0003_0005);
    assert_eq!(engine::RUNLIST_DOORBELL, 0x90);
    assert_eq!(engine::USERD_GP_GET_PUT, 0x88);
}

#[test]
fn error_codes_match_the_c_returns() {
    assert_eq!(Error::Param.c_code(), -1);
    assert_eq!(Error::Truncated.c_code(), -1);
    assert_eq!(Error::OutOfRange.c_code(), -1);
    assert_eq!(Error::TooLarge.c_code(), -1);
    assert_eq!(Error::Unsupported.c_code(), -2);
    assert_eq!(Error::Field.c_code(), -2);
    assert_eq!(Error::Format.c_code(), -3);
    assert_eq!(Error::NoSurface.c_code(), -4);
    assert_eq!(Error::NoSpace.c_code(), -5);
    // NVDEC_HEVC_SKIP is a status, not a failure
    assert_eq!(Error::Skipped.c_code(), 1);
}

#[test]
fn dpb_frames_table() {
    let mut s = h264::Sps::default();
    s.pic_width_in_mbs = 11;
    s.frame_height_in_mbs = 9;
    s.level_idc = 11;
    s.max_num_ref_frames = 2;
    // level 1.1 without the constraint flag: 900 MBs / 99 MBs = 9
    assert_eq!(h264::dpb_frames(&s), 9);
    // with constraint_set3 and a non-high profile: 396 / 99 = 4
    s.constraint_flags = 0x10;
    assert_eq!(h264::dpb_frames(&s), 4);
    // max_num_ref_frames raises the floor
    s.max_num_ref_frames = 16;
    assert_eq!(h264::dpb_frames(&s), 16);
    // VUI restriction wins
    s.max_num_ref_frames = 1;
    s.bitstream_restriction_flag = 1;
    s.max_dec_frame_buffering = 3;
    assert_eq!(h264::dpb_frames(&s), 3);
}
