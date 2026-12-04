/* LP64 (macOS) ABI assertions for every C struct the Rust port serializes.
 *
 * The driver only ever runs on macOS, where the layout is the LP64 one that
 * `venc_h264.c` asserts under `__LP64__`. The oracle (oracle.c) is built for
 * Windows to be runnable, and MSVC's bit-field rules make the NVENC setup 12
 * bytes larger there, so this file pins the offsets the port uses by compiling
 * the *real headers* for the real target:
 *
 *   clang -target x86_64-apple-darwin -ffreestanding -std=c99 -fsyntax-only \
 *         -I nvdec -I nvenc lp64_layout.c
 *
 * A failure here means the Rust constants in
 *   src/h264/pic_setup.rs::off, src/hevc/pic_setup.rs::off,
 *   src/nvenc/h264.rs (offsets and SLICE_OFF..WP_OFF)
 * are wrong. bit-field positions cannot be named by offsetof(); they were taken
 * from `-Xclang -fdump-record-layouts` and are covered empirically by the
 * 764-byte golden comparison in tests/oracle_golden.rs.
 */
#include <stddef.h>

#include "nvdec_drv.h"
#include "nvenc_drv.h"
#include "nvenc_h264.h"

/* --- NVDEC H.264 picture setup ------------------------------------------- */
_Static_assert(sizeof(nvdec_h264_pic_s) == 764, "nvdec_h264_pic_s");
_Static_assert(sizeof(nvdec_dpb_entry_s) == 16, "nvdec_dpb_entry_s");
_Static_assert(sizeof(nvdec_status_s) == 56, "nvdec_status_s");
_Static_assert(offsetof(nvdec_h264_pic_s, stream_len) == 72, "stream_len");
_Static_assert(offsetof(nvdec_h264_pic_s, slice_count) == 76, "slice_count");
_Static_assert(offsetof(nvdec_h264_pic_s, mbhist_buffer_size) == 80, "mbhist");
_Static_assert(offsetof(nvdec_h264_pic_s, gptimer_timeout_value) == 84, "gptimer");
_Static_assert(offsetof(nvdec_h264_pic_s, log2_max_pic_order_cnt_lsb_minus4) == 88, "log2 poc");
_Static_assert(offsetof(nvdec_h264_pic_s, delta_pic_order_always_zero_flag) == 92, "delta");
_Static_assert(offsetof(nvdec_h264_pic_s, frame_mbs_only_flag) == 96, "frame_mbs_only");
_Static_assert(offsetof(nvdec_h264_pic_s, PicWidthInMbs) == 100, "width");
_Static_assert(offsetof(nvdec_h264_pic_s, FrameHeightInMbs) == 104, "height");
_Static_assert(offsetof(nvdec_h264_pic_s, entropy_coding_mode_flag) == 112, "entropy");
_Static_assert(offsetof(nvdec_h264_pic_s, pic_order_present_flag) == 116, "pic_order_present");
_Static_assert(offsetof(nvdec_h264_pic_s, num_ref_idx_l0_active_minus1) == 120, "l0");
_Static_assert(offsetof(nvdec_h264_pic_s, num_ref_idx_l1_active_minus1) == 124, "l1");
_Static_assert(offsetof(nvdec_h264_pic_s, deblocking_filter_control_present_flag) == 128, "deblock");
_Static_assert(offsetof(nvdec_h264_pic_s, redundant_pic_cnt_present_flag) == 132, "redundant");
_Static_assert(offsetof(nvdec_h264_pic_s, transform_8x8_mode_flag) == 136, "t8x8");
_Static_assert(offsetof(nvdec_h264_pic_s, pitch_luma) == 140, "pitch_luma");
_Static_assert(offsetof(nvdec_h264_pic_s, pitch_chroma) == 144, "pitch_chroma");
_Static_assert(offsetof(nvdec_h264_pic_s, luma_top_offset) == 148, "luma_top");
_Static_assert(offsetof(nvdec_h264_pic_s, luma_bot_offset) == 152, "luma_bot");
_Static_assert(offsetof(nvdec_h264_pic_s, luma_frame_offset) == 156, "luma_frame");
_Static_assert(offsetof(nvdec_h264_pic_s, chroma_top_offset) == 160, "chroma_top");
_Static_assert(offsetof(nvdec_h264_pic_s, chroma_bot_offset) == 164, "chroma_bot");
_Static_assert(offsetof(nvdec_h264_pic_s, chroma_frame_offset) == 168, "chroma_frame");
_Static_assert(offsetof(nvdec_h264_pic_s, HistBufferSize) == 172, "hist");
_Static_assert(offsetof(nvdec_h264_pic_s, CurrFieldOrderCnt) == 184, "CurrFieldOrderCnt");
_Static_assert(offsetof(nvdec_h264_pic_s, dpb) == 192, "dpb");
_Static_assert(offsetof(nvdec_h264_pic_s, WeightScale) == 448, "WeightScale");
_Static_assert(offsetof(nvdec_h264_pic_s, WeightScale8x8) == 544, "WeightScale8x8");
_Static_assert(offsetof(nvdec_h264_pic_s, displayPara) == 724, "displayPara");
_Static_assert(offsetof(nvdec_h264_pic_s, ssm) == 752, "ssm");

/* --- NVDEC HEVC picture setup -------------------------------------------- */
_Static_assert(sizeof(nvdec_hevc_pic_s) == 276, "nvdec_hevc_pic_s");
_Static_assert(offsetof(nvdec_hevc_pic_s, stream_len) == 48, "hevc stream_len");
_Static_assert(offsetof(nvdec_hevc_pic_s, gptimer_timeout_value) == 60, "hevc gptimer");
_Static_assert(offsetof(nvdec_hevc_pic_s, sw_start_code_e) == 65, "sw_start_code_e");
_Static_assert(offsetof(nvdec_hevc_pic_s, disp_output_mode) == 66, "disp_output_mode");
_Static_assert(offsetof(nvdec_hevc_pic_s, framestride) == 68, "framestride");
_Static_assert(offsetof(nvdec_hevc_pic_s, colMvBuffersize) == 76, "colMvBuffersize");
_Static_assert(offsetof(nvdec_hevc_pic_s, HevcSaoBufferOffset) == 80, "sao offset");
_Static_assert(offsetof(nvdec_hevc_pic_s, HevcBsdCtrlOffset) == 84, "bsd offset");
_Static_assert(offsetof(nvdec_hevc_pic_s, pic_width_in_luma_samples) == 88, "hevc width");
_Static_assert(offsetof(nvdec_hevc_pic_s, pic_height_in_luma_samples) == 90, "hevc height");
_Static_assert(offsetof(nvdec_hevc_pic_s, pps_cb_qp_offset) == 104, "cb qp");
_Static_assert(offsetof(nvdec_hevc_pic_s, pps_cr_qp_offset) == 105, "cr qp");
_Static_assert(offsetof(nvdec_hevc_pic_s, pps_beta_offset) == 106, "beta");
_Static_assert(offsetof(nvdec_hevc_pic_s, pps_tc_offset) == 107, "tc");
_Static_assert(offsetof(nvdec_hevc_pic_s, num_ref_frames) == 112, "num_ref_frames");
_Static_assert(offsetof(nvdec_hevc_pic_s, longtermflag) == 114, "longtermflag");
_Static_assert(offsetof(nvdec_hevc_pic_s, initreflistidxl0) == 116, "initreflistidxl0");
_Static_assert(offsetof(nvdec_hevc_pic_s, initreflistidxl1) == 132, "initreflistidxl1");
_Static_assert(offsetof(nvdec_hevc_pic_s, RefDiffPicOrderCnts) == 148, "refdiff");
_Static_assert(offsetof(nvdec_hevc_pic_s, IDR_picture_flag) == 180, "idr flag");
_Static_assert(offsetof(nvdec_hevc_pic_s, RAP_picture_flag) == 181, "rap flag");
_Static_assert(offsetof(nvdec_hevc_pic_s, curr_pic_idx) == 182, "curr_pic_idx");
_Static_assert(offsetof(nvdec_hevc_pic_s, pattern_id) == 183, "pattern_id");
_Static_assert(offsetof(nvdec_hevc_pic_s, sw_hdr_skip_length) == 184, "skip length");
_Static_assert(offsetof(nvdec_hevc_pic_s, num_bits_short_term_ref_pics_in_slice) == 216, "rps bits");
_Static_assert(offsetof(nvdec_hevc_pic_s, v1) == 220, "v1");
_Static_assert(offsetof(nvdec_hevc_pic_s, v2) == 252, "v2");
_Static_assert(offsetof(nvdec_hevc_pic_s, v3) == 256, "v3");
_Static_assert(offsetof(nvdec_hevc_pic_s, ssm) == 264, "hevc ssm");

/* --- NVENC H.264 --------------------------------------------------------- */
/* nvenc_h264.h asserts these under __LP64__ already; repeat them here so this
 * file is the single place that pins the port's constants. */
_Static_assert(sizeof(nvenc_h264_drv_pic_setup_s) == 512, "pic setup");
_Static_assert(sizeof(nvenc_h264_slice_control_s) == 128, "slice");
_Static_assert(sizeof(nvenc_h264_me_control_s) == 192, "me");
_Static_assert(sizeof(nvenc_h264_md_control_s) == 128, "md");
_Static_assert(sizeof(nvenc_h264_quant_control_s) == 192, "quant");
_Static_assert(sizeof(nvenc_pred_weight_table_s) == 452, "weights");
_Static_assert(sizeof(nvenc_pic_stat_s) == 128, "pic_stat");
_Static_assert(sizeof(nvenc_slice_stat_s) == 16, "slice_stat");
/* nvenc_h264_setup is the aggregate the driver offsets point into. */
_Static_assert(offsetof(nvenc_h264_setup, pic) == 0, "pic at 0");
_Static_assert(offsetof(nvenc_h264_setup, slice) == 512, "slice at 512");
_Static_assert(offsetof(nvenc_h264_setup, me) == 640, "me at 640");
_Static_assert(offsetof(nvenc_h264_setup, md) == 832, "md at 832");
_Static_assert(offsetof(nvenc_h264_setup, quant) == 960, "quant at 960");
_Static_assert(offsetof(nvenc_h264_setup, weights) == 1152, "weights at 1152");
_Static_assert(sizeof(nvenc_h264_setup) == 1604, "setup");
_Static_assert(sizeof(nvenc_h264_setup) <= NVENC_SETUP_BYTES, "setup fits");
_Static_assert(offsetof(nvenc_h264_drv_pic_setup_s, refpic_cfg) == 4, "refpic");
_Static_assert(offsetof(nvenc_h264_drv_pic_setup_s, input_cfg) == 36, "input");
_Static_assert(offsetof(nvenc_h264_drv_pic_setup_s, outputpic_cfg) == 68, "output");
_Static_assert(offsetof(nvenc_h264_drv_pic_setup_s, sps_data) == 100, "sps_data");
_Static_assert(offsetof(nvenc_h264_drv_pic_setup_s, pps_data) == 104, "pps_data");
_Static_assert(offsetof(nvenc_h264_drv_pic_setup_s, rate_control) == 112, "rc");
_Static_assert(offsetof(nvenc_h264_drv_pic_setup_s, pic_control) == 200, "pic_control");
_Static_assert(offsetof(nvenc_h264_drv_pic_setup_s, gpTimer_timeout_val) == 508, "gptimer");
_Static_assert(offsetof(nvenc_h264_rc_s, QP) == 1, "rc QP");
_Static_assert(offsetof(nvenc_h264_rc_s, rhopbi) == 12, "rc rhopbi");
_Static_assert(offsetof(nvenc_h264_rc_s, framerate) == 24, "rc framerate");
_Static_assert(offsetof(nvenc_h264_rc_s, gop_length) == 48, "rc gop");
_Static_assert(offsetof(nvenc_h264_rc_s, session_max_qp) == 85, "rc session max qp");
_Static_assert(offsetof(nvenc_h264_pic_control_s, l0) == 0, "pc l0");
_Static_assert(offsetof(nvenc_h264_pic_control_s, l1) == 8, "pc l1");
_Static_assert(offsetof(nvenc_h264_pic_control_s, max_byte_count_before_resid_zero) == 172, "pc max byte");
_Static_assert(offsetof(nvenc_h264_pic_control_s, idr_pic_id) == 184, "pc idr_pic_id");
_Static_assert(offsetof(nvenc_h264_pic_control_s, slice_control_offset) == 196, "pc slice off");
_Static_assert(offsetof(nvenc_h264_pic_control_s, hist_buf_size) == 212, "pc hist");
_Static_assert(offsetof(nvenc_h264_pic_control_s, bitstream_buf_size) == 216, "pc bitstream");
_Static_assert(offsetof(nvenc_h264_pic_control_s, slice_stat_offset) == 236, "pc slice_stat");
_Static_assert(offsetof(nvenc_h264_pic_control_s, mpec_stat_offset) == 240, "pc mpec");
_Static_assert(offsetof(nvenc_h264_pic_control_s, wp_control_offset) == 244, "pc wp");
_Static_assert(offsetof(nvenc_h264_pic_control_s, strips_in_frame) == 251, "pc strips");
_Static_assert(offsetof(nvenc_h264_pic_control_s, slice_encoding_row_num) == 254, "pc row num");
_Static_assert(offsetof(nvenc_h264_slice_control_s, qp_slice_min) == 9, "sl qp min");
_Static_assert(offsetof(nvenc_pic_stat_s, total_bit_count) == 8, "stat bits");
_Static_assert(offsetof(nvenc_pic_stat_s, pic_type) == 16, "stat pic_type");
_Static_assert(offsetof(nvenc_pic_stat_s, num_slices) == 18, "stat num_slices");
_Static_assert(offsetof(nvenc_slice_stat_s, slice_offset) == 0, "stat slice_offset");
_Static_assert(offsetof(nvenc_slice_stat_s, slice_size) == 4, "stat slice_size");
