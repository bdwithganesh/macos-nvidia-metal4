//! Video engine channel constants and the host-only builders of
//! `NVGspCore/NVGspVideo.hpp`, plus the channel-allocation and
//! runlist/CHRAM diagnostic constants from `NVGspCore/NVGspChannel.hpp` and
//! `NVGspControl/NVGspControl.cpp`.
//!
//! This is the "engine ids, chids, PB sizes, doorbell ids, runlist offsets"
//! layer: it never touches hardware, it only produces the exact byte/word
//! patterns the kext hands to GSP-RM.

use crate::util::{put_u32, put_u64};

// ---------------------------------------------------------------------------
// NV2080_ENGINE_TYPE_* (C: NVGspVideo.hpp 23-25, NVGspChannel.hpp 34-36)
// ---------------------------------------------------------------------------
pub const ENGINE_TYPE_NULL: u32 = 0x0000_0000;
pub const ENGINE_TYPE_GRAPHICS: u32 = 0x0000_0001;
/// `NV2080_ENGINE_TYPE_COPY0`.
pub const ENGINE_TYPE_COPY0: u32 = 0x0000_0009;
pub const ENGINE_TYPE_NVDEC0: u32 = 0x0000_0013;
pub const ENGINE_TYPE_NVENC0: u32 = 0x0000_001b;
pub const ENGINE_TYPE_OFA0: u32 = 0x0000_0033;

/// `NV2080_DEVICE_INFO2` device types used by `videoRunlistDiagLocked`:
/// 0x10 NVDEC, 0x0e NVENC, 0x16 OFA, 0x13 CE.
pub const DEV_TYPE_NVDEC: u32 = 0x10;
pub const DEV_TYPE_NVENC: u32 = 0x0e;
pub const DEV_TYPE_OFA: u32 = 0x16;
pub const DEV_TYPE_CE: u32 = 0x13;

// ---------------------------------------------------------------------------
// Falcon / promote control commands (C: NVGspVideo.hpp 27-32)
// ---------------------------------------------------------------------------
pub const CMD_GET_CONSTRUCTED_FALCON_INFO: u32 = 0x2080_01b0;
pub const CMD_PROMOTE_CTX: u32 = 0x2080_012b;
pub const MAX_CONSTRUCTED_FALCONS: u32 = 0x40;
/// `4 + 64 * 20`.
pub const FALCON_INFO_BYTES: u32 = 4 + MAX_CONSTRUCTED_FALCONS * 20;
/// `48 + 16 * 32`.
pub const PROMOTE_CTX_BYTES: u32 = 560;
/// `FLCN_BLK_ALIGNMENT`.
pub const FALCON_CTX_ALIGN: u64 = 256;

// ---------------------------------------------------------------------------
// RM object handles (C: NVGspControl::videoSetup)
// ---------------------------------------------------------------------------
pub const H_CLIENT: u32 = 0xc0d0_0001;
pub const H_DEVICE: u32 = 0xc0d0_0080;
pub const H_SUBDEVICE: u32 = 0xc0d0_2080;
pub const H_VASPACE: u32 = 0xc0d0_90f1;
/// `kVramVa`: GPU VA of the VRAM window.
pub const VRAM_VA: u64 = 0x2000_0000_00;
/// `NV01_CONTEXT_DMA`.
pub const CLASS_CONTEXT_DMA: u32 = 0x2;
pub const AMPERE_CHANNEL_GPFIFO_A: u32 = 0xc56f;
pub const CHANNEL_ALLOC_MESSAGE_ID: u32 = 0x906f;
pub const CTX_DMA_FLAGS_KERNEL_NO_HASH: u32 = 0x2010_0000;
pub const CTX_DMA_FLAGS_RW_NO_HASH: u32 = 0x2000_0000;
/// `ERROR_NOTIFIER_TYPE_NONE` (bits 3:2) plus `ECC_ERROR_NOTIFIER_TYPE_NONE`
/// (bits 5:4).
pub const CHANNEL_INTERNAL_FLAGS_NOTIFIER_NONE: u32 = 0x0000_0014;
pub const GPFIFO_ENTRY_BYTES: u32 = 8;
pub const MIN_GPFIFO_ENTRIES: u32 = 256;
pub const USERD_BYTES: u64 = 4096;
/// GPFIFO entries the video channels are created with.
pub const VIDEO_GPFIFO_ENTRIES: u32 = 512;
/// Default method buffer size (`methodBufferBytes_ ?: 20480`).
pub const DEFAULT_METHOD_BUFFER_BYTES: u32 = 20480;
/// USERD `GP_GET` (low dword) / `GP_PUT` (high dword).
pub const USERD_GP_GET_PUT: u64 = 0x88;

/// One video engine instance (C: `VideoEngineDesc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoEngineDesc {
    pub name: &'static str,
    /// `NV2080_ENGINE_TYPE_*`.
    pub engine_type: u32,
    /// Ada engine class (`NVC9B0` / `NVC9B7` / `NVC9FA`).
    pub obj_class: u32,
    /// `ENGDESCRIPTOR` of instance 0 (falcon info key).
    pub eng_desc: u32,
    /// RM handle base: `| 0x6f` channel, `0x43` USERD, `0x44` instance,
    /// `0x45` method buffer, `0xb0` object.
    pub handle_base: u32,
    /// CPU-RM chosen channel id (GR 3, CE 4).
    pub chid: u32,
}

/// C: `VideoEngineIndex`.
pub const VIDEO_ENGINE_COUNT: usize = 3;

/// C: `videoEngine` table.
pub const VIDEO_ENGINES: [VideoEngineDesc; VIDEO_ENGINE_COUNT] = [
    VideoEngineDesc {
        name: "nvdec0",
        engine_type: ENGINE_TYPE_NVDEC0,
        obj_class: 0xc9b0,
        eng_desc: 0x8f99_e100,
        handle_base: 0xc0d2_0000,
        chid: 5,
    },
    VideoEngineDesc {
        name: "nvenc0",
        engine_type: ENGINE_TYPE_NVENC0,
        obj_class: 0xc9b7,
        eng_desc: 0xe97b_6c00,
        handle_base: 0xc0d2_0100,
        chid: 6,
    },
    VideoEngineDesc {
        name: "ofa0",
        engine_type: ENGINE_TYPE_OFA0,
        obj_class: 0xc9fa,
        eng_desc: 0xdd7b_ab00,
        handle_base: 0xc0d2_0200,
        chid: 7,
    },
];

/// The kernel copy-engine pseudo-entry (C: `kKernelCe` in NVGspControl.cpp:
/// `{"kce", kEngineTypeCopy0, 0xc7b5, 0, 0xc0d20300, 8}`).
pub const KERNEL_CE: VideoEngineDesc = VideoEngineDesc {
    name: "kce",
    engine_type: ENGINE_TYPE_COPY0,
    obj_class: 0xc7b5,
    eng_desc: 0,
    handle_base: 0xc0d2_0300,
    chid: 8,
};

/// C: `videoEngine`.
pub fn video_engine(index: usize) -> Option<&'static VideoEngineDesc> {
    VIDEO_ENGINES.get(index)
}

/// C: `videoChannelHandle` — `handleBase | 0x6f`.
pub const fn video_channel_handle(e: &VideoEngineDesc) -> u32 {
    e.handle_base | 0x6f
}

/// C: `videoBackingHandle` — `handleBase | (0x43 + which)`:
/// 0 USERD, 1 instance, 2 method buffer.
pub const fn video_backing_handle(e: &VideoEngineDesc, which: u32) -> u32 {
    e.handle_base | (0x43 + which)
}

/// C: `videoObjectHandle` — `handleBase | 0xb0`.
pub const fn video_object_handle(e: &VideoEngineDesc) -> u32 {
    e.handle_base | 0xb0
}

/// C: `videoChannelFlags` — `USERD_INDEX_PAGE_FIXED` (bit 21) |
/// `USERD_INDEX_PAGE_VALUE` (20:12) | `USERD_INDEX_VALUE` (10:8), with
/// `chid = page * 8 + index`.
pub const fn video_channel_flags(e: &VideoEngineDesc) -> u32 {
    0x0020_0000 | ((e.chid & 7) << 8) | (((e.chid >> 3) & 0x1ff) << 12)
}

/// C: `falconCtxBytes` — context buffer size of the falcon `eng_desc` in a
/// `GET_CONSTRUCTED_FALCON_INFO` reply (u32 count, then
/// `{engDesc, ctxAttr, ctxBufferSize, addrSpaceList, registerBase}` x 64).
pub fn falcon_ctx_bytes(params: &[u8], eng_desc: u32) -> Option<u32> {
    if params.len() < 4 {
        return None;
    }
    let n = crate::util::u32_at(params, 0)?;
    if n > MAX_CONSTRUCTED_FALCONS {
        return None;
    }
    let mut i = 0u32;
    while i < n && 4 + (i as usize + 1) * 20 <= params.len() {
        let at = 4 + i as usize * 20;
        let desc = crate::util::u32_at(params, at)?;
        let size = crate::util::u32_at(params, at + 8)?;
        if desc == eng_desc {
            return Some(size);
        }
        i += 1;
    }
    None
}

/// C: `PromoteVariant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromoteVariant {
    /// What RM's kflcn sends for an externally owned VAS: hClient/ChID/size
    /// set, physical entry only, `bNonmapped = 1`, no VA (`kernel_falcon.c`).
    RmExternal = 0,
    /// The layout of the working GR promote (nouveau): top-level ids/size 0,
    /// entry with phys + VA.
    GrStyle = 1,
    /// Everything filled (the 0.116.0 layout).
    Full = 2,
}

impl PromoteVariant {
    pub const ALL: [PromoteVariant; 3] = [
        PromoteVariant::RmExternal,
        PromoteVariant::GrStyle,
        PromoteVariant::Full,
    ];
}

/// C: `buildFalconPromote` — `NV2080_CTRL_GPU_PROMOTE_CTX_PARAMS` for a falcon
/// context, one entry (bufferId 0, `physAttr` VIDMEM | GPU_CACHEABLE_NO = 0x4,
/// initialize).
pub fn build_falcon_promote(
    engine_type: u32,
    h_client: u32,
    chid: u32,
    h_channel: u32,
    phys: u64,
    va: u64,
    size: u64,
    out: &mut [u8],
    variant: PromoteVariant,
) -> bool {
    if out.len() < PROMOTE_CTX_BYTES as usize || size == 0 || (phys | va) % FALCON_CTX_ALIGN != 0 {
        return false;
    }
    out[..PROMOTE_CTX_BYTES as usize].fill(0);
    let one: u32 = 1;
    let attr: u32 = 0x4;
    let top = variant != PromoteVariant::GrStyle;
    let mapped = variant != PromoteVariant::RmExternal;
    let entry_va = if mapped { va } else { 0 };
    put_u32(out, 0, engine_type);
    if top {
        put_u32(out, 4, h_client);
        put_u32(out, 8, chid);
        put_u64(out, 32, size);
    }
    put_u32(out, 12, h_client);
    put_u32(out, 16, h_channel);
    if variant == PromoteVariant::Full {
        put_u64(out, 24, va);
    }
    put_u32(out, 40, one);
    let e = 48;
    put_u64(out, e, phys);
    put_u64(out, e + 8, entry_va);
    put_u64(out, e + 16, size);
    put_u32(out, e + 24, attr);
    // u16 bufferId = 0 at e + 28 (already zero)
    out[e + 30] = 1; // bInitialize
    out[e + 31] = if mapped { 0 } else { 1 }; // bNonmapped
    true
}

/// C: `buildFalconPromoteVa` — second promote of an externally owned VAS:
/// `{engineType, hChanClient, hObject, entryCount 1, entry.gpuVirtAddr}` and
/// everything else 0.
pub fn build_falcon_promote_va(
    engine_type: u32,
    h_client: u32,
    h_channel: u32,
    va: u64,
    out: &mut [u8],
) -> bool {
    if out.len() < PROMOTE_CTX_BYTES as usize || va == 0 || va % FALCON_CTX_ALIGN != 0 {
        return false;
    }
    out[..PROMOTE_CTX_BYTES as usize].fill(0);
    put_u32(out, 0, engine_type);
    put_u32(out, 12, h_client);
    put_u32(out, 16, h_channel);
    put_u32(out, 40, 1);
    put_u64(out, 48 + 8, va);
    true
}

/// C: `buildVideoObjectParams` — `NV_BSP`/`NV_MSENC`/`NV_OFA`
/// `_ALLOCATION_PARAMETERS`: `{size, prohibitMultipleInstances, engineInstance}`.
pub fn build_video_object_params(engine_instance: u32) -> [u8; 12] {
    let mut out = [0u8; 12];
    put_u32(&mut out, 0, 12);
    put_u32(&mut out, 8, engine_instance);
    out
}

// ---------------------------------------------------------------------------
// Chunk layout of one video channel (C: NVGspVideo.hpp 168-183)
// ---------------------------------------------------------------------------
/// GPFIFO (512 entries).
pub const VIDEO_GPFIFO_OFF: u64 = 0x0;
/// Fence semaphore.
pub const VIDEO_SEM_OFF: u64 = 0x1000;
/// Tail pushbuffer (64 KiB, kext-appended fence methods).
pub const VIDEO_PB_OFF: u64 = 0x10000;
pub const VIDEO_PB_BYTES: u64 = 0x10000;

/// C: `videoCtxOffset` — falcon context at +0x100000, or +0x200000 when it
/// does not fit 1 MiB.
pub const fn video_ctx_offset(ctx_bytes: u32) -> u64 {
    if ctx_bytes <= 0x10_0000 {
        0x10_0000
    } else {
        0x20_0000
    }
}

/// C: `videoChunkBytes` — 2 MiB granule.
pub const fn video_chunk_bytes(ctx_bytes: u32) -> u64 {
    let end = video_ctx_offset(ctx_bytes) + ctx_bytes as u64;
    (end + 0x1f_ffff) & !0x1f_ffffu64
}

/// Engine-class methods: all three classes share the falcon "common" block.
pub const VIDEO_MTHD_NOP: u32 = 0x100;
pub const VIDEO_MTHD_SEM_A: u32 = 0x240;
pub const VIDEO_MTHD_EXECUTE: u32 = 0x300;
pub const VIDEO_MTHD_SEM_D: u32 = 0x304;

/// C: `pbInc` — incrementing method header (`SEC_OP INC_METHOD 1 << 29`).
pub const fn pb_inc(subch: u32, mthd: u32, count: u32) -> u32 {
    (1u32 << 29) | (count << 16) | (subch << 13) | (mthd >> 2)
}

/// C: `kVideoSemReleaseWords`.
pub const VIDEO_SEM_RELEASE_WORDS: u32 = 8;

/// C: `buildVideoSemRelease` — SET_OBJECT(class) + engine semaphore release of
/// `payload` at `va` (SEMAPHORE_D: OPERATION RELEASE, STRUCTURE_SIZE ONE =
/// 32-bit payload, flush enabled).
pub fn build_video_sem_release(
    subch: u32,
    obj_class: u32,
    va: u64,
    payload: u32,
    out: &mut [u32],
) -> u32 {
    if out.len() < VIDEO_SEM_RELEASE_WORDS as usize || (va & 3) != 0 || subch > 7 {
        return 0;
    }
    out[0] = pb_inc(subch, 0x0, 1); // host SET_OBJECT
    out[1] = obj_class;
    out[2] = pb_inc(subch, VIDEO_MTHD_SEM_A, 3); // SEMAPHORE_A/B/C
    out[3] = ((va >> 32) as u32) & 0xff;
    out[4] = va as u32;
    out[5] = payload;
    out[6] = pb_inc(subch, VIDEO_MTHD_SEM_D, 1); // SEMAPHORE_D
    out[7] = 0; // RELEASE, ONE, flush, 32-bit
    VIDEO_SEM_RELEASE_WORDS
}

// ---------------------------------------------------------------------------
// Runlist / CHRAM diagnostics (C: NVGspControl.cpp runlistDiagLocked)
// ---------------------------------------------------------------------------
/// `0x0224fc >> 20` gives the number of `DEVICE_INFO2` rows.
pub const DEVICE_INFO_CFG: u32 = 0x0022_4fc;
/// `DEVICE_INFO2` table base; each record is 3 dwords.
pub const DEVICE_INFO2_BASE: u32 = 0x0022_800;
/// Max rows the C loop reads.
pub const DEVICE_INFO2_MAX_ROWS: usize = 256;
/// runlist + 0x4: `CHRAM base | log2(channels)`.
pub const RUNLIST_CHCFG: u32 = 0x004;
/// runlist + 0x8: `doorbell id << 16` in the high half.
pub const RUNLIST_DBCFG: u32 = 0x008;
pub const RUNLIST_PBDMA0: u32 = 0x010;
pub const RUNLIST_PBDMA1: u32 = 0x014;
/// Usermode doorbell offset written by the internal-doorbell path.
pub const RUNLIST_DOORBELL: u32 = 0x090;
/// The video runlists use doorbell id 3 (nouveau ga100:
/// token = runlist doorbell << 16 | chid).
pub const VIDEO_RUNLIST_DOORBELL_ID: u32 = 3;
/// CHRAM[chid] bit numbers.
pub const CHRAM_ENABLE: u32 = 1;
pub const CHRAM_NEXT: u32 = 2;
pub const CHRAM_BUSY: u32 = 3;
pub const CHRAM_PBDMA_FAULTED: u32 = 22;
pub const CHRAM_ENG_FAULTED: u32 = 23;
pub const CHRAM_ON_PBDMA: u32 = 24;
pub const CHRAM_ON_ENG: u32 = 25;
pub const CHRAM_PENDING: u32 = 26;
pub const CHRAM_CTX_RELOAD: u32 = 27;

/// C: the `DEVICE_INFO2` walk of `runlistDiagLocked` — find the runlist PRI
/// base of `(dev_type, inst)`.
pub fn find_runlist(rows: &[u32], dev_type: u32, inst: u32) -> Option<u32> {
    let mut n = 0u32;
    let mut ty = 0u32;
    let mut ins = 0u32;
    let mut runlist = 0u32;
    for &d in rows.iter().take(DEVICE_INFO2_MAX_ROWS) {
        if d == 0 && n == 0 {
            continue;
        }
        if n == 0 {
            ty = (d >> 24) & 0x3f;
            ins = (d >> 16) & 0xf;
            runlist = 0;
        }
        if n == 2 {
            runlist = d & 0x00ff_fc00;
        }
        n += 1;
        if d & 0x8000_0000 != 0 {
            continue;
        }
        n = 0;
        if ty == dev_type && ins == inst && runlist != 0 {
            return Some(runlist);
        }
    }
    None
}

/// `CHRAM base` from the runlist `CHCFG` dword.
pub const fn chram_base(chcfg: u32) -> u32 {
    chcfg & 0xffff_fff0
}

/// Channel count log2 from the runlist `CHCFG` dword.
pub const fn chram_max_channels_log2(chcfg: u32) -> u32 {
    chcfg & 0xf
}

/// `CHRAM[chid]` address for a channel.
pub const fn chram_entry(chcfg: u32, chid: u32) -> Option<u32> {
    let base = chram_base(chcfg);
    if base == 0 || base >= 0x0100_0000 || chid >= (1u32 << chram_max_channels_log2(chcfg)) {
        return None;
    }
    Some(base + chid * 4)
}

/// Doorbell id from the runlist `DBCFG` dword.
pub const fn runlist_doorbell_id(dbcfg: u32) -> u32 {
    dbcfg >> 16
}

/// RM work-submit token = `doorbell id << 16 | chid`.
pub const fn runlist_token(dbcfg: u32, chid: u32) -> u32 {
    (dbcfg & 0xffff_0000) | (chid & 0xffff)
}

// ---------------------------------------------------------------------------
// NV_CHANNEL_ALLOC_PARAMS (C: NVGspChannel.hpp)
// ---------------------------------------------------------------------------
/// `sizeof(NV_CHANNEL_ALLOC_PARAMS)`.
pub const CHANNEL_ALLOC_PARAMS_BYTES: usize = 368;
/// `NV_MAX_SUBDEVICES`.
pub const MAX_SUBDEVICES: usize = 8;

/// `NV_MEMORY_DESC_PARAMS`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryDescParams {
    pub base: u64,
    pub size: u64,
    pub address_space: u32,
    pub cache_attrib: u32,
}

/// C: `NvChannelAllocParams`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelAllocParams {
    pub h_object_error: u32,
    pub h_object_buffer: u32,
    pub gp_fifo_offset: u64,
    pub gp_fifo_entries: u32,
    pub flags: u32,
    pub h_context_share: u32,
    pub h_vaspace: u32,
    pub h_userd_memory: [u32; MAX_SUBDEVICES],
    pub userd_offset: [u64; MAX_SUBDEVICES],
    pub engine_type: u32,
    pub cid: u32,
    pub sub_device_id: u32,
    pub h_object_ecc_error: u32,
    pub instance_mem: MemoryDescParams,
    pub userd_mem: MemoryDescParams,
    pub ramfc_mem: MemoryDescParams,
    pub mthdbuf_mem: MemoryDescParams,
    pub h_phys_channel_group: u32,
    pub internal_flags: u32,
    pub error_notifier_mem: MemoryDescParams,
    pub ecc_error_notifier_mem: MemoryDescParams,
    pub process_id: u32,
    pub sub_process_id: u32,
    pub encrypt_iv: [u32; 3],
    pub decrypt_iv: [u32; 3],
    pub hmac_nonce: [u32; 8],
    pub tpc_config_id: u32,
}

impl Default for ChannelAllocParams {
    fn default() -> Self {
        Self {
            h_object_error: 0,
            h_object_buffer: 0,
            gp_fifo_offset: 0,
            gp_fifo_entries: 0,
            flags: 0,
            h_context_share: 0,
            h_vaspace: 0,
            h_userd_memory: [0; MAX_SUBDEVICES],
            userd_offset: [0; MAX_SUBDEVICES],
            engine_type: 0,
            cid: 0,
            sub_device_id: 0,
            h_object_ecc_error: 0,
            instance_mem: MemoryDescParams::default(),
            userd_mem: MemoryDescParams::default(),
            ramfc_mem: MemoryDescParams::default(),
            mthdbuf_mem: MemoryDescParams::default(),
            h_phys_channel_group: 0,
            internal_flags: 0,
            error_notifier_mem: MemoryDescParams::default(),
            ecc_error_notifier_mem: MemoryDescParams::default(),
            process_id: 0,
            sub_process_id: 0,
            encrypt_iv: [0; 3],
            decrypt_iv: [0; 3],
            hmac_nonce: [0; 8],
            tpc_config_id: 0,
        }
    }
}

impl ChannelAllocParams {
    /// Serialize (offsets asserted in `tests/engine.rs`).
    pub fn write_into(&self, out: &mut [u8]) -> bool {
        if out.len() < CHANNEL_ALLOC_PARAMS_BYTES {
            return false;
        }
        out[..CHANNEL_ALLOC_PARAMS_BYTES].fill(0);
        put_u32(out, 0, self.h_object_error);
        put_u32(out, 4, self.h_object_buffer);
        put_u64(out, 8, self.gp_fifo_offset);
        put_u32(out, 16, self.gp_fifo_entries);
        put_u32(out, 20, self.flags);
        put_u32(out, 24, self.h_context_share);
        put_u32(out, 28, self.h_vaspace);
        for i in 0..MAX_SUBDEVICES {
            put_u32(out, 32 + i * 4, self.h_userd_memory[i]);
            put_u64(out, 64 + i * 8, self.userd_offset[i]);
        }
        put_u32(out, 128, self.engine_type);
        put_u32(out, 132, self.cid);
        put_u32(out, 136, self.sub_device_id);
        put_u32(out, 140, self.h_object_ecc_error);
        write_mem_desc(out, 144, &self.instance_mem);
        write_mem_desc(out, 168, &self.userd_mem);
        write_mem_desc(out, 192, &self.ramfc_mem);
        write_mem_desc(out, 216, &self.mthdbuf_mem);
        put_u32(out, 240, self.h_phys_channel_group);
        put_u32(out, 244, self.internal_flags);
        write_mem_desc(out, 248, &self.error_notifier_mem);
        write_mem_desc(out, 272, &self.ecc_error_notifier_mem);
        put_u32(out, 296, self.process_id);
        put_u32(out, 300, self.sub_process_id);
        for i in 0..3 {
            put_u32(out, 304 + i * 4, self.encrypt_iv[i]);
            put_u32(out, 316 + i * 4, self.decrypt_iv[i]);
        }
        for i in 0..8 {
            put_u32(out, 328 + i * 4, self.hmac_nonce[i]);
        }
        put_u32(out, 360, self.tpc_config_id);
        true
    }

    pub fn to_bytes(&self) -> [u8; CHANNEL_ALLOC_PARAMS_BYTES] {
        let mut b = [0u8; CHANNEL_ALLOC_PARAMS_BYTES];
        let _ = self.write_into(&mut b);
        b
    }
}

/// Write one `NV_MEMORY_DESC_PARAMS` at `at`.
fn write_mem_desc(out: &mut [u8], at: usize, m: &MemoryDescParams) {
    put_u64(out, at, m.base);
    put_u64(out, at + 8, m.size);
    put_u32(out, at + 16, m.address_space);
    put_u32(out, at + 20, m.cache_attrib);
}

/// C: `buildChannelAllocParams` — zeroed payload with only caller-owned fields
/// set; RM fills `cid` and the instance/USERD/RAMFC/method-buffer descriptors.
pub fn build_channel_alloc_params(
    vaspace_handle: u32,
    userd_memory_handle: u32,
    gp_fifo_offset: u64,
    gp_fifo_entries: u32,
    engine_type: u32,
) -> Option<ChannelAllocParams> {
    if vaspace_handle == 0 || gp_fifo_entries < MIN_GPFIFO_ENTRIES || (gp_fifo_entries & 1) != 0 {
        return None;
    }
    if !matches!(
        engine_type,
        ENGINE_TYPE_GRAPHICS
            | ENGINE_TYPE_COPY0
            | ENGINE_TYPE_NULL
            | ENGINE_TYPE_NVDEC0
            | ENGINE_TYPE_NVENC0
            | ENGINE_TYPE_OFA0
    ) {
        return None;
    }
    let mut p = ChannelAllocParams {
        h_vaspace: vaspace_handle,
        ..Default::default()
    };
    if userd_memory_handle != 0 {
        p.h_userd_memory[0] = userd_memory_handle;
        p.userd_offset[0] = 0;
    }
    p.gp_fifo_offset = gp_fifo_offset;
    p.gp_fifo_entries = gp_fifo_entries;
    p.flags = 0;
    p.engine_type = engine_type;
    Some(p)
}
