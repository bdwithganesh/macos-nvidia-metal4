/*
 * nv_gsp_fifo.h - nvgsp-fifo: GPFIFO rings, fences and ordered stamps.
 *
 * Rust crate:  crates/nvgsp-fifo   (#![forbid(unsafe_code)]; currently builds
 *              with std - it uses std::error::Error and Vec.  See
 *              docs/SHIMS.md 7.2.)
 * Source of truth: NVGspControl.cpp (submitRing/submitSegments, waitFence,
 *                  stall tracking, stampAdvanceLocked), NVGspExec.hpp
 * Shim entry points: NVGspControl::submitGr/submitGrAsync/waitGrFence/
 *                  waitFence/flipWindow (selectors 5/6/17/18/21/29/31) and
 *                  NVAccelerator's stamp poller.
 *
 * All blocking is inverted: Rust decides, the shim performs the MMIO/sleep.
 * That is why the wait entry points take a callback table rather than a
 * timeout alone.
 */

#ifndef NV_GSP_FIFO_H
#define NV_GSP_FIFO_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_GSP_FIFO_ABI_VERSION 1u

#define NV_GSP_FIFO_PB_SLOT_BYTES 256u
#define NV_GSP_FIFO_ENTRY_COUNT 512u
#define NV_GSP_FIFO_MAX_OUTSTANDING 384u
#define NV_GSP_FIFO_EXEC_MAX_SEGMENTS 64u
#define NV_GSP_FIFO_MAX_SEGMENT_TAIL_WORDS 15u
#define NV_GSP_FIFO_STAMP_QUEUE_CAPACITY 4096u
#define NV_GSP_FIFO_STAMP_SHARED_SLOT 0xffffu

/* RingRole: which engine the ring serves. */
typedef enum nv_gsp_fifo_role {
    NV_GSP_FIFO_ROLE_GR = 0,
    NV_GSP_FIFO_ROLE_CE = 1
} nv_gsp_fifo_role;

/* Engine selector for waits (0 GR, 1 CE). */
typedef enum nv_gsp_fifo_engine {
    NV_GSP_FIFO_ENGINE_GR = 0,
    NV_GSP_FIFO_ENGINE_CE = 1
} nv_gsp_fifo_engine;

/* HostPlan. */
typedef struct nv_gsp_fifo_host_plan {
    nv_abi hdr;
    uint32_t bytes;
    uint32_t slot_bytes;
    uint32_t drain;
    uint32_t wrap;
} nv_gsp_fifo_host_plan;

/* SegmentPlan. */
typedef struct nv_gsp_fifo_segment_plan {
    nv_abi hdr;
    uint32_t drain;
    uint32_t wrap;
} nv_gsp_fifo_segment_plan;

/* Segment (NVGspExec.hpp): one 8-byte GPFIFO entry source. */
typedef struct nv_gsp_fifo_segment {
    uint64_t va;
    uint32_t dwords;
    uint32_t flags; /* EXEC_NO_PREFETCH = 1 */
} nv_gsp_fifo_segment;

/* GpEntry encode/decode result. */
typedef struct nv_gsp_fifo_gp_entry {
    nv_abi hdr;
    uint32_t words[2];
    uint64_t va;
    uint32_t dwords;
    uint32_t flags;
    uint32_t sync_wait;
    uint32_t reserved;
} nv_gsp_fifo_gp_entry;

/* HostBatch: fence tail + GP entry built for one submitRing call. */
typedef struct nv_gsp_fifo_host_batch {
    nv_abi hdr;
    uint32_t tail[8];
    uint32_t tail_words;
    uint32_t slot_bytes;
    uint64_t tail_va;
    nv_gsp_fifo_segment entry;
} nv_gsp_fifo_host_batch;

/* SegmentBatch, flattened into caller storage. */
typedef struct nv_gsp_fifo_segment_batch {
    nv_abi hdr;
    uint32_t tail_words[NV_GSP_FIFO_MAX_SEGMENT_TAIL_WORDS];
    uint32_t tail_count;
    uint32_t prologue_present;
    uint64_t prologue_va;
    nv_gsp_fifo_segment entries[NV_GSP_FIFO_EXEC_MAX_SEGMENTS + 2];
    uint32_t entry_count;
    uint32_t reserved;
} nv_gsp_fifo_segment_batch;

/* FenceOutcome. */
typedef struct nv_gsp_fifo_fence_outcome {
    nv_abi hdr;
    uint32_t reached;
    uint32_t completed;
    uint32_t sem_read_ok;
    uint32_t used_us;
    uint32_t sleeps;
    uint32_t wakes;
    uint64_t elapsed_us;
    uint32_t note;              /* NoteKind: 0 none, 1 note, 2 transition */
    uint32_t capture_due;
    uint32_t advance_stamps;
    uint32_t outstanding_cleared;
    uint32_t recovery;          /* 1 = a Recovery was produced */
    uint32_t recovery_engine;
    uint64_t recovery_since_us;
} nv_gsp_fifo_fence_outcome;

/* Wait I/O callbacks.  `now_us` is a monotonic microsecond clock; `read_sem`
 * returns non-zero on success; `sleep_us` may block. */
typedef struct nv_gsp_fifo_wait_io {
    void *ctx;
    uint64_t (*now_us)(void *ctx);
    void (*delay_us)(void *ctx, uint32_t us);
    void (*sleep_us)(void *ctx, uint32_t us);
    /* read_fence(): non-zero on success (0 = the semaphore read failed). */
    int32_t (*read_sem)(void *ctx, uint32_t engine, uint32_t *out_value);
} nv_gsp_fifo_wait_io;

/* PendingStamp (stamp.rs). */
typedef struct nv_gsp_fifo_stamp {
    uint32_t value;
    uint32_t seq;
    uint32_t offset;
    uint32_t serial;
    uint16_t slot;
    uint16_t reserved0;
    uint32_t reserved1;
} nv_gsp_fifo_stamp;

/* AdvanceReport. */
typedef struct nv_gsp_fifo_stamp_advance {
    nv_abi hdr;
    uint32_t moved;
    uint32_t advanced;
    uint32_t written;
    uint32_t pending;
} nv_gsp_fifo_stamp_report;

/* StampFence/StampSink callbacks. */
typedef struct nv_gsp_fifo_stamp_io {
    void *ctx;
    /* 0 = Sem(value in *out_value), 1 = Complete, 2 = Unreadable, 3 = NoRing */
    int32_t (*state_for)(void *ctx, const nv_gsp_fifo_stamp *stamp,
                         uint32_t *out_value);
    /* write_stamp(offset, value) */
    int32_t (*write_stamp)(void *ctx, uint32_t offset, uint32_t value);
} nv_gsp_fifo_stamp_io;

typedef struct nv_gsp_fifo_ring nv_gsp_fifo_ring;
typedef struct nv_gsp_fifo_scheduler nv_gsp_fifo_scheduler;
typedef struct nv_gsp_fifo_stamp_queue nv_gsp_fifo_stamp_queue;

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_gsp_fifo_abi_info(nv_abi *out);
NV_API int32_t nv_gsp_fifo_function_count(void);

/* GpEntry::encode()/decode(). */
NV_API int32_t nv_gsp_fifo_entry_encode(uint64_t va, uint32_t dwords,
                                        uint32_t flags, uint32_t out_words[2]);
NV_API int32_t nv_gsp_fifo_entry_decode(const uint32_t words[2],
                                        nv_gsp_fifo_gp_entry *out);
NV_API int32_t nv_gsp_fifo_segment_valid(uint64_t va, uint32_t dwords,
                                         uint32_t flags);

/* SemRelease::wfi()/no_wfi() and GpuStamp::new()/words(). */
NV_API int32_t nv_gsp_fifo_tail_sem(uint64_t sem_va, uint32_t seq, int wfi,
                                    uint32_t out_words[8]);
NV_API int32_t nv_gsp_fifo_tail_stamp(uint64_t stamp_va, uint32_t value,
                                      uint32_t out_words[6]);
/* segment_tail(): coherence prologue + optional stamp + fence. */
NV_API int32_t nv_gsp_fifo_tail_segment(int coherent, int wfi, int has_stamp,
                                        uint64_t stamp_va, uint32_t stamp_value,
                                        uint64_t sem_va, uint32_t seq,
                                        uint32_t *out_words,
                                        uint32_t cap, uint32_t *out_count);

/* Ring::new()/drop.  pb_bytes is the pushbuffer size, pb_va/sem_va its VAs. */
NV_API int32_t nv_gsp_fifo_ring_create(uint32_t role, uint32_t pb_bytes,
                                       uint64_t pb_va, uint64_t sem_va,
                                       nv_gsp_fifo_ring **out);
NV_API int32_t nv_gsp_fifo_ring_destroy(nv_gsp_fifo_ring *ring);

/* Ring::plan_host_submit()/begin_host_submit()/commit_host_submit(). */
NV_API int32_t nv_gsp_fifo_ring_plan_host(nv_gsp_fifo_ring *ring,
                                          uint32_t count_dwords,
                                          nv_gsp_fifo_host_plan *out);
NV_API int32_t nv_gsp_fifo_ring_begin_host(nv_gsp_fifo_ring *ring,
                                           uint32_t *out_seq);
NV_API int32_t nv_gsp_fifo_ring_commit_host(nv_gsp_fifo_ring *ring,
                                            uint32_t bytes, int async_);
NV_API int32_t nv_gsp_fifo_ring_build_host(const nv_gsp_fifo_ring *ring,
                                           uint32_t count_dwords, uint32_t seq,
                                           nv_gsp_fifo_host_batch *out);

/* Ring::plan_segments()/commit_segments()/build_segment_batch(). */
NV_API int32_t nv_gsp_fifo_ring_plan_segments(nv_gsp_fifo_ring *ring,
                                              uint32_t count,
                                              nv_gsp_fifo_segment_plan *out);
NV_API int32_t nv_gsp_fifo_ring_commit_segments(nv_gsp_fifo_ring *ring,
                                                uint32_t count, int coherent);
NV_API int32_t nv_gsp_fifo_ring_build_segments(nv_gsp_fifo_ring *ring,
                                               const nv_gsp_fifo_segment *segments,
                                               uint32_t count, uint32_t seq,
                                               int coherent, int no_wfi,
                                               int has_stamp, uint64_t stamp_va,
                                               uint32_t stamp_value,
                                               nv_gsp_fifo_segment_batch *out);

/* fence_reached(). */
NV_API int32_t nv_gsp_fifo_fence_reached(uint32_t value, uint32_t seq);

/* RingScheduler::new(gr, ce): either ring may be NULL. */
NV_API int32_t nv_gsp_fifo_scheduler_create(nv_gsp_fifo_ring *gr,
                                            nv_gsp_fifo_ring *ce,
                                            nv_gsp_fifo_scheduler **out);
NV_API int32_t nv_gsp_fifo_scheduler_destroy(nv_gsp_fifo_scheduler *sched);
/* RingScheduler::apply_reset(). */
NV_API int32_t nv_gsp_fifo_scheduler_reset(nv_gsp_fifo_scheduler *sched,
                                           int gr_persistent,
                                           int ce_persistent);
/* RingScheduler::wait_fence().  Drives the Rust loop; `io` supplies time and
 * the semaphore read. */
NV_API int32_t nv_gsp_fifo_scheduler_wait(nv_gsp_fifo_scheduler *sched,
                                          uint32_t engine, uint32_t seq,
                                          uint32_t timeout_us,
                                          const nv_gsp_fifo_wait_io *io,
                                          nv_gsp_fifo_fence_outcome *out);
/* RingScheduler::take_recoveries().  Returns the count; `out` receives up to
 * `cap` (engine, sem, since_us) triples. */
NV_API int32_t nv_gsp_fifo_scheduler_recoveries(nv_gsp_fifo_scheduler *sched,
                                                uint32_t *out_engine,
                                                uint32_t *out_sem,
                                                uint64_t *out_since_us,
                                                uint32_t cap, uint32_t *out_count);
/* RingScheduler::sync_ring_seq(): 1 = GR/CE state was resynced. */
NV_API int32_t nv_gsp_fifo_scheduler_sync(nv_gsp_fifo_scheduler *sched,
                                          int gr, int ce,
                                          const nv_gsp_fifo_wait_io *io,
                                          uint32_t *out_resynced);

/* StampQueue::new()/push()/entry()/reset(). */
NV_API int32_t nv_gsp_fifo_stamp_queue_create(nv_gsp_fifo_stamp_queue **out);
NV_API int32_t nv_gsp_fifo_stamp_queue_destroy(nv_gsp_fifo_stamp_queue *queue);
NV_API int32_t nv_gsp_fifo_stamp_push(nv_gsp_fifo_stamp_queue *queue,
                                      const nv_gsp_fifo_stamp *stamp);
NV_API int32_t nv_gsp_fifo_stamp_entry(const nv_gsp_fifo_stamp_queue *queue,
                                       uint32_t index, nv_gsp_fifo_stamp *out);
NV_API int32_t nv_gsp_fifo_stamp_reset(nv_gsp_fifo_stamp_queue *queue);
/* StampQueue::advance(): drives the ordered CPU stamp writes. */
NV_API int32_t nv_gsp_fifo_stamp_advance(nv_gsp_fifo_stamp_queue *queue,
                                         int enabled,
                                         const nv_gsp_fifo_stamp_io *io,
                                         nv_gsp_fifo_stamp_report *out);
/* select_stamp_mode(): 0 none, 1 GPU, 2 CPU. */
NV_API int32_t nv_gsp_fifo_stamp_mode(int stamp_present, int engine_is_gr,
                                      int any_client_channel, uint32_t queue_len,
                                      uint32_t *out_mode);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_GSP_FIFO_H */
