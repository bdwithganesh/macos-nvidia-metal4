/*
 * nv_gsp_control.h - nvgsp-gsp: GSP 615 control/RPC wire codec.
 *
 * Rust crate:  crates/nvgsp-gsp   (#![no_std] + alloc, depends on nothing)
 * Source of truth: NVGspCore/{NVGspControlAbi615,NVGspInit,NVGspInitAbi,
 *                  NVGspInitQueueReset,NVGspRegistry,NVGspGmcInit}.hpp and
 *                  NVGspControl/NVGspControl.cpp (userRpcImpl, enqueueRpc,
 *                  pollStatusLocked, dpAuxRead) plus NVGspControlUserClient.cpp
 * Shim entry points:
 *   NVGspControl::start()/executeBoot()/pollStatusLocked()  (IOService)
 *   IOAccelNVGspUserClient::externalMethod()                 (IOUserClient)
 *
 * The crate allocates for its Vec-returning helpers; this ABI never does.
 * Where the Rust helper returns `Vec<u8>`, the shim wrapper writes into the
 * caller's nv_buf and reports the needed size on NV_ERR_NO_SPACE.
 */

#ifndef NV_GSP_CONTROL_H
#define NV_GSP_CONTROL_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_GSP_CONTROL_ABI_VERSION 1u

#define NV_GSP_CONTROL_HEADER_BYTES 40u
#define NV_GSP_CONTROL_RPC_HEADER_BYTES 32u
#define NV_GSP_CONTROL_ELEMENT_HEADER_BYTES 24u
#define NV_GSP_CONTROL_RECORD_TO_CONTROL 56u
#define NV_GSP_CONTROL_MAX_PARAMS 3860u   /* 3900 - 40 */
#define NV_GSP_CONTROL_MAX_RPC_RECORD 3900u
#define NV_GSP_CONTROL_MAX_ELEMENTS 16u

/* ControlHeader615 (40 bytes), NVGspControlAbi615.hpp:30. */
typedef struct nv_gsp_control_header {
    uint32_t client;
    uint32_t object;
    uint32_t command;
    uint32_t status;
    uint32_t params_bytes;
    uint32_t rpc_flags;
    uint32_t control_flags;
    uint32_t access_right;
    uint64_t reserved;
} nv_gsp_control_header;

/* Status: nvgsp_gsp::error::Status, the four result words with C++ precedence. */
typedef struct nv_gsp_control_status {
    uint32_t rpc;
    uint32_t private_result;
    uint32_t control;
    uint32_t rpc_flags;
} nv_gsp_control_status;

/* ExpectedControl: what a reply must echo. */
typedef struct nv_gsp_control_expected {
    nv_abi hdr;
    uint32_t client;
    uint32_t object;
    uint32_t command;
    uint32_t params_bytes;
    uint8_t reserved0[8];
} nv_gsp_control_expected;

typedef struct nv_gsp_control_reply {
    nv_abi hdr;
    nv_gsp_control_header header;
    uint32_t rpc_result;
    uint32_t private_result;
    nv_range params;     /* relative to the record buffer passed in */
    nv_gsp_control_status status;
    uint8_t successful;  /* 1 = every result word and rpcFlags is zero */
    uint8_t reserved0[7];
} nv_gsp_control_reply;

/* msgq v2 header, 32 bytes (NVGspInitAbi.hpp:65-69). */
typedef struct nv_gsp_control_msgq_v2 {
    nv_abi hdr;
    uint32_t version;
    uint32_t size;
    uint32_t msg_size;
    uint32_t msg_count;
    uint32_t write_ptr;
    uint32_t rx_head;
    uint32_t entry_off;
    uint32_t reserved;
} nv_gsp_control_msgq_v2;

/* EnqueuePlan (NVGspInit.hpp:218-254). */
typedef struct nv_gsp_control_enqueue {
    nv_abi hdr;
    uint32_t first_slot;   /* first slot of the record */
    uint32_t elements;     /* slots spanned */
    uint32_t write_before; /* monotonic index before */
    uint32_t write_after;  /* monotonic index the queue should publish */
} nv_gsp_control_enqueue;

/* StatusHeaderView::from_v2 result. */
typedef struct nv_gsp_control_status_view {
    nv_abi hdr;
    uint32_t rx_head;
    uint32_t status_read_ptr;
    uint32_t linked;   /* 1 = producer linked */
    uint32_t reserved;
} nv_gsp_control_link_state;

/* GspQueueElementHeader (24 bytes), NVGspInitAbi.hpp:73-80. */
typedef struct nv_gsp_control_element {
    nv_abi hdr;
    uint32_t owner;
    uint32_t type;
    uint32_t size;
    uint32_t flags;
    uint32_t status;
    uint32_t reserved;
} nv_gsp_control_element;

/* DP AUX params block, 48 bytes (NVGspControl.cpp:6755). */
typedef struct nv_gsp_control_aux_params {
    nv_abi hdr;
    uint32_t display_id;
    uint32_t command;
    uint32_t address;
    uint32_t size;
    uint8_t data[16];
    uint8_t reserved0[8];
} nv_gsp_control_aux_params;

typedef struct nv_gsp_control_aux_reply {
    nv_abi hdr;
    uint32_t status;      /* RM status word */
    uint32_t bytes_done;  /* reply bytes done */
    uint32_t reply;       /* reply code */
    uint8_t data[16];
    uint8_t reserved0[4];
} nv_gsp_control_aux_reply;

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_gsp_control_abi_info(nv_abi *out);
NV_API int32_t nv_gsp_control_function_count(void);

/* build_control_into(): [40-byte header][params] into `out`. */
NV_API int32_t nv_gsp_control_build(uint32_t client, uint32_t object,
                                    uint32_t command, nv_cbuf params,
                                    nv_buf out, uint64_t *out_written);

/* decode_control_reply(): parses one status-queue record. */
NV_API int32_t nv_gsp_control_decode_reply(nv_cbuf record,
                                           const nv_gsp_control_expected *expected,
                                           nv_gsp_control_reply *out);

/* MsgqV2Header::production()/write_into(): 32-byte header. */
NV_API int32_t nv_gsp_control_msgq_write(uint32_t write_ptr, uint32_t rx_head,
                                         nv_buf out, uint64_t *out_written);

/* MsgqV2Header::parse(). */
NV_API int32_t nv_gsp_control_msgq_parse(nv_cbuf bytes,
                                         nv_gsp_control_msgq_v2 *out);

/* StatusHeaderView::from_v2() + is_linked(). */
NV_API int32_t nv_gsp_control_status_view(const nv_gsp_control_msgq_v2 *v2,
                                          uint32_t rx_head,
                                          uint32_t status_read_ptr,
                                          nv_gsp_control_link_state *out);

/* plan_enqueue(): admission + slot math for one record. */
NV_API int32_t nv_gsp_control_enqueue_plan(uint32_t write, uint32_t tail,
                                           uint64_t record_bytes,
                                           nv_gsp_control_enqueue *out);

/* CommandQueue::plan()/commit() composition: `write` is the queue's current
 * write pointer; the returned plan carries the next one. */
NV_API int32_t nv_gsp_control_queue_plan(uint32_t write, uint32_t tx_tail,
                                         uint64_t record_bytes,
                                         nv_gsp_control_enqueue *out);

/* write_record(): copies `record` into `queue` at `plan.slot`. */
NV_API int32_t nv_gsp_control_queue_write(const nv_gsp_control_enqueue *plan,
                                          nv_cbuf record, nv_buf queue);

/* status_entry_offset(slot). */
NV_API int32_t nv_gsp_control_status_entry(uint32_t slot, uint64_t *out_offset);

/* publish_status_read(): returns the new current/requested pair. */
NV_API int32_t nv_gsp_control_publish_status_read(uint32_t current,
                                                  uint32_t requested,
                                                  uint32_t *out_current,
                                                  uint32_t *out_requested);

/* build_rpc_record(): [RPC header][payload], 32-byte header. */
NV_API int32_t nv_gsp_control_record_build_rpc(uint32_t function,
                                               uint32_t sequence,
                                               nv_cbuf payload,
                                               nv_buf out,
                                               uint64_t *out_written);

/* build_control_record(): [RPC header][control record]. */
NV_API int32_t nv_gsp_control_record_build_control(uint32_t sequence,
                                                   nv_cbuf control,
                                                   nv_buf out,
                                                   uint64_t *out_written);

/* parse_element(). */
NV_API int32_t nv_gsp_control_element_parse(nv_cbuf bytes,
                                            nv_gsp_control_element *out);

/* build_registry(): parses the `key=value;` spec into the packed table. */
NV_API int32_t nv_gsp_control_registry_build(nv_cbuf spec, uint32_t capacity,
                                             nv_buf out, uint64_t *out_written);

/* encode_nvkv(): registry table -> NVKV byte stream. */
NV_API int32_t nv_gsp_control_registry_nvkv(nv_cbuf table, uint32_t capacity,
                                            nv_buf out, uint64_t *out_written);

/* RpcSequencer::next_sequence() over a caller-owned counter. */
NV_API int32_t nv_gsp_control_sequence_next(uint32_t *counter, uint32_t *out_seq);

/* init_queue_reset_state() (NVGspInitQueueReset.hpp). */
NV_API int32_t nv_gsp_control_init_queue_reset(uint64_t deadline, uint64_t now,
                                               uint32_t read, uint32_t write,
                                               uint32_t *out_state);

/* DpAuxParams::read()/i2c_read()/i2c_write_mot(), then to_bytes(). */
NV_API int32_t nv_gsp_control_aux_read(uint32_t display_id, uint32_t address,
                                       uint8_t len, uint32_t command,
                                       nv_buf out, uint64_t *out_written,
                                       nv_gsp_control_aux_params *out_params);

/* decode_dp_aux_reply(): 48-byte reply from the status queue. */
NV_API int32_t nv_gsp_control_aux_reply_decode(nv_cbuf record,
                                               nv_gsp_control_aux_reply *out);

/* diagnostic_request_615(): admission predicate for a lifecycle/diagnostic RPC.
 * Returns 1 when the function/payload/class set is whitelisted, 0 otherwise,
 * NV_ERR_BAD_ARGUMENT only for a null buffer with a non-zero length. */
NV_API int32_t nv_gsp_control_diagnostic_request(uint32_t function,
                                                 nv_cbuf payload,
                                                 nv_cbuf classes);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_GSP_CONTROL_H */
