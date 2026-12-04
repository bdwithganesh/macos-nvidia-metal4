/*
 * nv_gsp_video.h - nvgsp-video: NVDEC/NVENC bitstream and engine logic.
 *
 * Rust crate:  crates/nvgsp-video  (#![cfg_attr(not(test), no_std)],
 *              allocation-free, #![forbid(unsafe_code)])
 * Source of truth: nvdec, nvenc, NVGspCore/NVGspVideo.hpp,
 *                  NVGspCore/NVGspChannel.hpp, NVGspControl.cpp video sections
 * Shim entry points:
 *   kernel: NVGspControl::videoOpen/videoSetup/videoRing/videoMarkDeadLocked
 *   user:   NVVTDecoder's VTVideoDecoderSPI callbacks (start/decode)
 *
 * The decoders are stateful, so the entry points are handle-based.  The handle
 * owns exactly the Rust state struct (H264Decoder / HevcDecoder) plus the
 * derived Layout; the bitstream and picture buffers stay caller-owned DMA.
 */

#ifndef NV_GSP_VIDEO_H
#define NV_GSP_VIDEO_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_GSP_VIDEO_ABI_VERSION 1u

#define NV_GSP_VIDEO_H264_SURFACES 17u
#define NV_GSP_VIDEO_HEVC_SURFACES 16u
#define NV_GSP_VIDEO_MAX_SLICES 4095u
#define NV_GSP_VIDEO_H264_PUSH_WORDS 78u  /* 2 + 2*10 + 2*18 + 8 */
#define NV_GSP_VIDEO_HEVC_PUSH_WORDS 74u  /* 2*16 + 2*(1+16) + 2 + 4 + 2 */
#define NV_GSP_VIDEO_NVENC_PUSH_WORDS 52u /* 2*26 */
#define NV_GSP_VIDEO_PROMOTE_BYTES 560u
#define NV_GSP_VIDEO_CHANNEL_PARAMS_BYTES 368u

/* Addresses of one NVDEC picture buffer set (push.rs Addrs). */
typedef struct nv_gsp_video_addrs {
    nv_abi hdr;
    uint64_t in_va;
    uint64_t coloc_va;
    uint64_t mbhist_va;
    uint64_t history_va;
    uint64_t surface_va[NV_GSP_VIDEO_H264_SURFACES]; /* HEVC uses the first 16 */
    uint32_t subch;
    uint32_t obj_class;
} nv_gsp_video_addrs;

/* NVC9B7 encoder address set (nvenc::h264::Addresses). */
typedef struct nv_gsp_video_nvenc_addrs {
    nv_abi hdr;
    uint64_t setup;
    uint64_t status;
    uint64_t bitstream;
    uint64_t input;
    uint64_t recon;
    uint64_t history;
    uint64_t coloc;
    uint64_t scratch;
    uint64_t mepred;
    uint32_t subchannel;
    uint32_t reserved;
} nv_gsp_video_nvenc_addrs;

/* One Annex B slice: pointer + length, no copy. */
typedef struct nv_gsp_video_slice {
    const uint8_t *data;
    size_t len;
} nv_gsp_video_slice;

/* VideoEngineDesc (NVGspVideo.hpp), field names preserved. */
typedef struct nv_gsp_video_engine {
    nv_abi hdr;
    char name[8];          /* NUL-terminated: "nvdec0", "nvenc0", "ofa0" */
    uint32_t engine_type;  /* NV2080_ENGINE_TYPE_* */
    uint32_t obj_class;    /* NVC9B0 / NVC9B7 / NVC9FA */
    uint32_t eng_desc;     /* ENGDESCRIPTOR of instance 0 */
    uint32_t handle_base;
    uint32_t chid;
    uint32_t reserved;
} nv_gsp_video_engine;

/* Push result. */
typedef struct nv_gsp_video_push {
    nv_abi hdr;
    uint32_t words;      /* method dwords written */
    int32_t surface;     /* picture surface index */
    uint32_t fence;      /* fence value encoded in the stream */
    uint32_t reserved;
} nv_gsp_video_push;

typedef struct nv_gsp_video_h264 nv_gsp_video_h264;
typedef struct nv_gsp_video_hevc nv_gsp_video_hevc;
typedef struct nv_gsp_video_encoder nv_gsp_video_encoder;

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_gsp_video_abi_info(nv_abi *out);
NV_API int32_t nv_gsp_video_function_count(void);

/* Error::c_code(): the exact positive/negative value the C parser returned. */
NV_API int32_t nv_gsp_video_error_code(int32_t nv_status_value);

/* H264Decoder::new()/drop. */
NV_API int32_t nv_gsp_video_h264_create(nv_gsp_video_h264 **out);
NV_API int32_t nv_gsp_video_h264_destroy(nv_gsp_video_h264 *dec);

/* H264Decoder::param_nal(): SPS 7 / PPS 8 in Annex B form. */
NV_API int32_t nv_gsp_video_h264_param_nal(nv_gsp_video_h264 *dec,
                                           nv_cbuf nal);

/* h264 decoder address set (push::Addrs). */
NV_API int32_t nv_gsp_video_h264_set_addrs(nv_gsp_video_h264 *dec,
                                           const nv_gsp_video_addrs *addrs);

/* One frame: begin() -> Stream::begin/slice/end -> push(). `bitstream` is the
 * caller's NVDEC_IN_* DMA block; `slices` must be Annex B NALs of this access
 * unit.  Returns words written, surface index and fence value. */
NV_API int32_t nv_gsp_video_h264_push_frame(nv_gsp_video_h264 *dec,
                                            nv_buf bitstream,
                                            const nv_gsp_video_slice *slices,
                                            uint32_t slice_count,
                                            uint32_t *out_words,
                                            uint32_t words_cap,
                                            nv_gsp_video_push *out);

/* H264Decoder::end(). */
NV_API int32_t nv_gsp_video_h264_end(nv_gsp_video_h264 *dec);

/* The SPS depth gate NVVTDecoder applies at session start: 8 when every SPS is
 * 4:2:0 8-bit, 0 otherwise.  NV_ERR_STATE when no SPS is valid. */
NV_API int32_t nv_gsp_video_h264_depth(const nv_gsp_video_h264 *dec,
                                       uint32_t *out_depth);

/* HevcDecoder::new()/drop/param_nal/set_addrs/push_frame/end. */
NV_API int32_t nv_gsp_video_hevc_create(nv_gsp_video_hevc **out);
NV_API int32_t nv_gsp_video_hevc_destroy(nv_gsp_video_hevc *dec);
NV_API int32_t nv_gsp_video_hevc_param_nal(nv_gsp_video_hevc *dec,
                                           nv_cbuf nal);
NV_API int32_t nv_gsp_video_hevc_set_addrs(nv_gsp_video_hevc *dec,
                                           const nv_gsp_video_addrs *addrs);
NV_API int32_t nv_gsp_video_hevc_push_frame(nv_gsp_video_hevc *dec,
                                            nv_buf bitstream,
                                            const nv_gsp_video_slice *slices,
                                            uint32_t slice_count,
                                            uint32_t *out_words,
                                            uint32_t words_cap,
                                            nv_gsp_video_push *out);
NV_API int32_t nv_gsp_video_hevc_end(nv_gsp_video_hevc *dec);

/* HevcDecoder::sps_depth(): 8 or 10 for HEVC Main/Main10, 0 = refused. */
NV_API int32_t nv_gsp_video_hevc_depth(const nv_gsp_video_hevc *dec,
                                       uint32_t *out_depth);

/* engine::video_engine(index) / VIDEO_ENGINES[]: 0 NVDEC0, 1 NVENC0, 2 OFA0. */
NV_API int32_t nv_gsp_video_engine_descriptor(uint32_t index,
                                              nv_gsp_video_engine *out);

/* engine::build_channel_alloc_params(): 368-byte payload (RM fills the rest). */
NV_API int32_t nv_gsp_video_channel_params(uint32_t vaspace_handle,
                                           uint32_t userd_memory_handle,
                                           uint64_t gp_fifo_offset,
                                           uint32_t gp_fifo_entries,
                                           uint32_t engine_type,
                                           nv_buf out, uint64_t *out_written);

/* engine::build_falcon_promote(): 560-byte PROMOTE_CTX payload. */
NV_API int32_t nv_gsp_video_falcon_promote(uint32_t engine_type,
                                           uint32_t h_client, uint32_t chid,
                                           uint32_t h_channel, uint64_t phys,
                                           uint64_t va, uint64_t size,
                                           uint32_t variant,
                                           nv_buf out, uint64_t *out_written);

/* engine::build_video_object_params(): 12-byte object allocation payload. */
NV_API int32_t nv_gsp_video_object_params(uint32_t engine_instance,
                                          nv_buf out, uint64_t *out_written);

/* engine::find_runlist(): DEVICE_INFO2 walk; NV_ERR_NOT_FOUND when absent. */
NV_API int32_t nv_gsp_video_find_runlist(const uint32_t *rows, uint32_t row_count,
                                         uint32_t dev_type, uint32_t inst,
                                         uint32_t *out_runlist);

/* engine::chram_entry()/runlist_token(). */
NV_API int32_t nv_gsp_video_chram_entry(uint32_t chcfg, uint32_t chid,
                                        uint32_t *out_entry);
NV_API int32_t nv_gsp_video_runlist_token(uint32_t dbcfg, uint32_t chid,
                                          uint32_t *out_token);

/* engine::build_video_sem_release(): 8-word semaphore release. */
NV_API int32_t nv_gsp_video_sem_release(uint64_t sem_va, uint32_t value,
                                        uint32_t out_words[8]);

/* NVC9B7 encoder: layout_init() + setup_init() + headers() + push(). */
NV_API int32_t nv_gsp_video_encoder_create(nv_gsp_video_encoder **out);
NV_API int32_t nv_gsp_video_encoder_destroy(nv_gsp_video_encoder *enc);
NV_API int32_t nv_gsp_video_encoder_configure(nv_gsp_video_encoder *enc,
                                              uint32_t width, uint32_t height,
                                              uint32_t qp, uint32_t fps,
                                              uint32_t ipcm,
                                              uint32_t block_height);
/* 512-byte picture setup + method stream for one frame. */
NV_API int32_t nv_gsp_video_encoder_push(nv_gsp_video_encoder *enc,
                                         uint32_t picture, uint32_t fence,
                                         const nv_gsp_video_nvenc_addrs *addrs,
                                         uint32_t skip,
                                         nv_buf out_words, uint32_t words_cap,
                                         uint32_t *out_count);
/* nvenc::h264::result(): (bytes written, slices) from the status block. */
NV_API int32_t nv_gsp_video_encoder_result(const uint8_t *status,
                                           size_t status_len,
                                           uint32_t picture,
                                           const uint8_t *bitstream,
                                           size_t bitstream_len,
                                           uint32_t *out_bytes,
                                           uint32_t *out_slices);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_GSP_VIDEO_H */
