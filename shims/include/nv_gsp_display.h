/*
 * nv_gsp_display.h - nvgsp-display: EDID/DPCD/mode/gamma/cursor/method logic.
 *
 * Rust crate:  crates/nvgsp-display   (#![cfg_attr(not(test), no_std)],
 *              allocation-free, #![deny(unsafe_code)])
 * Source of truth: NVGspControl.cpp (setMode/modesetHead0/impCheckHead0/
 *                  dpAuxRead/dpReadEdid/olutSetup/gammaSet/cursor*),
 *                  NVDisplay/NVDisplayEdid.hpp, NVGspWindowSurface.hpp
 * Shim entry points: NVDisplay::getDisplayModes/setDisplayMode/setGammaTable/
 *                  setCursorImage/getDDCBlock and NVGspControl's
 *                  callPlatformFunction("nvgsp-set-mode" | "nvgsp-olut" | ...)
 *
 * Nothing here programs hardware.  Every function returns values the caller
 * writes; the VRAM/PRAMIN/AUX sides stay in the shim.
 */

#ifndef NV_GSP_DISPLAY_H
#define NV_GSP_DISPLAY_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_GSP_DISPLAY_ABI_VERSION 1u

#define NV_GSP_DISPLAY_MAX_TIMINGS 32u
#define NV_GSP_DISPLAY_EDID_MAX_BYTES 384u
#define NV_GSP_DISPLAY_NAME_BYTES 14u
#define NV_GSP_DISPLAY_GAMMA_ENTRIES 1025u
#define NV_GSP_DISPLAY_GAMMA_WORDS 2058u
#define NV_GSP_DISPLAY_CURSOR_IMAGE 64u
#define NV_GSP_DISPLAY_CURSOR_PACKED_BYTES 65536u
#define NV_GSP_DISPLAY_AUX_MAX_READ 16u
#define NV_GSP_DISPLAY_EDID_READ_STEPS 17u
#define NV_GSP_DISPLAY_IMP_BYTES 2048u
#define NV_GSP_DISPLAY_STREAM_BYTES 84u

/* Timing (nvedid::Timing). */
typedef struct nv_gsp_display_timing {
    uint32_t pixel_clock_khz;
    uint16_t h_active;
    uint16_t h_blank;
    uint16_t h_sync_offset;
    uint16_t h_sync_width;
    uint16_t v_active;
    uint16_t v_blank;
    uint16_t v_sync_offset;
    uint16_t v_sync_width;
    uint16_t h_image_mm;
    uint16_t v_image_mm;
    uint32_t refresh_milli_hz;
    uint8_t source; /* 0 detailed, 1 standard, 2 established, 3 cta, 4 range */
    uint8_t flags;  /* PREFERRED 0x01, INTERLACED 0x02, HSYNC+ 0x04, VSYNC+ 0x08, DETAILED 0x10 */
    uint8_t reserved0[2];
} nv_gsp_display_timing;

/* Info: the EDID result, fixed-size and allocation-free. */
typedef struct nv_gsp_display_edid {
    nv_abi hdr;
    uint32_t valid;
    uint8_t version;
    uint8_t revision;
    uint8_t extension_count;
    uint8_t extensions_parsed;
    uint8_t bad_checksums;
    uint8_t has_range;
    uint8_t min_v_hz;
    uint8_t max_v_hz;
    uint8_t min_h_khz;
    uint8_t max_h_khz;
    uint16_t max_pixel_clock_mhz;
    uint8_t name[NV_GSP_DISPLAY_NAME_BYTES];
    int32_t preferred;
    uint32_t count;
    nv_gsp_display_timing timings[NV_GSP_DISPLAY_MAX_TIMINGS];
} nv_gsp_display_edid;

/* DPCD link setup. */
typedef struct nv_gsp_display_link {
    uint8_t rate_code;    /* LINK_RATE_RBR 0x06 .. HBR3 0x1E */
    uint8_t lane_count;   /* 1, 2 or 4 */
    uint8_t reserved0[2];
} nv_gsp_display_link;

/* HeadMode: validated mode values (mode.rs:285-317). */
typedef struct nv_gsp_display_head_mode {
    nv_abi hdr;
    uint32_t valid;
    uint32_t pclk_hz;
    uint32_t h_active;
    uint32_t v_active;
    uint32_t raster_size;
    uint32_t sync_end;
    uint32_t blank_end;
    uint32_t blank_start;
    uint32_t min_frame_idle;
    uint32_t polarity;
    uint32_t h_blank_sym;
    uint32_t v_blank_sym;
    uint32_t cursor64;
    uint32_t olut;
    uint32_t composite;
} nv_gsp_display_head_mode;

/* Vpll (mode.rs:356-372). */
typedef struct nv_gsp_display_vpll {
    nv_abi hdr;
    uint32_t p_divider;
    uint32_t n;
    int32_t f_n;
    uint32_t programmable;
    uint32_t ef04;
    uint32_t reserved;
    uint64_t vco_hz;
} nv_gsp_display_vpll;

/* DP AUX params block (params.rs AuxParams, 48 bytes). */
typedef struct nv_gsp_display_aux_params {
    nv_abi hdr;
    uint32_t display_id;
    uint32_t command;   /* AuxCommand raw */
    uint32_t address;
    uint32_t size;
    uint8_t data[16];
    uint8_t reserved0[8];
} nv_gsp_display_aux_params;

/* One EDID read step (dp.rs EdidReadStep). */
typedef struct nv_gsp_display_edid_step {
    uint32_t offset;
    uint32_t bytes;
} nv_gsp_display_edid_step;

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_gsp_display_abi_info(nv_abi *out);
NV_API int32_t nv_gsp_display_function_count(void);

/* edid::parse(): 128..384 bytes.  The result is a value, no borrow kept. */
NV_API int32_t nv_gsp_display_edid_parse(nv_cbuf bytes,
                                         nv_gsp_display_edid *out);

/* Info::timings()[index] and Info::preferred(). */
NV_API int32_t nv_gsp_display_edid_timing(const nv_gsp_display_edid *info,
                                          uint32_t index,
                                          nv_gsp_display_timing *out);

/* refresh_fixed16()/refresh_milli_hz(): 16.16 and milli-Hz forms. */
NV_API int32_t nv_gsp_display_edid_refresh(const nv_gsp_display_timing *timing,
                                           uint32_t *out_fixed16,
                                           uint32_t *out_milli_hz);

/* parse_dtd(): one 18-byte descriptor. */
NV_API int32_t nv_gsp_display_edid_dtd(nv_cbuf descriptor, uint8_t source,
                                       nv_gsp_display_timing *out);

/* vic_timing()/have_timing(). */
NV_API int32_t nv_gsp_display_edid_vic(uint8_t vic,
                                       nv_gsp_display_timing *out);
NV_API int32_t nv_gsp_display_edid_have(const nv_gsp_display_edid *info,
                                        const nv_gsp_display_timing *timing,
                                        uint32_t *out_present);

/* mode::validate(): the ten-word request plus the DP link setup. */
NV_API int32_t nv_gsp_display_mode_validate(const uint32_t words[10],
                                            const nv_gsp_display_link *link,
                                            nv_gsp_display_head_mode *out);

/* mode::validate() from an EDID timing (from_edid + validate). */
NV_API int32_t nv_gsp_display_mode_from_edid(
    const nv_gsp_display_timing *timing, const nv_gsp_display_link *link,
    nv_gsp_display_head_mode *out);

/* mode::vpll()/vpll_possible(). */
NV_API int32_t nv_gsp_display_mode_vpll(uint64_t pclk_hz,
                                        nv_gsp_display_vpll *out);

/* mode::window_surface_valid(). */
NV_API int32_t nv_gsp_display_surface_valid(uint32_t pitch, uint32_t width,
                                            uint32_t height, uint32_t format,
                                            uint32_t max_width,
                                            uint32_t max_height,
                                            uint32_t *out_valid);

/* mode::big_surface_fits()/needs_private_surface(). */
NV_API int32_t nv_gsp_display_surface_fits(uint32_t h_active,
                                           uint32_t v_active,
                                           uint32_t *out_fits,
                                           uint32_t *out_private);

/* gamma::GammaLut::identity()/from_rgb_planes(): 2058 dwords. */
NV_API int32_t nv_gsp_display_gamma_identity(nv_buf out, /* 2058 * 4 bytes */
                                             uint32_t *out_words);
NV_API int32_t nv_gsp_display_gamma_from_planes(const uint16_t *rgb,
                                                uint32_t count, nv_buf out,
                                                uint32_t *out_words);

/* GammaLut::write_bytes_le()/lut_surface(). */
NV_API int32_t nv_gsp_display_gamma_bytes(const uint32_t *words,
                                          uint32_t word_count, nv_buf out);
NV_API int32_t nv_gsp_display_gamma_surface(int native,
                                            uint64_t scratch_offset,
                                            uint64_t *out_surface);

/* cursor::pack()/control_word()/move_word(). */
NV_API int32_t nv_gsp_display_cursor_pack(const uint32_t *argb,
                                          uint32_t pixels, nv_buf out);
NV_API int32_t nv_gsp_display_cursor_control(uint32_t hot_x, uint32_t hot_y,
                                             uint32_t *out_control);
NV_API int32_t nv_gsp_display_cursor_move(int32_t x, int32_t y,
                                          uint32_t *out_word);

/* dp::decode_lane_status()/lanes_trained() from two DPCD status bytes. */
NV_API int32_t nv_gsp_display_dp_lanes(const uint8_t status[2],
                                       uint32_t *out_trained,
                                       uint8_t *out_lane0, uint8_t *out_lane1);

/* dp::edid_read_plan(): 17 steps covering 256 bytes. */
NV_API int32_t nv_gsp_display_dp_edid_plan(nv_gsp_display_edid_step *out,
                                           uint32_t cap, uint32_t *out_count);

/* params::AuxParams constructors. */
NV_API int32_t nv_gsp_display_aux_dpcd_read(uint32_t display_id,
                                            uint32_t address, uint32_t bytes,
                                            nv_gsp_display_aux_params *out);
NV_API int32_t nv_gsp_display_aux_dpcd_write(uint32_t display_id,
                                             uint32_t address, uint8_t value,
                                             nv_gsp_display_aux_params *out);
NV_API int32_t nv_gsp_display_aux_edid_offset(uint32_t display_id,
                                              nv_gsp_display_aux_params *out);
NV_API int32_t nv_gsp_display_aux_edid_read(uint32_t display_id, int stop,
                                            nv_gsp_display_aux_params *out);
NV_API int32_t nv_gsp_display_aux_set_data(nv_gsp_display_aux_params *params,
                                           nv_cbuf data);

/* params::mode_method(): one head method value, or NV_ERR_NOT_FOUND. */
NV_API int32_t nv_gsp_display_mode_method(uint32_t offset, uint32_t snapshot,
                                          const nv_gsp_display_head_mode *mode,
                                          int olut_enabled,
                                          int olut_csc_enabled,
                                          uint32_t *out_value);

/* params::StreamParams::new(): 0x54-byte DP stream block. */
NV_API int32_t nv_gsp_display_stream(const nv_gsp_display_head_mode *mode,
                                     nv_buf out, uint64_t *out_written);

/* params::ImpParams::new(): 2048-byte IMP block. */
NV_API int32_t nv_gsp_display_imp(const nv_gsp_display_head_mode *mode,
                                  nv_buf out, uint64_t *out_written);

/* ramht::hash10()/slot()/ctxdma_words(). */
NV_API int32_t nv_gsp_display_ramht_hash(uint32_t handle, uint32_t *out_hash,
                                         uint32_t *out_slot);
NV_API int32_t nv_gsp_display_ramht_ctxdma(uint64_t start, uint64_t end_bias,
                                           uint32_t out_words[4]);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_GSP_DISPLAY_H */
