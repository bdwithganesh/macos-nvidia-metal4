/*
 * nv_display.h - nvdisplay-native: NVDisplay / NVFramebuffer display policy.
 *
 * Rust crate:  crates/nvdisplay-native  (#![cfg_attr(not(test), no_std)],
 *              #![deny(unsafe_code)])
 * Source of truth: NVDisplay/NVDisplay.cpp, NVDisplayEdid.hpp,
 *                  NVFramebuffer/NVFramebuffer.cpp, NVGspControl.cpp
 *                  callPlatformFunction contract
 * Shim entry points: NVDisplay : IOFramebuffer overrides -
 *                  probe/start/stop/free, enableController,
 *                  getDisplayModeCount/getDisplayModes/getInformation-
 *                  ForDisplayMode/getTimingInfoForDisplayMode/
 *                  getPixelInformation/getCurrentDisplayMode/setDisplayMode,
 *                  setGammaTable, setCursorImage/setCursorState,
 *                  registerForInterruptType/unregisterInterrupt.
 *
 * The IOFramebuffer object graph and every IOKit call stay in the C++ shim;
 * this ABI returns values and plans.  `nv_display_head` owns the parsed EDID,
 * the mode flags and the scaled-mode table; it never touches IOKit.
 */

#ifndef NV_DISPLAY_H
#define NV_DISPLAY_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_DISPLAY_ABI_VERSION 1u

#define NV_DISPLAY_MAX_TIMINGS 32u
#define NV_DISPLAY_MAX_MODES 49u   /* 1 + 32 + 16 */
#define NV_DISPLAY_MAX_SCALED 16u
#define NV_DISPLAY_GAMMA_ENTRIES 1024u
#define NV_DISPLAY_LUT_ENTRIES 1025u
#define NV_DISPLAY_LUT_WORDS 2058u
#define NV_DISPLAY_CURSOR_MAX 256u
#define NV_DISPLAY_NAME_BYTES 14u

/* Timing: nvdisplay_native::edid::Timing, same field order as nvgsp-display. */
typedef struct nv_display_timing {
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
    uint8_t source;
    uint8_t flags;
    uint8_t reserved0[2];
} nv_display_timing;

/* IODisplayModeInformation subset (ModeInfo + ModeFlags). */
typedef struct nv_display_mode_info {
    nv_abi hdr;
    uint32_t nominal_width;
    uint32_t nominal_height;
    uint32_t refresh_fixed16;
    uint32_t valid;
    uint32_t safe;
    uint32_t default_mode;
    uint32_t native;
} nv_display_mode_info;

/* IODetailedTimingInformationV2 subset (TimingInfo). */
typedef struct nv_display_timing_info {
    nv_abi hdr;
    uint32_t detailed;
    uint32_t h_sync_positive;
    uint32_t v_sync_positive;
    uint32_t has_scaled;
    uint32_t scaled_width;
    uint32_t scaled_height;
    uint32_t horizontal_active;
    uint32_t horizontal_blanking;
    uint32_t horizontal_sync_offset;
    uint32_t horizontal_sync_pulse_width;
    uint32_t vertical_active;
    uint32_t vertical_blanking;
    uint32_t vertical_sync_offset;
    uint32_t vertical_sync_pulse_width;
    uint64_t pixel_clock_hz;
    uint64_t min_pixel_clock_hz;
    uint64_t max_pixel_clock_hz;
} nv_display_timing_info;

/* IOPixelInformation subset (PixelInfo). */
typedef struct nv_display_pixel_info {
    nv_abi hdr;
    uint32_t bytes_per_row;
    uint32_t active_width;
    uint32_t active_height;
} nv_display_pixel_info;

/* Info: fixed-size EDID result, same shape as the crate's edid::Info. */
typedef struct nv_display_edid {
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
    uint8_t name[NV_DISPLAY_NAME_BYTES];
    uint8_t name_len;
    uint8_t reserved0;
    int32_t preferred;
    uint32_t count;
    nv_display_timing timings[NV_DISPLAY_MAX_TIMINGS];
} nv_display_edid;

/* SetModePlan. */
typedef struct nv_display_set_mode {
    nv_abi hdr;
    uint32_t kind;      /* 0 unchanged, 1 scaled, 2 program */
    uint32_t width;     /* scaled */
    uint32_t height;    /* scaled */
    uint32_t timing[10];/* program */
} nv_display_set_mode;

/* BootRaster. */
typedef struct nv_display_boot {
    uint32_t width;
    uint32_t height;
    uint32_t row_bytes;
    uint32_t reserved;
} nv_display_boot;

/* Head inputs: ModeEnv's caller-owned fields plus the aperture. */
typedef struct nv_display_head_config {
    nv_abi hdr;
    uint32_t path;             /* 0 native615, 1 gop console */
    uint32_t refresh_hz;       /* fRefresh */
    uint32_t refresh_override; /* fRefreshOverride */
    uint32_t default_mode;     /* fDefaultMode */
    nv_display_boot boot;
    uint64_t aperture_bytes;
} nv_display_head_config;

/* Scaled timing installed through setDetailedTimings (OsTiming). */
typedef struct nv_display_os_timing {
    nv_abi hdr;
    uint32_t id;
    uint32_t pixel_clock_khz;
    uint32_t h_active;
    uint32_t h_blank;
    uint32_t h_sync_offset;
    uint32_t h_sync_width;
    uint32_t v_active;
    uint32_t v_blank;
    uint32_t v_sync_offset;
    uint32_t v_sync_width;
    uint32_t flags;
} nv_display_os_timing;

/* fallback::ProbeFacts -> Decision inputs and outputs. */
typedef struct nv_display_probe_facts {
    nv_abi hdr;
    uint16_t vendor;
    uint16_t device;
    uint32_t gate_present;   /* /options:nvdisp exists */
    uint32_t gate_persist;   /* nvdisp=persist */
    uint32_t has_native615;
    uint64_t native615_phys;
    uint32_t native615_width;
    uint32_t native615_height;
    uint32_t native615_row_bytes;
    uint32_t native615_valid;
    uint32_t has_console;
    uint32_t console_width;
    uint32_t console_height;
    uint32_t console_row_bytes;
    uint32_t has_bar1;
    uint64_t bar1_start;
    uint64_t bar1_bytes;
    uint32_t has_gsp_bar1;
    uint64_t gsp_bar1_start;
    uint64_t gsp_bar1_bytes;
} nv_display_probe_facts;

typedef struct nv_display_decision {
    nv_abi hdr;
    uint32_t owner;          /* 0 NVDisplay, 1 NVFramebuffer, 2 IONDRVFramebuffer */
    uint32_t has_path;
    uint32_t path;           /* 0 native615, 1 gop console */
    uint32_t gate_consumed;
    uint32_t has_aperture;
    uint64_t aperture_start;
    uint64_t aperture_bytes;
    uint32_t has_geometry;
    uint32_t width;
    uint32_t height;
    uint32_t row_bytes;
    char reason[64];
} nv_display_decision;

/* Hotplug state machine step. */
typedef struct nv_display_link_sample {
    nv_abi hdr;
    uint32_t present;        /* DDC/AUX answered */
    uint32_t lanes_locked;   /* DPCD 0x202 == 0x77 */
    uint32_t edid_read_ok;
    uint32_t edid_blocks;    /* blocks in this sample */
} nv_display_link_sample;

typedef struct nv_display_hotplug_effects {
    nv_abi hdr;
    uint32_t action;         /* 0 none, 1 re-read EDID, 2 unplug, 3 replug */
    uint32_t raise_connect_interrupt;
    uint32_t repoll_after_ms;
    uint32_t reserved;
} nv_display_hotplug_effects;

/* Return: nvdisplay_native::Return, in declaration order. */
typedef enum nv_display_return {
    NV_DISPLAY_SUCCESS = 0,
    NV_DISPLAY_NOT_READY = 1,
    NV_DISPLAY_BUSY = 2,
    NV_DISPLAY_UNSUPPORTED = 3,
    NV_DISPLAY_UNSUPPORTED_MODE = 4,
    NV_DISPLAY_BAD_ARGUMENT = 5,
    NV_DISPLAY_NOT_PERMITTED = 6,
    NV_DISPLAY_NO_DEVICE = 7,
    NV_DISPLAY_NO_MEMORY = 8,
    NV_DISPLAY_IO_ERROR = 9,
    NV_DISPLAY_ERROR = 10
} nv_display_return;

/* GspPlatform: the NVGspControl callPlatformFunction contract
 * (docs/PORT-nvdisplay-native.md §4).  Every callback returns nv_display_return
 * unless noted. */
typedef struct nv_display_gsp {
    void *ctx;
    int32_t (*hotplug_register)(void *ctx);
    int32_t (*cursor_probe)(void *ctx);
    /* `argb` is the converted 256x256 image; the callback performs
     * nvgsp-cursor-image and reports its IOReturn plus coreException. */
    int32_t (*cursor_image)(void *ctx, const uint32_t *argb, uint32_t width,
                            uint32_t height, uint32_t *out_submit,
                            uint32_t *out_exception);
    int32_t (*cursor_move)(void *ctx, int32_t x, int32_t y);
    int32_t (*cursor_show)(void *ctx, uint32_t visible);
    int32_t (*dpms)(void *ctx, uint32_t on);
    int32_t (*gamma_set)(void *ctx, const uint16_t *rgb, uint32_t count);
    int32_t (*gamma_status)(void *ctx, uint32_t *verified,
                            uint32_t *mismatch_words);
    int32_t (*set_mode)(void *ctx, const uint32_t words[10],
                        uint32_t *out_code);
    int32_t (*scaled_mode)(void *ctx, uint32_t width, uint32_t height);
    /* PropValue: kind 0 bool, 1 u32, 2 u64, 3 bytes, 4 string. */
    void (*set_property)(void *ctx, const char *key, uint32_t kind,
                         uint64_t number, const uint8_t *bytes, size_t len);
} nv_display_gsp;

/* Gamma table + store callback (GammaStore trait). */
typedef struct nv_display_gamma_store {
    void *ctx;
    int32_t (*read_lut)(void *ctx, uint32_t *out_words, uint32_t count);
    int32_t (*write_lut)(void *ctx, const uint32_t *words, uint32_t count);
} nv_display_gamma_store;

typedef struct nv_display_gamma_status {
    nv_abi hdr;
    uint32_t verified;
    uint32_t mismatch_words;
} nv_display_gamma_status;

/* GammaTable: three 1024-entry UNORM16 planes (about 6 KiB). */
typedef struct nv_display_gamma_table {
    nv_abi hdr;
    uint16_t planes[3][NV_DISPLAY_GAMMA_ENTRIES];
    uint32_t identity;
    uint32_t reserved;
} nv_display_gamma_table;

typedef struct nv_display_head nv_display_head;
typedef struct nv_display_cursor nv_display_cursor;
typedef struct nv_display_hotplug nv_display_hotplug;

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_display_abi_info(nv_abi *out);
NV_API int32_t nv_display_function_count(void);

/* edid::parse(): `bytes` copied into the head at create time. */
NV_API int32_t nv_display_edid_parse(nv_cbuf bytes, nv_display_edid *out);

/* Head: create from EDID bytes + boot raster + aperture size.  `path` is
 * 0 native615, 1 gop console. */
NV_API int32_t nv_display_head_create(nv_cbuf edid, uint32_t path,
                                      const nv_display_boot *boot,
                                      uint64_t aperture_bytes,
                                      nv_display_head **out);
NV_API int32_t nv_display_head_destroy(nv_display_head *head);

/* setDisplayMode/getCurrentDisplayMode bookkeeping. */
NV_API int32_t nv_display_head_replace_edid(nv_display_head *head,
                                            nv_cbuf edid);
NV_API int32_t nv_display_head_mode_count(const nv_display_head *head,
                                          uint32_t *out_count);
NV_API int32_t nv_display_head_fill_modes(const nv_display_head *head,
                                          uint32_t advertised, uint32_t *out,
                                          uint32_t cap, uint32_t *out_count);
NV_API int32_t nv_display_head_mode_info(const nv_display_head *head,
                                         uint32_t mode,
                                         nv_display_mode_info *out);
NV_API int32_t nv_display_head_timing_info(const nv_display_head *head,
                                           uint32_t mode,
                                           nv_display_timing_info *out);
NV_API int32_t nv_display_head_pixel_info(const nv_display_head *head,
                                          uint32_t mode, uint32_t depth,
                                          nv_display_pixel_info *out);
/* default_mode(): equested is the NVRAM "WxH" override, if any. */
NV_API int32_t nv_display_head_default(const nv_display_head *head,
                                       uint32_t has_requested,
                                       uint32_t requested_w,
                                       uint32_t requested_h,
                                       uint32_t *out_mode);
/* setDisplayMode(): `current_mode` is the shim's fCurMode (ModeEnv input);
 * returns the plan the shim must execute. */
NV_API int32_t nv_display_head_set_mode(nv_display_head *head, uint32_t mode,
                                        uint32_t depth, uint32_t current_mode,
                                        nv_display_set_mode *out);
/* validateDetailedTiming()/setDetailedTimings()/addBuiltinScaled(). */
NV_API int32_t nv_display_head_validate_timing(const nv_display_head *head,
                                               const nv_display_os_timing *t,
                                               uint32_t *out_ok);
NV_API int32_t nv_display_head_add_scaled(nv_display_head *head,
                                          const nv_display_os_timing *t);
NV_API int32_t nv_display_head_scaled_needed(const nv_display_head *head,
                                             uint32_t width, uint32_t height,
                                             uint32_t *out_needed);

/* fallback::decide()/probe_scores()/refresh_override_valid(). */
NV_API int32_t nv_display_probe_decide(const nv_display_probe_facts *facts,
                                       nv_display_decision *out);
NV_API int32_t nv_display_probe_scores(int32_t *out_nvdisplay,
                                       int32_t *out_nvframebuffer);
NV_API int32_t nv_display_refresh_override(uint32_t hz, uint32_t *out_valid);

/* gamma: GammaTable::from_os_table (setGammaTable) and program(). */
NV_API int32_t nv_display_gamma_os(uint32_t channel_count, uint32_t data_count,
                                   uint32_t data_width, nv_cbuf data,
                                   nv_display_gamma_table *out);
NV_API int32_t nv_display_gamma_identity(nv_display_gamma_table *out);
/* GammaLut words (2058 dwords) are produced by nvgsp-display; this is the
 * NVGspControl-side program() step, with the caller's LUT store. */
NV_API int32_t nv_display_gamma_program(const nv_display_gamma_store *store,
                                        const nv_display_gamma_table *table,
                                        nv_display_gamma_status *out);

/* HotplugMachine: create/step/destroy. */
NV_API int32_t nv_display_hotplug_create(nv_display_hotplug **out);
NV_API int32_t nv_display_hotplug_destroy(nv_display_hotplug *machine);
NV_API int32_t nv_display_hotplug_step(nv_display_hotplug *machine,
                                       const nv_display_link_sample *sample,
                                       nv_display_hotplug_effects *out);

/* CursorPolicy: create/probe/image/state/destroy.  `gsp` must outlive the
 * policy.  `image` takes the converted size and the platform function result;
 * `state` is setCursorState. */
NV_API int32_t nv_display_cursor_create(const nv_display_gsp *gsp,
                                        nv_display_cursor **out);
NV_API int32_t nv_display_cursor_destroy(nv_display_cursor *cursor);
NV_API int32_t nv_display_cursor_probe(nv_display_cursor *cursor,
                                       uint32_t *out_allowed);
NV_API int32_t nv_display_cursor_image(nv_display_cursor *cursor,
                                       uint32_t width, uint32_t height,
                                       uint32_t converted,
                                       uint32_t submit_result,
                                       uint32_t submit_exception,
                                       uint32_t *out_return);
NV_API int32_t nv_display_cursor_state(nv_display_cursor *cursor, int32_t x,
                                       int32_t y, uint32_t visible,
                                       uint32_t *out_return);

/* surface::fits_aperture()/scanout_bytes(). */
NV_API int32_t nv_display_surface_fits(uint64_t aperture_start,
                                       uint64_t aperture_bytes, uint32_t pitch,
                                       uint32_t height, uint32_t *out_fits);
NV_API int32_t nv_display_surface_bytes(uint32_t pitch, uint32_t height,
                                        uint64_t *out_bytes);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_DISPLAY_H */
