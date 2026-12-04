/* Golden-vector oracle for crates/nvgsp-video.
 *
 * Builds the *real* C sources (nvdec/, nvenc/) and prints everything the Rust
 * port must reproduce: parser/DPB results per picture, the 764/276-byte picture
 * setup, the NVDEC method dwords, the NVENC setup/push/headers bytes and its
 * status decoding. The Rust integration tests compare against this output, so
 * every golden value comes from the shipped C code, never from the port.
 *
 * Usage: oracle <vectors-dir> <h264-name> <hevc-name>
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "nvdec_h264.h"
#include "nvdec_hevc.h"
#include "nvenc_h264.h"

extern unsigned nvenc_h264_push_skip; /* defined in nvenc_h264.c, not in the header */

static uint32_t fnv(const void *p, size_t n) {
    const uint8_t *b = (const uint8_t *)p;
    uint32_t h = 2166136261u;
    for (size_t i = 0; i < n; ++i) { h ^= b[i]; h *= 16777619u; }
    return h;
}

static uint8_t *load(const char *dir, const char *name, const char *ext, size_t *len) {
    char path[512];
    snprintf(path, sizeof(path), "%s/%s%s", dir, name, ext);
    FILE *f = fopen(path, "rb");
    if (!f) { fprintf(stderr, "missing %s\n", path); exit(2); }
    fseek(f, 0, SEEK_END);
    *len = (size_t)ftell(f);
    rewind(f);
    uint8_t *b = (uint8_t *)malloc(*len + 1);
    if (fread(b, 1, *len, f) != *len) exit(2);
    fclose(f);
    b[*len] = 0;
    return b;
}

/* ------------------------------------------------------------------ H.264 */

static int surf_owner[NVDEC_H264_SURFACES];
static int out_order[512], n_out_all;

static void h264_drain(nvdec_h264_dec *d) {
    for (int i = 0; i < d->n_out; ++i) out_order[n_out_all++] = surf_owner[d->out_surface[i]];
    d->n_out = 0;
}

static void h264_run(const char *dir, const char *name) {
    size_t len = 0;
    uint8_t *bs = load(dir, name, ".h264", &len);
    static nvdec_h264_dec d;
    nvdec_h264_init(&d);
    n_out_all = 0;
    for (int i = 0; i < NVDEC_H264_SURFACES; ++i) surf_owner[i] = -1;
    static uint8_t in[4 << 20];
    nvdec_h264_stream st;
    nvdec_h264_pic_s setup;
    h264_slice prev, sl;
    int have_prev = 0, pics = 0, surf = -1, max_slices = 0, mmco = 0;
    size_t pos = 0;
    h264_nal nal;
    uint32_t push[256];
    nvdec_h264_layout lay;
    int cfg_done = 0;
    for (;;) {
        const int more = h264_next_nal(bs, len, &pos, &nal);
        const int is_slice = more && (nal.type == H264_NAL_SLICE || nal.type == H264_NAL_IDR);
        int newpic = 0;
        if (is_slice) {
            if (h264_parse_slice(nal.data, nal.size, d.sps, d.pps, &sl)) {
                printf("PARSEFAIL %s slice\n", name);
                exit(3);
            }
            newpic = nvdec_h264_new_picture(&d, have_prev ? &prev : NULL, &sl);
        }
        if (have_prev && (!more || newpic || (more && !is_slice && nal.type <= H264_NAL_AUD &&
                                              nal.type >= H264_NAL_SEI))) {
            if (st.slices > (uint32_t)max_slices) max_slices = (int)st.slices;
            if (nvdec_h264_stream_end(&st, &setup)) { printf("STREAMEND FAIL\n"); exit(3); }
            nvdec_h264_layout_for(&d.sps[d.sps_id], &lay);
            nvdec_h264_addrs a;
            memset(&a, 0, sizeof(a));
            a.in_va = 0x2b00000000ull;
            a.coloc_va = 0x2b00400000ull;
            a.mbhist_va = 0x2b00800000ull;
            a.history_va = 0x2b00900000ull;
            for (int i = 0; i < NVDEC_H264_SURFACES; ++i)
                a.surface_va[i] = 0x2c00000000ull + (uint64_t)i * ((lay.surface_bytes + 0xffff) & ~0xffffu);
            a.subch = 4;
            a.obj_class = 0xc9b0;
            const uint32_t n = nvdec_h264_push(&a, &lay, d.pictures, d.pictures + 1, push, 256);
            if (!n) { printf("PUSH FAIL\n"); exit(3); }
            const nvdec_h264_frame *f = &d.fs[d.cur];
            int refs = 0;
            for (int k = 0; k < 16; ++k) refs += setup.dpb[k].state != 0;
            if (!cfg_done) {
                const h264_sps *s = &d.sps[d.sps_id];
                printf("CFG %s %dx%d mbs %dx%d level %d poc %d refs %d dpb %d reorder %d "
                       "luma %u surf %u coloc %u mbhist %u hist %u\n",
                       name, s->width, s->height, s->pic_width_in_mbs, s->frame_height_in_mbs,
                       s->level_idc, s->poc_type, s->max_num_ref_frames, d.dpb_frames, d.reorder,
                       lay.luma_bytes, lay.surface_bytes, lay.coloc_bytes, lay.mbhist_bytes,
                       lay.history_bytes);
                printf("SPSSCALE %s %08x %08x\n", name, fnv(s->scaling4, sizeof(s->scaling4)),
                       fnv(s->scaling8, sizeof(s->scaling8)));
                printf("PPSCALE %s %08x %08x\n", name, fnv(d.pps[sl.pps_id].scaling4, 96),
                       fnv(d.pps[sl.pps_id].scaling8, 384));
                cfg_done = 1;
            }
            printf("PIC %s %u surf %d poc %d %d fields %d mark %d %d fnum %d refs %d "
                   "setup %08x push %08x words %u slices %u stream %u curpic %u qp %d\n",
                   name, d.pictures, f->surface, f->poc_top, f->poc_bottom, f->fields, f->mark[0],
                   f->mark[1], f->frame_num, refs, fnv(&setup, sizeof(setup)), fnv(push, n * 4), n,
                   st.slices, setup.stream_len, setup.CurrPicIdx, setup.pic_init_qp_minus26);
            nvdec_h264_end(&d);
            h264_drain(&d);
            have_prev = 0;
            ++pics;
        }
        if (!more) break;
        if (!is_slice) {
            if (nvdec_h264_param_nal(&d, &nal)) {
                /* SEI/AUD/EOSEQ ... are ignored; SPS/PPS must parse */
                if (nal.type == H264_NAL_SPS || nal.type == H264_NAL_PPS) {
                    printf("PARAMFAIL %s type %d\n", name, nal.type);
                    exit(3);
                }
            }
            continue;
        }
        if (!have_prev) {
            const int r = nvdec_h264_begin(&d, &sl, &setup, &surf);
            if (r) { printf("BEGIN FAIL %d\n", r); exit(3); }
            surf_owner[surf] = pics;
            nvdec_h264_stream_begin(&st, in, sizeof(in));
            have_prev = 1;
            prev = sl;
        }
        if (nvdec_h264_stream_slice(&st, &nal)) { printf("SLICE FAIL\n"); exit(3); }
        if (sl.n_mmco) ++mmco;
        prev = sl;
    }
    nvdec_h264_flush(&d);
    h264_drain(&d);
    printf("OUT %s", name);
    for (int i = 0; i < n_out_all; ++i) printf(" %d", out_order[i]);
    printf("\n");
    printf("TOTAL %s pics %d max_slices %d mmco %d pictures %u\n", name, pics, max_slices, mmco,
           d.pictures);
    free(bs);
}

/* ------------------------------------------------------------------- HEVC */

static void hevc_run(const char *dir, const char *name) {
    size_t len = 0;
    uint8_t *bs = load(dir, name, ".h265", &len);
    static nvdec_hevc_dec d;
    nvdec_hevc_init(&d);
    static uint8_t in[4 << 20];
    nvdec_hevc_pic_s setup;
    nvdec_h264_stream st;
    hevc_slice sl, open_sl;
    int open = 0, pics = 0, max_slices = 0, cfg_done = 0;
    size_t pos = 0;
    h264_nal nal;
    uint32_t push[512];
    nvdec_hevc_layout lay;
    int nb = 0, na = 0, nl = 0;
    int last_cur = -1, last_poc = 0, last_skip = 0;
    for (;;) {
        const int more = h264_next_nal(bs, len, &pos, &nal);
        int is_slice = 0, first = 0;
        if (more && nal.size >= 3) {
            const int t = hevc_nal_type(nal.data);
            is_slice = hevc_is_slice(t);
            if (is_slice) {
                if (hevc_parse_slice(nal.data, nal.size, d.sps, d.pps, &sl)) {
                    printf("PARSEFAIL %s hevc slice\n", name);
                    exit(3);
                }
                first = sl.first_slice_segment_in_pic_flag;
            }
        }
        if (open && (!more || !is_slice || first)) {
            if (st.slices > (uint32_t)max_slices) max_slices = (int)st.slices;
            if (nvdec_hevc_stream_end(&st, &setup)) { printf("HEVC STREAMEND FAIL\n"); exit(3); }
            nvdec_hevc_layout_for(&d.sps[d.sps_id], &lay);
            nvdec_hevc_addrs a;
            memset(&a, 0, sizeof(a));
            a.in_va = 0x2b00000000ull;
            a.coloc_va = 0x2b00400000ull;
            a.filter_va = 0x2b00c00000ull;
            a.misc_va = 0x2b01000000ull;
            for (int i = 0; i < NVDEC_HEVC_SURFACES; ++i)
                a.surface_va[i] = 0x2c00000000ull + (uint64_t)i * ((lay.surface_bytes + 0xffff) & ~0xffffu);
            a.subch = 4;
            a.obj_class = 0xc9b0;
            const uint32_t n = nvdec_hevc_push(&a, &lay, d.pictures, d.pictures + 1, push, 512);
            if (!n) { printf("HEVC PUSH FAIL\n"); exit(3); }
            if (!cfg_done) {
                const hevc_sps *s = &d.sps[d.sps_id];
                printf("CFG %s %dx%d ctb %dx%d log2cb %d poc_lsb %d dpb %d reorder %d "
                       "luma %u surf %u coloc %u filter %u sao %u bsd %u\n",
                       name, s->width, s->height, s->ctb_width, s->ctb_height, s->log2_max_cb,
                       s->log2_max_poc_lsb, s->max_dec_pic_buffering, s->max_num_reorder,
                       lay.luma_bytes, lay.surface_bytes, lay.coloc_bytes, lay.filter_bytes,
                       lay.sao_offset, lay.bsd_offset);
                printf("SPSCALE %s %08x %08x\n", name, fnv(s->scaling.list8x8, sizeof(s->scaling.list8x8)),
                       fnv(s->scaling.list32x32, sizeof(s->scaling.list32x32)));
                cfg_done = 1;
            }
            printf("PIC %s %u cur %d poc %d mark %d out %d skip %u refs %d %d %d setup %08x "
                   "push %08x words %u slices %u stream %u\n",
                   name, d.pictures, last_cur, last_poc, d.fs[last_cur].mark,
                   d.fs[last_cur].output, last_skip, nb, na, nl, fnv(&setup, sizeof(setup)),
                   fnv(push, n * 4), n, st.slices, setup.stream_len);
            nvdec_hevc_end(&d);
            open = 0;
            ++pics;
        }
        if (!more) break;
        if (!is_slice) {
            if (d.sps[0].valid || d.pps[0].valid || 1) {
                const int t = hevc_nal_type(nal.data);
                if (t == HEVC_NAL_SPS || t == HEVC_NAL_PPS) {
                    if (nvdec_hevc_param_nal(&d, nal.data, nal.size)) {
                        printf("PARAMFAIL %s hevc type %d\n", name, t);
                        exit(3);
                    }
                } else {
                    nvdec_hevc_param_nal(&d, nal.data, nal.size);
                }
            }
            continue;
        }
        if (first) {
            if (nvdec_hevc_begin(&d, &sl, in, &setup, &last_cur)) {
                /* a skipped RASL returns NVDEC_HEVC_SKIP; keep going */
                nvdec_h264_stream_begin(&st, in, sizeof(in));
                open = 1;
                open_sl = sl;
                nb = na = nl = 0;
                last_poc = 0;
                last_skip = sl.skip_bits;
                continue;
            }
            open_sl = sl;
            nvdec_h264_stream_begin(&st, in, sizeof(in));
            open = 1;
            /* refresh the layout for this sequence */
            nvdec_hevc_layout_for(&d.sps[d.pps[sl.pps_id].sps_id], &lay);
            last_poc = d.fs[last_cur].poc;
            last_skip = sl.skip_bits;
            nb = sl.st_rps.num_negative;
            na = sl.st_rps.num_positive;
            nl = sl.num_long_term;
        }
        (void)open_sl;
        if (nvdec_h264_stream_slice(&st, &nal)) { printf("HEVC SLICE FAIL\n"); exit(3); }
    }
    nvdec_hevc_flush(&d);
    printf("OUT %s", name);
    for (int i = 0; i < d.n_out; ++i) printf(" %d/%d", d.out_surface[i], d.out_poc[i]);
    printf("\n");
    printf("TOTAL %s pics %d max_slices %d pictures %u\n", name, pics, max_slices, d.pictures);
    free(bs);
}

/* ------------------------------------------------------------------ NVENC */

/* The MSVC layout of the NVENC bit-field structs is 12 bytes larger than the
 * macOS LP64 one (comment at the top of nvenc_h264.c), so the setup buffer is
 * compared field by field: every value below comes from the real
 * nvenc_h264_setup_init, and the Rust port re-reads its own LP64-serialized
 * buffer at the measured offsets and must produce the same numbers. */

static void sf(const char *name, long long v) { printf("SF %s %lld\n", name, v); }

static void sf_setup(const char *tag, const nvenc_h264_setup *s) {
    printf("SETUP %s\n", tag);
    sf("magic", s->pic.magic);
    sf("refw", s->pic.refpic_cfg.frame_width_minus1);
    sf("refh", s->pic.refpic_cfg.frame_height_minus1);
    sf("refpitch", s->pic.refpic_cfg.sfc_pitch);
    sf("refpitchc", s->pic.refpic_cfg.sfc_pitch_chroma);
    sf("refchromaoff", s->pic.refpic_cfg.chroma_top_frm_offset);
    sf("refbh", s->pic.refpic_cfg.block_height);
    sf("reftiled", s->pic.refpic_cfg.tiled_16x16);
    sf("inw", s->pic.input_cfg.frame_width_minus1);
    sf("inh", s->pic.input_cfg.frame_height_minus1);
    sf("inbh", s->pic.input_cfg.block_height);
    sf("intiled", s->pic.input_cfg.tiled_16x16);
    sf("outw", s->pic.outputpic_cfg.frame_width_minus1);
    sf("outh", s->pic.outputpic_cfg.frame_height_minus1);
    sf("outchromaoff", s->pic.outputpic_cfg.chroma_top_frm_offset);
    sf("sps_profile", s->pic.sps_data.profile_idc);
    sf("sps_level", s->pic.sps_data.level_idc);
    sf("sps_chroma", s->pic.sps_data.chroma_format_idc);
    sf("sps_poc", s->pic.sps_data.pic_order_cnt_type);
    sf("sps_mbs_only", s->pic.sps_data.frame_mbs_only);
    sf("pps_init_qp_minus26", s->pic.pps_data.pic_init_qp_minus26);
    sf("pps_deblock", s->pic.pps_data.deblocking_filter_control_present_flag);
    sf("rc_qp", s->pic.rate_control.QP[0]);
    sf("rc_minqp", s->pic.rate_control.minQP[0]);
    sf("rc_maxqp", s->pic.rate_control.maxQP[0]);
    sf("rc_rhopbi", s->pic.rate_control.rhopbi[0]);
    sf("rc_framerate", s->pic.rate_control.framerate);
    sf("rc_gop", s->pic.rate_control.gop_length);
    sf("rc_session_max_qp", s->pic.rate_control.session_max_qp);
    sf("pc_l0", s->pic.pic_control.l0[0]);
    sf("pc_l1", s->pic.pic_control.l1[0]);
    sf("pc_pic_type", s->pic.pic_control.pic_type);
    sf("pc_ref", s->pic.pic_control.ref_pic_flag);
    sf("pc_slice_mode", s->pic.pic_control.slice_mode);
    sf("pc_codec", s->pic.pic_control.codec);
    sf("pc_e4byte", s->pic.pic_control.e4byteStartCode);
    sf("pc_ipcm_rewind", s->pic.pic_control.ipcm_rewind_enable);
    sf("pc_idr_pic_id", s->pic.pic_control.idr_pic_id);
    sf("pc_slice_stat_off", s->pic.pic_control.slice_stat_offset);
    sf("pc_mpec_stat_off", s->pic.pic_control.mpec_stat_offset);
    sf("pc_aq_stat_off", s->pic.pic_control.aq_stat_offset);
    sf("pc_stats_fifo_off", s->pic.pic_control.stats_fifo_offset);
    sf("pc_strips", s->pic.pic_control.strips_in_frame);
    sf("pc_row_start", s->pic.pic_control.slice_encoding_row_start);
    sf("pc_row_num", s->pic.pic_control.slice_encoding_row_num);
    sf("pc_hist_buf", s->pic.pic_control.hist_buf_size);
    sf("pc_bitstream_buf", s->pic.pic_control.bitstream_buf_size);
    sf("pc_max_byte", s->pic.pic_control.max_byte_count_before_resid_zero);
    sf("pc_pic_struct", s->pic.pic_control.pic_struct);
    sf("sl_num_mb", s->slice.num_mb);
    sf("sl_qp_avr", s->slice.qp_avr);
    sf("sl_qp_min", s->slice.qp_slice_min);
    sf("sl_qp_max", s->slice.qp_slice_max);
    sf("sl_force_intra", s->slice.force_intra);
    sf("sl_disable_deblock", s->slice.disable_deblocking_filter_idc);
    sf("me_hint0", s->me.hint_type0);
    sf("me_hint1", s->me.hint_type1);
    sf("me_hint2", s->me.hint_type2);
    sf("me_hint3", s->me.hint_type3);
    sf("me_hint4", s->me.hint_type4);
    sf("md_4x4", s->md.intra_luma4x4_mode_enable);
    sf("md_16x16", s->md.intra_luma16x16_mode_enable);
    sf("md_chroma", s->md.intra_chroma_mode_enable);
    sf("md_most_prob", s->md.intra_most_prob_force_on);
    sf("md_early", s->md.early_intra_mode_control);
    sf("md_ip_search", s->md.ip_search_mode);
    sf("md_force_ipcm", s->md.force_ipcm);
    sf("gpt", s->pic.gpTimer_timeout_val);
}

static void nvenc_run(void) {
    static const struct { uint32_t w, h, qp, fps, ipcm, bh; } cfgs[] = {
        {320, 240, 26, 30, 0, 0},
        {1920, 1080, 32, 60, 1, 2},
    };
    for (unsigned c = 0; c < sizeof(cfgs) / sizeof(cfgs[0]); ++c) {
        nvenc_h264_config cfg = {cfgs[c].w, cfgs[c].h, cfgs[c].qp, cfgs[c].fps, cfgs[c].ipcm,
                                 cfgs[c].bh};
        nvenc_h264_layout l;
        if (nvenc_h264_layout_init(&cfg, &l)) { printf("LAYOUT FAIL %u\n", c); exit(3); }
        printf("CFG nvenc%u %ux%u qp %u fps %u ipcm %u bh %u pad %ux%u pitch %u luma %u surf %u "
               "bs %u hist %u coloc %u\n",
               c, l.width, l.height, cfg.qp, cfg.fps, cfg.ipcm, l.block_height, l.padded_width,
               l.padded_height, l.pitch, l.luma_bytes, l.surface_bytes, l.bitstream_bytes,
               l.history_bytes, l.coloc_bytes);
        uint8_t hdr[256];
        const size_t hn = nvenc_h264_headers(&cfg, hdr, sizeof(hdr));
        printf("HEADERS nvenc%u", c);
        for (size_t i = 0; i < hn; ++i) printf("%02x", hdr[i]);
        printf("\n");
        /* deterministic NV12 frame: luma = (x*3+y*5)&0xff, chroma = (x+y)&0xff */
        static uint8_t raw[1920 * 1080 * 3 / 2];
        for (uint32_t y = 0; y < l.height; ++y)
            for (uint32_t x = 0; x < l.width; ++x)
                raw[y * l.width + x] = (uint8_t)((x * 3 + y * 5) & 0xff);
        for (uint32_t y = 0; y < l.height / 2; ++y)
            for (uint32_t x = 0; x < l.width / 2; ++x)
                raw[l.width * l.height + y * (l.width / 2) + x] = (uint8_t)((x + y) & 0xff);
        static uint8_t packed[1920 * 1080 * 3 / 2 + 65536];
        memset(packed, 0, sizeof(packed));
        if (nvenc_h264_pack(&l, raw, l.width * l.height * 3 / 2, packed, sizeof(packed))) {
            printf("PACK FAIL\n");
            exit(3);
        }
        printf("PACK nvenc%u %08x %u\n", c, fnv(packed, l.surface_bytes), l.surface_bytes);
        for (uint32_t pic = 0; pic < 2; ++pic) {
            nvenc_h264_setup s;
            if (nvenc_h264_setup_init(&cfg, &l, pic, &s)) { printf("SETUP FAIL\n"); exit(3); }
            char tag[32];
            snprintf(tag, sizeof(tag), "nvenc%u/%u", c, pic);
            sf_setup(tag, &s);
            nvenc_h264_addresses a;
            memset(&a, 0, sizeof(a));
            a.setup = 0x2b00000000ull;
            a.status = 0x2b00100000ull;
            a.bitstream = 0x2b00200000ull;
            a.input = 0x2b01000000ull;
            a.recon = 0x2b02000000ull;
            a.history = 0x2b03000000ull;
            a.coloc = 0x2b04000000ull;
            a.scratch = 0x2b05000000ull;
            a.mepred = 0x2b06000000ull;
            a.subchannel = 3;
            uint32_t push[128];
            const size_t n = nvenc_h264_push(&a, &l, pic, pic + 7, push, 128);
            if (!n) { printf("NVENC PUSH FAIL\n"); exit(3); }
            printf("PUSH nvenc%u/%u 0", c, pic);
            for (size_t i = 0; i < n; ++i) printf(" %08x", push[i]);
            printf("\n");
            for (unsigned sk = 1; sk < 8; ++sk) {
                nvenc_h264_push_skip = (sk == 7) ? 0x7f : sk;
                const size_t m = nvenc_h264_push(&a, &l, pic, pic + 7, push, 128);
                printf("PUSH nvenc%u/%u %u", c, pic, sk);
                for (size_t i = 0; i < m; ++i) printf(" %08x", push[i]);
                printf("\n");
            }
            nvenc_h264_push_skip = 0;
        }
        /* status decoding: one valid IDR slice and the rejection cases */
        static uint8_t status[4096];
        static uint8_t bitstream[8192];
        memset(status, 0, sizeof(status));
        memset(bitstream, 0, sizeof(bitstream));
        const uint32_t s_off = 64, s_size = 40;
        /* 4-byte start code + NAL header 0x65 (ref_idc 3, type 5) + payload */
        bitstream[s_off + 0] = 0;
        bitstream[s_off + 1] = 0;
        bitstream[s_off + 2] = 0;
        bitstream[s_off + 3] = 1;
        bitstream[s_off + 4] = 0x65;
        for (uint32_t i = 5; i < s_size; ++i) bitstream[s_off + i] = (uint8_t)(i * 7);
        nvenc_pic_stat_s ps;
        nvenc_slice_stat_s ss;
        memset(&ps, 0, sizeof(ps));
        memset(&ss, 0, sizeof(ss));
        ps.picture_index = 5;
        ps.pic_type = 3;
        ps.num_slices = 1;
        ps.total_bit_count = s_size * 8;
        ss.slice_offset = s_off;
        ss.slice_size = s_size;
        memcpy(status, &ps, sizeof(ps));
        memcpy(status + sizeof(ps), &ss, sizeof(ss));
        size_t off = 0, bytes = 0;
        const int r = nvenc_h264_result(status, sizeof(status), 5, bitstream, sizeof(bitstream),
                                        &off, &bytes);
        printf("RESULT ok %d %zu %zu\n", r, off, bytes);
        printf("RESULT badpic %d\n",
               nvenc_h264_result(status, sizeof(status), 6, bitstream, sizeof(bitstream), &off,
                                 &bytes));
        bitstream[s_off + 4] = 0x41; /* type 1, ref_idc 2: not an IDR */
        printf("RESULT nonidr %d\n",
               nvenc_h264_result(status, sizeof(status), 5, bitstream, sizeof(bitstream), &off,
                                 &bytes));
        bitstream[s_off + 4] = 0x05; /* type 5, ref_idc 0: not a reference */
        printf("RESULT noref %d\n",
               nvenc_h264_result(status, sizeof(status), 5, bitstream, sizeof(bitstream), &off,
                                 &bytes));
        bitstream[s_off + 4] = 0x65;
        ps.error_status = 1;
        memcpy(status, &ps, sizeof(ps));
        printf("RESULT error %d\n",
               nvenc_h264_result(status, sizeof(status), 5, bitstream, sizeof(bitstream), &off,
                                 &bytes));
        ps.error_status = 0;
        ss.slice_offset = 9000; /* past the buffer */
        memcpy(status, &ps, sizeof(ps));
        memcpy(status + sizeof(ps), &ss, sizeof(ss));
        printf("RESULT bounds %d\n",
               nvenc_h264_result(status, sizeof(status), 5, bitstream, sizeof(bitstream), &off,
                                 &bytes));
    }
}
int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: %s <vectors-dir>\n", argv[0]);
        return 2;
    }
    static const char *pairs[][2] = {
        {"base_ip", "hevc_ip"},
        {"high_cqm", "main_b_scaling"},
        {"mbaff_tff", "hevc_ip"},
        {"main_b", "hevc_b"},
    };
    printf("SIZES h264pic %zu hevcpic %zu status %zu dpb %zu pic_stat %zu slice_stat %zu\n",
           sizeof(nvdec_h264_pic_s), sizeof(nvdec_hevc_pic_s), sizeof(nvdec_status_s),
           sizeof(nvdec_dpb_entry_s), sizeof(nvenc_pic_stat_s), sizeof(nvenc_slice_stat_s));
    for (unsigned i = 0; i < sizeof(pairs) / sizeof(pairs[0]); ++i) {
        h264_run(argv[1], pairs[i][0]);
        hevc_run(argv[1], pairs[i][1]);
    }
    nvenc_run();
    return 0;
}
