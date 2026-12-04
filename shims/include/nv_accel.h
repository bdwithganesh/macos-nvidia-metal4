/*
 * nv_accel.h - nvaccel: IOAcceleratorFamily2 decision logic.
 *
 * Rust crate:  crates/nvaccel  (#![forbid(unsafe_code)]; builds with std today -
 *              it uses Vec for property dictionaries.  See docs/SHIMS.md 7.2.)
 * Source of truth: NVAccelerator/NVAccelerator.cpp (start, AGDC
 *                  vendor_doDeviceAttribute, statsSubmit/statsCopy,
 *                  beginNativeStamp/recordNativeStamp, property table)
 * Shim entry points: NVAccelerator : IOGraphicsAccelerator2
 *                    - probe/start/stop/free
 *                    - setProperty:, newUserClient:type:
 *                    - getStampMemory:, newEventMachine:
 *                  NVGraphicsDeviceControl : IOGraphicsDevice
 *                    - vendor_doDeviceAttribute:
 *
 * The accelerator is the one crate whose "shim" is a C++ object with vtable
 * overrides, so the ABI takes a callback table (nv_accel_port) rather than
 * exposing IOKit.  Every callback maps 1:1 to AcceleratorPort (ports.rs:283).
 */

#ifndef NV_ACCEL_H
#define NV_ACCEL_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_ACCEL_ABI_VERSION 1u

/* IOReturn subset nvaccel models (ports::IoReturn). */
typedef enum nv_accel_return {
    NV_ACCEL_SUCCESS = 0,
    NV_ACCEL_NOT_READY = 1,
    NV_ACCEL_BUSY = 2,
    NV_ACCEL_UNSUPPORTED = 3,
    NV_ACCEL_UNSUPPORTED_MODE = 4,
    NV_ACCEL_BAD_ARGUMENT = 5,
    NV_ACCEL_NOT_PERMITTED = 6,
    NV_ACCEL_NO_DEVICE = 7,
    NV_ACCEL_NO_MEMORY = 8,
    NV_ACCEL_IO_ERROR = 9,
    NV_ACCEL_ERROR = 10
} nv_accel_return;

/* PropertyValue subset published through setProperty. */
typedef enum nv_accel_prop_kind {
    NV_ACCEL_PROP_BOOL = 0,
    NV_ACCEL_PROP_U32 = 1,
    NV_ACCEL_PROP_U64 = 2,
    NV_ACCEL_PROP_BYTES = 3,
    NV_ACCEL_PROP_STRING = 4
} nv_accel_prop_kind;

typedef struct nv_accel_property {
    const char *key;
    uint32_t kind;      /* nv_accel_prop_kind */
    uint32_t reserved;
    uint64_t number;
    const uint8_t *bytes;
    size_t bytes_len;
} nv_accel_property;

/* Service selector for read_number/read_flag (ports::Service). */
typedef enum nv_accel_service {
    NV_ACCEL_SERVICE_GSP = 0,
    NV_ACCEL_SERVICE_FRAMEBUFFER = 1,
    NV_ACCEL_SERVICE_DISPLAY = 2,
    NV_ACCEL_SERVICE_PROVIDER = 3
} nv_accel_service;

/* StampRegion / RingProgress / VblankClient / StampClient / FlipCopy. */
typedef struct nv_accel_stamp_region {
    uint64_t bar1_offset;
    uint64_t gpu_va;
    uint64_t bytes;
} nv_accel_stamp_region;

typedef struct nv_accel_ring_progress {
    uint32_t gr_submitted;
    uint32_t gr_done;
    uint32_t ce_submitted;
    uint32_t ce_done;
} nv_accel_ring_progress;

typedef struct nv_accel_vblank_client {
    uint64_t function;
    uint64_t reference;
} nv_accel_vblank_client;

typedef struct nv_accel_stamp_client {
    uint64_t function;
    uint64_t reference;
} nv_accel_stamp_client;

/* ports::FlipCopy (the nvgsp-flip-copy request). */
typedef struct nv_accel_flip_copy {
    uint32_t version;      /* only 1 is accepted */
    uint32_t rows;
    uint64_t src;          /* IOMemoryDescriptor *, opaque */
    uint64_t src_offset;
    uint32_t src_row_bytes;
    uint32_t width_bytes;
    uint64_t dst_bus;
    uint32_t dst_row_bytes;
    uint32_t reserved;
} nv_accel_flip_copy;

/* AcceleratorPort: exactly ports::AcceleratorPort. */
typedef struct nv_accel_port {
    void *ctx;
    int32_t (*start)(void *ctx, uint64_t provider);
    void (*stop)(void *ctx);
    void (*publish)(void *ctx, const nv_accel_property *property);
    void (*remove)(void *ctx, const char *key);
    int32_t (*register_vblank)(void *ctx, const nv_accel_vblank_client *client);
    int32_t (*unregister_vblank)(void *ctx, const nv_accel_vblank_client *client);
    int32_t (*register_stamp)(void *ctx, const nv_accel_stamp_client *client);
    int32_t (*submit_flip)(void *ctx, const nv_accel_flip_copy *flip);
    int32_t (*read_number)(void *ctx, uint32_t service, const char *key,
                           uint64_t *out_value); /* 1 = present */
    int32_t (*read_flag)(void *ctx, uint32_t service, const char *key,
                         uint32_t *out_value);   /* 1 = present */
    int32_t (*read_nvram_flag)(void *ctx, const char *key,
                               uint32_t *out_value); /* 1 = present */
    int32_t (*ring_progress)(void *ctx, nv_accel_ring_progress *out);
    int32_t (*stamp_region)(void *ctx, nv_accel_stamp_region *out);
    int32_t (*boot_hold_release)(void *ctx);
    int32_t (*gamma_set)(void *ctx, const uint16_t *rgb, uint32_t count);
    /* nvgsp-agdc-711 override bytes; NV_ERR_NO_SPACE with *out_len set. */
    int32_t (*agdc_override)(void *ctx, uint32_t sub, nv_buf out,
                             uint64_t *out_len);
} nv_accel_port;

/* StartInputs + the two booleans start() needs. */
typedef struct nv_accel_start_inputs {
    nv_abi hdr;
    uint64_t provider;          /* ServiceToken */
    const char *version;        /* KEXT_BUNDLE_VERSION */
    uint32_t native_allowed;    /* nvaccel-native != "0" */
    uint32_t agdc_allowed;
    uint32_t display_machine_started;
    uint32_t has_stamp_region;
    nv_accel_stamp_region stamp_region;
} nv_accel_start_inputs;

typedef struct nv_accel_start_result {
    nv_abi hdr;
    uint32_t outcome; /* 0 started, 1 no locks, 2 no stamp memory, 3 family failed */
    uint32_t reserved;
} nv_accel_start_result;

/* gate::Observation / Action. */
typedef struct nv_accel_observation {
    nv_abi hdr;
    uint32_t phase;        /* NVGspControl-post-init-phase */
    uint32_t ready;
    uint32_t gr_persistent;
    uint32_t reserved;
} nv_accel_observation;

/* Action: 0 disabled, 1 poll now, 2 sleep until, 3 send go (attempt),
 * 4 go timed out (attempt), 5 wait go (attempt), 6 started, 7 give up. */
typedef struct nv_accel_action {
    nv_abi hdr;
    uint32_t kind;
    uint32_t attempt;
    uint32_t failure;      /* GateFailure when kind == 7 */
    uint32_t reserved;
    uint64_t deadline_ns;  /* kind == 2 */
} nv_accel_action;

typedef struct nv_accel_launch nv_accel_launch;
typedef struct nv_accel_crash_guard nv_accel_crash_guard;

/* AGDC inputs. */
typedef struct nv_accel_gpu_ids {
    uint16_t vendor;
    uint16_t device;
} nv_accel_gpu_ids;

typedef struct nv_accel_framebuffers {
    uint32_t count;
    uint64_t provider;
    uint64_t fbs[2];
} nv_accel_framebuffers;

typedef struct nv_accel_pipe711 {
    uint32_t framebuffers;
    uint32_t mode_width;
    uint32_t mode_height;
    uint32_t reserved;
} nv_accel_pipe711;

/* A queued flip (flip::PendingFlip). */
typedef struct nv_accel_pending_flip {
    uint64_t transaction;  /* IOAccelDisplayPipeTransaction2 * */
    uint64_t descriptor;   /* IOMemoryDescriptor * */
    uint64_t row_bytes;
    uint64_t size;
    uint32_t format;
    uint32_t ring_wait;
    uint32_t gr_target;
    uint32_t ce_target;
} nv_accel_pending_flip;

typedef struct nv_accel_queue_result {
    nv_abi hdr;
    uint32_t dropped;          /* a queued flip was replaced */
    uint32_t started_interval;
    nv_accel_pending_flip dropped_flip;
} nv_accel_queue_result;

/* Presenter summary: the values statsPublish reads plus the copy totals.
 * The 256-entry rings are read separately with presenter_rings. */
typedef struct nv_accel_presenter_stats {
    nv_abi hdr;
    uint64_t submits;
    uint64_t copies;          /* PacingStats::copies */
    uint64_t pipe_copies;     /* Presenter::copies */
    uint64_t copy_ns;
    uint64_t skipped;
    uint64_t empty;
    uint64_t render_waits;
    uint64_t async_flips;
    uint64_t ce_flips;
    uint64_t ce_fails;
    uint64_t late20;
    uint64_t late33;
    uint64_t submit_avg_ns;
    uint64_t submit_max_ns;
    uint64_t interval_avg_ns;
    uint64_t interval_max_ns;
    uint64_t latency_avg_ns;
    uint64_t latency_max_ns;
    uint64_t gamma_sets;
    uint64_t gamma_fails;
    uint32_t vblank_waits;
    uint32_t vblank_timeouts;
} nv_accel_presenter_stats;

/* StampBook reports (stamp.rs). */
typedef struct nv_accel_observe_report {
    nv_abi hdr;
    uint32_t moved[2];
    uint32_t busy_done;
    uint32_t reserved;
} nv_accel_observe_report;

typedef struct nv_accel_retire_report {
    nv_abi hdr;
    uint32_t resolved_by_gpu[2];
    uint32_t has_write[2];
    uint32_t writes[2];
    uint32_t canceled_completions;
} nv_accel_retire_report;

/* Watchdog: kind 0 not due, 1 delayed, 2 forced (values are the floor). */
typedef struct nv_accel_watchdog_result {
    nv_abi hdr;
    uint32_t kind;
    uint32_t values[2];
} nv_accel_watchdog_result;

typedef struct nv_accel_flip_queue nv_accel_flip_queue;
typedef struct nv_accel_presenter nv_accel_presenter;
typedef struct nv_accel_stamp_book nv_accel_stamp_book;

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_accel_abi_info(nv_abi *out);
NV_API int32_t nv_accel_function_count(void);

/* gate::start(): the port performs every IOKit step. */
NV_API int32_t nv_accel_start(const nv_accel_port *port,
                              const nv_accel_start_inputs *inputs,
                              uint32_t locks_ok, uint32_t stamp_buffer_ok,
                              nv_accel_start_result *out);

/* gate::LaunchSequence: new/step/on_go/failure/destroy. */
NV_API int32_t nv_accel_launch_create(uint32_t enabled, nv_accel_launch **out);
NV_API int32_t nv_accel_launch_destroy(nv_accel_launch *seq);
NV_API int32_t nv_accel_launch_step(nv_accel_launch *seq, uint64_t now_ns,
                                    const nv_accel_observation *obs,
                                    nv_accel_action *out);
NV_API int32_t nv_accel_launch_on_go(nv_accel_launch *seq, uint64_t now_ns,
                                     uint32_t ok, nv_accel_action *out);
NV_API int32_t nv_accel_launch_failure(const nv_accel_launch *seq,
                                       uint32_t *out_failure,
                                       uint32_t *out_started);

/* gate::CrashGuard: new/on_boot/arm/disarm/armed/destroy. */
NV_API int32_t nv_accel_crash_create(uint32_t marker_present,
                                     nv_accel_crash_guard **out);
NV_API int32_t nv_accel_crash_destroy(nv_accel_crash_guard *guard);
NV_API int32_t nv_accel_crash_boot(nv_accel_crash_guard *guard,
                                   uint32_t *out_stale);
NV_API int32_t nv_accel_crash_arm(nv_accel_crash_guard *guard);
NV_API int32_t nv_accel_crash_disarm(nv_accel_crash_guard *guard);
NV_API int32_t nv_accel_crash_armed(const nv_accel_crash_guard *guard,
                                    uint32_t *out_armed);

/* AGDC attribute sizes (VENDOR_INFO 0x2c, GPU_CAPABILITY 0xb0,
 * QUERY_711 0x196c, FRAMEBUFFERS 0xdc, FB_FLAG 0xc). */
NV_API int32_t nv_accel_agdc_size(uint32_t attribute, uint32_t *out_bytes);
NV_API int32_t nv_accel_agdc_vendor_info(const nv_accel_gpu_ids *ids, nv_buf out);
NV_API int32_t nv_accel_agdc_gpu_capability(nv_buf out);
NV_API int32_t nv_accel_agdc_flag_word(nv_buf out);
NV_API int32_t nv_accel_agdc_framebuffers(const nv_accel_framebuffers *set,
                                          nv_buf out);
NV_API int32_t nv_accel_agdc_fb_flag(nv_cbuf input,
                                     const nv_accel_framebuffers *set,
                                     nv_buf out);
/* build_711_sub(): `override_bytes` is the NVGspControl-agdc-711 value or
 * empty.  Returns the bytes written into `out`. */
NV_API int32_t nv_accel_agdc_711(uint32_t sub, const nv_accel_pipe711 *pipe,
                                 nv_cbuf override_bytes,
                                 nv_buf out, uint64_t *out_written);

/* props::lookup(): 1 when the key is in the table, plus its type/disposition. */
NV_API int32_t nv_accel_prop_lookup(const char *key, uint32_t *out_type,
                                    uint32_t *out_disposition);

/* props::publish_start_properties(): the keys start() publishes. */
NV_API int32_t nv_accel_publish_start(const nv_accel_port *port,
                                      const char *version);

/* FlipQueue is a member of Presenter; these wrap it directly. */
NV_API int32_t nv_accel_queue_create(nv_accel_flip_queue **out);
NV_API int32_t nv_accel_queue_destroy(nv_accel_flip_queue *queue);
NV_API int32_t nv_accel_queue_submit(nv_accel_flip_queue *queue,
                                     uint64_t now_ns,
                                     const nv_accel_pending_flip *flip,
                                     nv_accel_queue_result *out);
NV_API int32_t nv_accel_queue_take(nv_accel_flip_queue *queue,
                                   nv_accel_pending_flip *out,
                                   uint32_t *out_present);
NV_API int32_t nv_accel_queue_pending(const nv_accel_flip_queue *queue,
                                      uint64_t now_ns, uint32_t *out_complete);

/* Presenter: the pipe's publishing half (statsPublish). */
NV_API int32_t nv_accel_presenter_create(nv_accel_presenter **out);
NV_API int32_t nv_accel_presenter_destroy(nv_accel_presenter *presenter);
/* kind 0 submit, 1 presented (format), 2 empty, 3 render wait, 4 gamma. */
NV_API int32_t nv_accel_presenter_note(nv_accel_presenter *presenter,
                                       uint32_t kind, uint64_t now_ns,
                                       uint32_t format, uint32_t gamma_result);
NV_API int32_t nv_accel_presenter_pending(const nv_accel_presenter *presenter,
                                          uint64_t now_ns,
                                          uint32_t *out_complete);
NV_API int32_t nv_accel_presenter_report(const nv_accel_presenter *presenter,
                                         nv_accel_presenter_stats *out);
/* Interval and latency rings as 256 x 4 little-endian bytes each. */
NV_API int32_t nv_accel_presenter_rings(const nv_accel_presenter *presenter,
                                        nv_buf interval_bytes,
                                        nv_buf latency_bytes);
NV_API int32_t nv_accel_presenter_publish(const nv_accel_presenter *presenter,
                                          const nv_accel_port *port);

/* StampBook: new/begin/record/observe/retire/watchdog. */
NV_API int32_t nv_accel_stamp_create(nv_accel_stamp_book **out);
NV_API int32_t nv_accel_stamp_destroy(nv_accel_stamp_book *book);
NV_API int32_t nv_accel_stamp_begin(nv_accel_stamp_book *book, uint32_t index);
NV_API int32_t nv_accel_stamp_record(nv_accel_stamp_book *book, uint64_t now_ns,
                                     uint32_t index, uint32_t value,
                                     uint32_t accepted);
NV_API int32_t nv_accel_stamp_observe(nv_accel_stamp_book *book,
                                      const uint32_t base[2],
                                      nv_accel_observe_report *out);
NV_API int32_t nv_accel_stamp_retire(nv_accel_stamp_book *book,
                                     const uint32_t done[2],
                                     nv_accel_retire_report *out);
/* `base` is in/out: the watchdog raises it to the floor when it forces. */
NV_API int32_t nv_accel_stamp_watchdog(nv_accel_stamp_book *book,
                                       uint64_t now_ns, uint32_t out_of_work,
                                       uint32_t base[2],
                                       uint32_t has_assigned,
                                       const uint32_t assigned[2],
                                       uint32_t gpu_unavailable,
                                       nv_accel_watchdog_result *out);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_ACCEL_H */
