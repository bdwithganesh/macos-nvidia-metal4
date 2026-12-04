//! The bitstream-to-NVDEC hand-off: buffer geometry, the picture plan, the
//! selector arguments and the engine trait.
//!
//! Sources: `NVVTDecoder.cpp:46-165` (`allocate`, `configure`,
//! `configureHevc`, `ceDetile`, `execute`), `nvdec/nvdec_h264.h:97-126`
//! (`NVDEC_IN_*`, `nvdec_h264_addrs`) and `nvdec/nvdec_hevc.h:49-68`
//! (`nvdec_hevc_layout`, `nvdec_hevc_addrs`).
//!
//! # The client
//!
//! One user client of `NVAccelerator` (type `'NVGP'` = `0x4E564750`) or, when
//! that fails, of `NVGspControl` (type 0). Then, on selector 45 (`control`):
//!
//! | op | meaning |
//! |---|---|
//! | 3 | open the owned NVDEC client; `kIOReturnBusy` while all slots are taken |
//! | 4 | open `NVDEC0` |
//! | 5 | submit `{push_va, words}`, the push releases the fence at `input + 0x500` |
//! | 6 | CE detile one surface window into the locked pixel buffer |
//! | 1 | close the client |
//!
//! and on selector 47 (`buffer`): op 0 allocates `{0, bytes}` → `{slot, va,
//! size}`, op 1 frees `{1, slot}`. Handles are stored as `slot + 1`, so a handle
//! of 0 means "not allocated" — the plug-in's `surfaces.handle` test.
//!
//! # The buffers
//!
//! | buffer | size | content |
//! |---|---|---|
//! | input | 4 MiB | picture setup (0x0), status (0x400), fence (0x500), slice table (0x1000), bitstream (0x8000) |
//! | push | 64 KiB | 66 dwords per H.264 picture, 74 per HEVC picture |
//! | aux | coloc + mbhist + history, each 64 KiB-aligned | decoder scratch |
//! | surfaces | `stride * 17` | 17 `nvdec_h264_surface` blocks, `stride` = 64 KiB-aligned `surface_bytes` |
//!
//! HEVC replaces the last two rows: aux is
//! `align64k(coloc) + align64k(filter) + 5 MiB misc` and there are 16 surfaces
//! (`NVDEC_HEVC_SURFACES`).
//!
//! The VA hints `0x2b80000000` (aux) and `0x2c00000000` (surfaces) are passed
//! to `allocate` in C but the parameter is unnamed there and never used, so the
//! allocator decides; they are kept as [`AUX_VA_HINT`] / [`SURFACE_VA_HINT`] for
//! documentation only and do not appear in [`SurfacePlan`]. `configureHevc`
//! passes `0` for both hints.

use nvgsp_video::h264::{Addrs, Layout, NVDEC_IN_BITSTREAM, NVDEC_IN_SEM, Sps, layout_for};
use nvgsp_video::hevc::{
    self, NVDEC_HEVC_MISC_BYTES, NVDEC_HEVC_SURFACES, Sps as HevcSps, layout_for as hevc_layout_for,
};

use crate::format::SURFACE_COUNT;

/// `4 MiB` — `allocate(input, 4ull << 20, 0)`.
pub const INPUT_BYTES: u64 = 4 << 20;
/// `64 KiB` — `allocate(push, 64ull << 10, 0)`, 16 384 dwords.
pub const PUSH_BYTES: u64 = 64 << 10;
/// Upper bound the C passes to `nvdec_hevc_push` (1024 dwords); the stream
/// needs 74.
pub const PUSH_WORDS_CAP: usize = 1024;
/// `(bytes + 0xffff) & ~0xffff` — every buffer the plug-in allocates.
pub const ALIGNMENT: u64 = 0x1_0000;
/// Unused VA hint for the auxiliary buffers.
pub const AUX_VA_HINT: u64 = 0x2b_8000_0000;
/// Unused VA hint for the surface block.
pub const SURFACE_VA_HINT: u64 = 0x2c_0000_0000;
/// `addrs.obj_class` — NVC9B0.
pub const OBJECT_CLASS: u32 = 0xc9b0;
/// `addrs.subch`.
pub const SUBCHANNEL: u32 = 4;
/// `execute`'s fence timeout: `ns < 2000000000ull`.
pub const FENCE_TIMEOUT_NS: u64 = 2_000_000_000;
/// `execute`'s sleep threshold: `if (ns > 50000)`.
pub const FENCE_SLEEP_THRESHOLD_NS: u64 = 50_000;
/// `execute`'s sleep: `usleep(50)`.
pub const FENCE_SLEEP_US: u32 = 50;
/// `decode`'s sample-size gate: `bytes > input.bytes - NVDEC_IN_BITSTREAM - 32`.
pub const MAX_SAMPLE_BYTES: usize = (INPUT_BYTES - NVDEC_IN_BITSTREAM as u64 - 32) as usize;
/// Surface index limit (`NVDEC_H264_SURFACES`).
pub const SURFACES: usize = SURFACE_COUNT;
/// Surface index limit on the HEVC path (`NVDEC_HEVC_SURFACES`, 16).
pub const HEVC_SURFACES: usize = NVDEC_HEVC_SURFACES;

const _: () = assert!(INPUT_BYTES % ALIGNMENT == 0);
const _: () = assert!(PUSH_BYTES % ALIGNMENT == 0);
const _: () = assert!(MAX_SAMPLE_BYTES == 4_161_504);

/// C: `(bytes + 0xffff) & ~0xffffull`.
pub const fn align_up(bytes: u64) -> u64 {
    (bytes + ALIGNMENT - 1) & !(ALIGNMENT - 1)
}

/// The buffer geometry `configure()` allocates for one H.264 SPS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfacePlan {
    /// `nvdec_h264_layout_for(sps)` — coded size, pitch, `luma_bytes`,
    /// `surface_bytes` and the scratch sizes.
    pub layout: Layout,
    /// `align64k(layout.coloc_bytes)`.
    pub coloc_bytes: u64,
    /// `align64k(layout.mbhist_bytes)`.
    pub mbhist_bytes: u64,
    /// `align64k(layout.history_bytes)`.
    pub history_bytes: u64,
    /// `coloc_bytes + mbhist_bytes + history_bytes` — the whole auxiliary
    /// allocation.
    pub aux_bytes: u64,
    /// `align64k(layout.surface_bytes)` — one surface. Also the `stride` the
    /// detile ops and the `surface_va[i]` walk use.
    pub surface_stride: u64,
    /// `surface_stride * 17`.
    pub surfaces_bytes: u64,
    /// `layout.width * layout.height * 3 / 2` — the pitch-linear scratch for
    /// the CPU detile fallback (`Decoder::linear`).
    pub linear_bytes: usize,
}

/// C: `Decoder::configure` — `nvdec_h264_layout_for` plus the 64 KiB rounding
/// (`NVVTDecoder.cpp:106-121`).
pub fn plan_h264(sps: &Sps) -> SurfacePlan {
    let layout = layout_for(sps);
    let coloc_bytes = align_up(layout.coloc_bytes as u64);
    let mbhist_bytes = align_up(layout.mbhist_bytes as u64);
    let history_bytes = align_up(layout.history_bytes as u64);
    let surface_stride = align_up(layout.surface_bytes as u64);
    let linear_bytes = layout.width as usize * layout.height as usize * 3 / 2;
    SurfacePlan {
        layout,
        coloc_bytes,
        mbhist_bytes,
        history_bytes,
        aux_bytes: coloc_bytes + mbhist_bytes + history_bytes,
        surface_stride,
        surfaces_bytes: surface_stride * SURFACES as u64,
        linear_bytes,
    }
}

/// C: the `addrs` fill at the end of `configure` (`NVVTDecoder.cpp:114-118`).
pub fn h264_addrs(plan: &SurfacePlan, input_va: u64, aux_va: u64, surfaces_va: u64) -> Addrs {
    let mut addrs = Addrs {
        in_va: input_va,
        coloc_va: aux_va,
        mbhist_va: aux_va + plan.coloc_bytes,
        history_va: aux_va + plan.coloc_bytes + plan.mbhist_bytes,
        subch: SUBCHANNEL,
        obj_class: OBJECT_CLASS,
        ..Addrs::default()
    };
    for i in 0..SURFACES {
        addrs.surface_va[i] = surfaces_va + plan.surface_stride * i as u64;
    }
    addrs
}

/// The buffer geometry `configureHevc()` allocates for one HEVC SPS
/// (`NVVTDecoder.cpp:122-135`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HevcSurfacePlan {
    /// `nvdec_hevc_layout_for(sps)` — coded size, pitch, `luma_bytes`,
    /// `surface_bytes`, the coloc/filter sizes and the SAO/BSD offsets.
    pub layout: hevc::Layout,
    /// `align64k(layout.coloc_bytes)`.
    pub coloc_bytes: u64,
    /// `align64k(layout.filter_bytes)`.
    pub filter_bytes: u64,
    /// `NVDEC_HEVC_MISC_BYTES` (5 MiB), already aligned.
    pub misc_bytes: u64,
    /// `coloc + filter + misc`, 64 KiB-aligned as `allocate` rounds it.
    pub aux_bytes: u64,
    /// `align64k(layout.surface_bytes)` — one surface, `stride` in C.
    pub surface_stride: u64,
    /// `surface_stride * 16`.
    pub surfaces_bytes: u64,
    /// `layout.width * bps * layout.height * 3 / 2` — the pitch-linear scratch
    /// for the CPU detile (`Decoder::linear`).
    pub linear_bytes: usize,
}

/// C: `Decoder::configureHevc` — `nvdec_hevc_layout_for` plus the 64 KiB
/// rounding (`NVVTDecoder.cpp:122-135`).
pub fn plan_hevc(sps: &HevcSps) -> HevcSurfacePlan {
    let layout = hevc_layout_for(sps);
    let coloc_bytes = align_up(layout.coloc_bytes as u64);
    let filter_bytes = align_up(layout.filter_bytes as u64);
    let misc_bytes = NVDEC_HEVC_MISC_BYTES as u64;
    let surface_stride = align_up(layout.surface_bytes as u64);
    let linear_bytes =
        layout.width as usize * layout.bytes_per_sample as usize * layout.height as usize * 3 / 2;
    HevcSurfacePlan {
        layout,
        coloc_bytes,
        filter_bytes,
        misc_bytes,
        aux_bytes: align_up(coloc_bytes + filter_bytes + misc_bytes),
        surface_stride,
        surfaces_bytes: surface_stride * HEVC_SURFACES as u64,
        linear_bytes,
    }
}

/// C: the `haddrs` fill at the end of `configureHevc`
/// (`NVVTDecoder.cpp:129-131`).
pub fn hevc_addrs(
    plan: &HevcSurfacePlan,
    input_va: u64,
    aux_va: u64,
    surfaces_va: u64,
) -> hevc::Addrs {
    let mut addrs = hevc::Addrs {
        in_va: input_va,
        coloc_va: aux_va,
        filter_va: aux_va + plan.coloc_bytes,
        misc_va: aux_va + plan.coloc_bytes + plan.filter_bytes,
        subch: SUBCHANNEL,
        obj_class: OBJECT_CLASS,
        ..hevc::Addrs::default()
    };
    for i in 0..HEVC_SURFACES {
        addrs.surface_va[i] = surfaces_va + plan.surface_stride * i as u64;
    }
    addrs
}

/// The four layout fields `emitSurface` reads, for either codec
/// (`NVVTDecoder.cpp:267-298`).
///
/// `emitSurface` is shared: `codedWidth`, `lumaBytes` and `codedHeight` come
/// from `d->layout` for H.264 and from `d->hlayout` for HEVC, and `stride` from
/// `configure`/`configureHevc`. [`SurfacePlan`] and [`HevcSurfacePlan`] both
/// reduce to this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DetileGeometry {
    /// Coded luma width (`layout.width`), in samples.
    pub width: u32,
    /// Coded luma height (`layout.height`), in samples.
    pub height: u32,
    /// Block-linear pitch, in bytes.
    pub pitch: u32,
    /// Chroma offset inside the surface (`luma_bytes`).
    pub luma_bytes: u32,
}

impl SurfacePlan {
    /// The geometry half of this plan.
    pub const fn detile_geometry(&self) -> DetileGeometry {
        DetileGeometry {
            width: self.layout.width,
            height: self.layout.height,
            pitch: self.layout.pitch,
            luma_bytes: self.layout.luma_bytes,
        }
    }
}

impl HevcSurfacePlan {
    /// The geometry half of this plan.
    pub const fn detile_geometry(&self) -> DetileGeometry {
        DetileGeometry {
            width: self.layout.width,
            height: self.layout.height,
            pitch: self.layout.pitch,
            luma_bytes: self.layout.luma_bytes,
        }
    }
}

/// The 14 scalars of selector 45 op 6 (`NVVTDecoder.cpp:139-147`).
///
/// `{6, base, stride, lumaBytes, blPitch, x0 * bps, y0, width * bps, height,
/// dst0, pitch0, dst1, pitch1, IOSurfaceID}`. The destination addresses are the
/// locked pixel buffer's plane bases, which is why the kernel needs the
/// IOSurface ID: it maps that ID to the wired memory it already cached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CeDetileRequest {
    /// Source: `surfaces.cpu + surface * stride`, as a VA for the kernel.
    pub src_va: u64,
    /// `stride` — the 64 KiB-aligned surface size.
    pub src_stride: u64,
    /// `layout.luma_bytes` — chroma starts here.
    pub luma_bytes: u32,
    /// `layout.pitch` — block-linear pitch.
    pub bl_pitch: u32,
    /// `x0 * bps`.
    pub x0_bytes: u32,
    /// `y0`.
    pub y0: u32,
    /// `width * bps`.
    pub width_bytes: u32,
    /// Display height.
    pub height: u32,
    /// `CVPixelBufferGetBaseAddressOfPlane(pixel, 0)`.
    pub dst0_va: u64,
    /// `CVPixelBufferGetBytesPerRowOfPlane(pixel, 0)`.
    pub dst0_pitch: u64,
    /// `CVPixelBufferGetBaseAddressOfPlane(pixel, 1)`.
    pub dst1_va: u64,
    /// `CVPixelBufferGetBytesPerRowOfPlane(pixel, 1)`.
    pub dst1_pitch: u64,
    /// `IOSurfaceGetID(CVPixelBufferGetIOSurface(pixel))`.
    pub dst_tag: u32,
}

impl CeDetileRequest {
    /// The `IOConnectCallScalarMethod(conn, 45, args, 14, out, &count)` array.
    pub const fn args(&self) -> [u64; 14] {
        [
            selector::CONTROL_CE_DETILE,
            self.src_va,
            self.src_stride,
            self.luma_bytes as u64,
            self.bl_pitch as u64,
            self.x0_bytes as u64,
            self.y0 as u64,
            self.width_bytes as u64,
            self.height as u64,
            self.dst0_va,
            self.dst0_pitch,
            self.dst1_va,
            self.dst1_pitch,
            self.dst_tag as u64,
        ]
    }
}

/// Selector numbers and op codes of the NVDEC user client.
pub mod selector {
    /// Selector 47 — sysmem buffer allocate / free.
    pub const BUFFER: u64 = 47;
    /// Selector 45 — owned NVDEC client control.
    pub const CONTROL: u64 = 45;
    /// `45/3` — open the client (retried on `kIOReturnBusy`).
    pub const CONTROL_CLIENT_OPEN: u64 = 3;
    /// `45/4` — open `NVDEC0`.
    pub const CONTROL_DECODER_OPEN: u64 = 4;
    /// `45/5` — submit the push buffer.
    pub const CONTROL_SUBMIT: u64 = 5;
    /// `45/6` — CE detile.
    pub const CONTROL_CE_DETILE: u64 = 6;
    /// `45/1` — close the client.
    pub const CONTROL_CLIENT_CLOSE: u64 = 1;
    /// `47/0` — allocate.
    pub const BUFFER_ALLOC: u64 = 0;
    /// `47/1` — free.
    pub const BUFFER_FREE: u64 = 1;
    /// `IOConnectMapMemory64` type of slot `n`: `0x80615001 + n`.
    pub const MAP_TYPE_BASE: u32 = 0x8061_5001;
}

/// `{0, bytes}` for selector 47.
pub const fn alloc_args(bytes: u64) -> [u64; 2] {
    [selector::BUFFER_ALLOC, bytes]
}

/// `{1, handle - 1}` for selector 47; `None` for the "not allocated" handle 0.
pub const fn free_args(handle: u64) -> Option<[u64; 2]> {
    if handle == 0 {
        None
    } else {
        Some([selector::BUFFER_FREE, handle - 1])
    }
}

/// `{5, push_va, words}` for selector 45.
pub const fn submit_args(push_va: u64, words: usize) -> [u64; 3] {
    [selector::CONTROL_SUBMIT, push_va, words as u64]
}

/// `IOConnectMapMemory64` type for allocation slot `slot`.
pub const fn map_memory_type(slot: u64) -> u32 {
    selector::MAP_TYPE_BASE + slot as u32
}

/// The NVDEC engine boundary: everything that touches IOKit.
///
/// The plug-in's `Decoder` is this trait plus state. A shim implements it with
/// the selector calls above; tests implement it with
/// [`crate::mock::MockEngine`].
pub trait Engine {
    /// `Decoder::open` — the user client, the owned NVDEC client, the 4 MiB
    /// input buffer, the 64 KiB push buffer and `NVDEC0`. `false` maps to
    /// `kVTVideoDecoderNotAvailableNowErr`.
    fn open(&mut self) -> bool;

    /// The CPU view of the input buffer; length [`INPUT_BYTES`].
    fn input(&mut self) -> &mut [u8];

    /// The CPU view of the push buffer; length [`PUSH_BYTES`] / 4 dwords.
    fn push(&mut self) -> &mut [u32];

    /// Allocate aux, the misc buffers and surfaces for `plan`. Called on the
    /// first decoded H.264 picture, not at `start`.
    fn configure_h264(&mut self, plan: &SurfacePlan) -> bool;

    /// The address table `nvdec_h264_push` needs, valid after
    /// [`Engine::configure_h264`].
    fn addrs(&self) -> Addrs;

    /// C: `Decoder::configureHevc` (`NVVTDecoder.cpp:122-135`). Called on the
    /// first decoded HEVC picture; `false` maps to `kVTAllocationFailedErr`.
    ///
    /// Defaults to `false`: an engine written before the HEVC path existed
    /// keeps compiling but refuses HEVC instead of pushing to unallocated
    /// surfaces.
    fn configure_hevc(&mut self, plan: &HevcSurfacePlan) -> bool {
        let _ = plan;
        false
    }

    /// The address table `nvdec_hevc_push` needs, valid after
    /// [`Engine::configure_hevc`]. Defaults to all-zero.
    fn hevc_addrs(&self) -> hevc::Addrs {
        hevc::Addrs::default()
    }

    /// `surfaces.cpu + index * stride`, at least `surface_stride` bytes.
    fn surface(&self, index: i32) -> Option<&[u8]>;

    /// Selector 45 op 5. `false` maps to `kVTVideoDecoderMalfunctionErr`.
    fn submit(&mut self, words: usize, fence: u32) -> bool;

    /// Selector 45 op 6; `false` sends the frame down the CPU detile path.
    fn ce_detile(&mut self, request: &CeDetileRequest) -> bool;

    /// `*(volatile uint32_t *)(input + NVDEC_IN_SEM)`.
    fn fence(&self) -> u32;
}

/// `NVDEC_IN_BITSTREAM` — offset of the access unit inside the input buffer.
pub const BITSTREAM_OFFSET: u32 = NVDEC_IN_BITSTREAM;
/// `NVDEC_IN_SEM` — the per-picture fence.
pub const SEMAPHORE_OFFSET: u32 = NVDEC_IN_SEM;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alignment_matches_c() {
        assert_eq!(align_up(0), 0);
        assert_eq!(align_up(1), 0x1_0000);
        assert_eq!(align_up(0xffff), 0x1_0000);
        assert_eq!(align_up(0x1_0000), 0x1_0000);
        assert_eq!(align_up(46080), 0x1_0000);
        assert_eq!(align_up(121856), 0x2_0000);
    }

    #[test]
    fn selector_arguments() {
        assert_eq!(alloc_args(4 << 20), [0, 4 << 20]);
        assert_eq!(free_args(0), None);
        assert_eq!(free_args(1), Some([1, 0]));
        assert_eq!(free_args(9), Some([1, 8]));
        assert_eq!(submit_args(0x1234_0000, 66), [5, 0x1234_0000, 66]);
        assert_eq!(map_memory_type(0), 0x8061_5001);
        assert_eq!(map_memory_type(3), 0x8061_5004);
    }

    #[test]
    fn ce_request_arguments() {
        let r = CeDetileRequest {
            src_va: 0x2c00_1000,
            src_stride: 0x1_0000,
            luma_bytes: 0x7800,
            bl_pitch: 0xc0,
            x0_bytes: 16,
            y0: 8,
            width_bytes: 176,
            height: 144,
            dst0_va: 0x7f00_0000,
            dst0_pitch: 192,
            dst1_va: 0x7f01_0000,
            dst1_pitch: 96,
            dst_tag: 42,
        };
        assert_eq!(
            r.args(),
            [
                6,
                0x2c00_1000,
                0x1_0000,
                0x7800,
                0xc0,
                16,
                8,
                176,
                144,
                0x7f00_0000,
                192,
                0x7f01_0000,
                96,
                42
            ]
        );
    }

    #[test]
    fn max_sample_matches_the_c_expression() {
        assert_eq!(MAX_SAMPLE_BYTES, 4 * 1024 * 1024 - 0x8000 - 32);
    }

    fn hevc_ip_sps() -> HevcSps {
        // The values the C oracle prints for `hevc_ip` (`CFG hevc_ip`):
        // 176x144, 3x3 CTBs of 64, 8-bit, no conformance window.
        HevcSps {
            valid: true,
            chroma_format_idc: 1,
            bit_depth_luma: 8,
            bit_depth_chroma: 8,
            width: 176,
            height: 144,
            log2_min_cb: 3,
            log2_max_cb: 6,
            ctb_width: 3,
            ctb_height: 3,
            ..HevcSps::default()
        }
    }

    #[test]
    fn hevc_plan_matches_the_c_oracle() {
        let plan = plan_hevc(&hevc_ip_sps());
        assert_eq!(plan.layout.bytes_per_sample, 1);
        assert_eq!(plan.layout.pitch, 192, "round_up(176, 64)");
        assert_eq!(plan.layout.aligned_height, 192, "round_up(144, 64)");
        // `CFG hevc_ip 176x144 ... luma 36864 surf 55296 coloc 39168
        // filter 840960 sao 92160 bsd 829440`
        assert_eq!(plan.layout.luma_bytes, 36864);
        assert_eq!(plan.layout.surface_bytes, 55296);
        assert_eq!(plan.layout.coloc_bytes, 39168);
        assert_eq!(plan.layout.filter_bytes, 840960);
        assert_eq!(plan.layout.sao_offset, 92160);
        assert_eq!(plan.layout.bsd_offset, 829440);
        assert_eq!(plan.coloc_bytes, 0x1_0000);
        assert_eq!(plan.filter_bytes, 0xd_0000);
        assert_eq!(plan.misc_bytes, 5 << 20);
        assert_eq!(plan.aux_bytes, 0x5e_0000);
        assert_eq!(plan.surface_stride, 0x1_0000);
        assert_eq!(plan.surfaces_bytes, 0x10_0000, "16 surfaces");
        assert_eq!(plan.linear_bytes, 176 * 144 * 3 / 2);
        assert_eq!(
            plan.detile_geometry(),
            DetileGeometry {
                width: 176,
                height: 144,
                pitch: 192,
                luma_bytes: 36864,
            }
        );
    }

    #[test]
    fn hevc_addrs_follow_the_c_fill() {
        let plan = plan_hevc(&hevc_ip_sps());
        let a = hevc_addrs(&plan, 0x1000_0000, 0x2000_0000, 0x3000_0000);
        assert_eq!(a.in_va, 0x1000_0000);
        assert_eq!(a.coloc_va, 0x2000_0000);
        assert_eq!(a.filter_va, 0x2000_0000 + 0x1_0000);
        assert_eq!(a.misc_va, 0x2000_0000 + 0x1_0000 + 0xd_0000);
        assert_eq!(a.subch, SUBCHANNEL);
        assert_eq!(a.obj_class, OBJECT_CLASS);
        assert_eq!(a.surface_va[0], 0x3000_0000);
        assert_eq!(a.surface_va[15], 0x3000_0000 + 15 * 0x1_0000);
        assert_eq!(a.surface_va.len(), HEVC_SURFACES);
    }

    #[test]
    fn hevc_ten_bit_plan_doubles_the_sample_size() {
        let mut s = hevc_ip_sps();
        s.bit_depth_luma = 10;
        s.bit_depth_chroma = 10;
        s.main10_profile = 1;
        let plan = plan_hevc(&s);
        assert_eq!(plan.layout.bytes_per_sample, 2);
        assert_eq!(plan.layout.pitch, 384);
        assert_eq!(plan.layout.luma_bytes, 384 * 192);
        assert_eq!(plan.linear_bytes, 176 * 2 * 144 * 3 / 2);
    }

    #[test]
    fn detile_geometry_is_shared_by_both_plans() {
        let h264 = SurfacePlan {
            layout: Layout {
                width: 176,
                height: 144,
                pitch: 192,
                luma_bytes: 30720,
                ..Layout::default()
            },
            coloc_bytes: 0,
            mbhist_bytes: 0,
            history_bytes: 0,
            aux_bytes: 0,
            surface_stride: 0,
            surfaces_bytes: 0,
            linear_bytes: 0,
        };
        assert_eq!(
            h264.detile_geometry(),
            DetileGeometry {
                width: 176,
                height: 144,
                pitch: 192,
                luma_bytes: 30720,
            }
        );
    }
}
