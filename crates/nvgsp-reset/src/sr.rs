//! SR (FBSR) suspend/resume: the `srStep_` machine, the buffer planner and the
//! Booter Unload sequence.
//!
//! Sources, all in `NVGspControl/NVGspControl.cpp`:
//!
//! | Source | Rust |
//! |---|---|
//! | `:16463-16477` `GspFwSRMeta` / `kSrMetaMagic` / `kFbsrMemlist` | [`GSP_FW_SR_META_MAGIC`], [`GSP_FW_SR_META_REVISION`], [`FBSR_MEMLIST`] |
//! | `:16484-16530` `srStageBuffers` | [`sr_stage_plan`], [`sr_stage_buffers`] |
//! | `:16600-16720` `srSuspend` | [`sr_suspend`] |
//! | `:16722-16825` `executeUnload` | [`execute_unload`] |
//! | `:16827-16908` `srResume` | [`sr_resume`] |
//! | `:17528-17540` `srCycle` | [`sr_cycle`] |
//!
//! The 570.144 AD10x unload blob is *not* copied here (it is user-supplied at
//! build time; see `nvgsp_fw::unload_blob`): [`crate::sr::unload_view`]
//! parses `nvgsp_fw::UNLOAD_AD10X` with `nvgsp_fw::parse_booter_load`, which is
//! the same blob and the same parser the driver uses at `:16304-16307`.

use nvgsp_fw::booter::{BooterParseError, BooterView};
use nvgsp_fw::wpr::{RadixError, radix_layout};
use nvgsp_fw::{UNLOAD_AD10X, parse_booter_load};

use crate::error::IoReturn;
use crate::hw::{BooterOutcome, RpcReply, Sec2Outcome};
use crate::machine::Machine;

/// `kSrMetaMagic` (`:16471`).
pub const GSP_FW_SR_META_MAGIC: u64 = 0x8a3b_b9e6_c6c3_9d93;
/// `m.revision = 2` (`:16505`).
pub const GSP_FW_SR_META_REVISION: u64 = 2;
/// `kFbsrMemlist` (`:16472`).
pub const FBSR_MEMLIST: u32 = 0xcaf0_0003;
/// `sizeof(GspFwSRMeta)` (`:16470`).
pub const GSP_FW_SR_META_BYTES: usize = 256;
/// `srMeta_.allocate(4096, true)` (`:16494`).
pub const SR_META_BYTES: u64 = 4096;
/// `sizeof(nvgsp::GspRpcMemlist)` header: 7 words + 4 bytes, then
/// `length`/`pages`/`desc` (`:16632-16644`).
pub const FBSR_MEMLIST_HEADER_BYTES: usize = 56;
/// `0x81 /* NV01_MEMORY_LIST_SYSTEM */` (`:16637`).
pub const FBSR_MEMLIST_CLASS: u32 = 0x81;
/// `0x40000010 /* NONCONTIGUOUS | PCI | NO_MAP */` (`:16638`).
pub const FBSR_MEMLIST_FLAGS: u32 = 0x4000_0010;
/// `dispSave_ = IOMalloc(0x10000)` (`:16518`).
pub const DISP_SAVE_BYTES: u64 = 0x10000;
/// Display RAMIN block stride (`off += 4096`, `1024` words) (`:16623`).
pub const DISP_SAVE_BLOCK: u64 = 4096;

/// `srCtrl(... 0x20800ac3, {1})` — stop channel scheduling (`:16617`).
pub const SR_CTRL_FIFO: u32 = 0x2080_0ac3;
/// `srCtrl(... 0x20800ac2, ...)` — FBSR_INIT (`:16668`).
pub const SR_CTRL_FBSR_INIT: u32 = 0x2080_0ac2;
/// `0x110040` GSP mailbox 0 (`:16693`).
pub const GSP_MBOX0: u32 = 0x0011_0040;
/// `mbox == 0x80000000` — GSP-RM acknowledged the unload (`:16693`).
pub const GSP_MBOX0_READY: u32 = 0x8000_0000;
/// `0x001fa828` WPR2 high word read after the booter unload (`:16814`).
pub const WPR2_HI: u32 = 0x001f_a828;
/// `nvgsp::falcon::kBase + 0x80` — FALCON_OS (`:16856`).
pub const FALCON_OS: u32 = 0x0011_0080;
/// `0x00111388` bit 7 — RISC-V active (`:16860`).
pub const RISC_V_ACTIVE: u32 = 0x0011_1388;
/// `1U << 7`.
pub const RISC_V_ACTIVE_BIT: u32 = 1 << 7;
/// `0x001103c0` / `0x001100f4` — GSP falcon reset (`:16749`).
pub const GSP_RESET_CTRL: u32 = 0x0011_03c0;
/// See [`GSP_RESET_CTRL`].
pub const GSP_RESET_LINE: u32 = 0x0011_00f4;
/// `0x008403c0` / `0x008400f4` — SEC2 falcon reset (`:16790`).
pub const SEC2_RESET_CTRL: u32 = 0x0084_03c0;
/// See [`SEC2_RESET_CTRL`].
pub const SEC2_RESET_LINE: u32 = 0x0084_00f4;

/// Allocation sizes `srStageBuffers` computes before touching DMA memory.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SrStagePlan {
    /// `srBytes = (frtsOffset + frtsSize) - (nonWprHeapOffset + nonWprHeapSize)`
    /// (`:16488-16489`).
    pub sr_bytes: u64,
    /// `radixLayout(srBytes).tableBytes`.
    pub radix_table_bytes: u64,
    /// `radixLayout(srBytes).paddedDataBytes`.
    pub radix_data_bytes: u64,
    /// `rsvd` — the gap between `fbFreeLimit_` and the non-WPR heap (`:16512-16514`).
    pub rsvd_bytes: u64,
    /// `fbsrBytes = (nonWprHeapSize + rsvd + vgaWorkspaceSize + 4095) & ~4095`
    /// (`:16515-16516`).
    pub fbsr_bytes: u64,
    /// `srMeta_.allocate(4096, true)` (`:16494`).
    pub meta_bytes: u64,
    /// `0x10000` for `dispSave_`.
    pub disp_save_bytes: u64,
}

/// Why [`sr_stage_plan`] refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SrStageError {
    /// `!gsp_.metadata()` (`:16487`).
    NoMeta,
    /// `!booterUnload_.ready()` (`:16487`).
    BooterNotReady,
    /// `!dispInstOffset_` (`:16487`).
    NoDisplayInstance,
    /// `(frtsOffset + frtsSize) < (nonWprHeapOffset + nonWprHeapSize)`.
    /// The C++ subtracts unsigned 64-bit; a wrapped size cannot produce a valid
    /// radix layout, so the port fails closed.
    SrBytesUnderflow,
    /// One of the sums overflowed `u64`.
    Overflow,
    /// `radixLayout` rejected `srBytes` (`:16491`).
    Radix(RadixError),
    /// `fbsrBytes == 0` (`:16517`).
    FbsrZero,
}

impl core::fmt::Display for SrStageError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for SrStageError {}

/// Pure half of `srStageBuffers` (`:16484-16530`).
pub fn sr_stage_plan(
    meta: Option<&nvgsp_fw::WprMeta>,
    booter_ready: bool,
    disp_inst_offset: u64,
    fb_free_limit: u64,
) -> Result<SrStagePlan, SrStageError> {
    let meta = meta.ok_or(SrStageError::NoMeta)?;
    if !booter_ready {
        return Err(SrStageError::BooterNotReady);
    }
    if disp_inst_offset == 0 {
        return Err(SrStageError::NoDisplayInstance);
    }
    let lo = meta
        .non_wpr_heap_offset
        .checked_add(meta.non_wpr_heap_size)
        .ok_or(SrStageError::Overflow)?;
    let hi = meta
        .frts_offset
        .checked_add(meta.frts_size)
        .ok_or(SrStageError::Overflow)?;
    let sr_bytes = hi.checked_sub(lo).ok_or(SrStageError::SrBytesUnderflow)?;
    let radix = radix_layout(sr_bytes).map_err(SrStageError::Radix)?;
    // `fbFreeLimit_ && meta->nonWprHeapOffset > fbFreeLimit_ + 1`
    // (`:16513-16514`); the C++ reads `fbFreeLimit_` as a VRAM offset (0 = none).
    let rsvd = match fb_free_limit.checked_add(1) {
        Some(after_limit) if fb_free_limit != 0 && meta.non_wpr_heap_offset > after_limit => {
            meta.non_wpr_heap_offset - after_limit
        }
        _ => 0,
    };
    let fbsr_sum = meta
        .non_wpr_heap_size
        .checked_add(rsvd)
        .and_then(|v| v.checked_add(meta.vga_workspace_size))
        .and_then(|v| v.checked_add(4095))
        .ok_or(SrStageError::Overflow)?;
    let fbsr_bytes = fbsr_sum & !4095u64;
    if fbsr_bytes == 0 {
        return Err(SrStageError::FbsrZero);
    }
    Ok(SrStagePlan {
        sr_bytes,
        radix_table_bytes: radix.table_bytes,
        radix_data_bytes: radix.padded_data_bytes,
        rsvd_bytes: rsvd,
        fbsr_bytes,
        meta_bytes: SR_META_BYTES,
        disp_save_bytes: DISP_SAVE_BYTES,
    })
}

/// `parseBooterLoad(kBooterUnloadAd10x)` on the build-time blob from
/// `nvgsp-fw`. Fails closed when no image was supplied.
pub fn unload_view() -> Result<BooterView<'static>, BooterParseError> {
    parse_booter_load(UNLOAD_AD10X)
}

/// The FBSR memory list `srSuspend` hands to `userRpcLarge(4, ...)`
/// (`:16632-16651`).
///
/// Layout: seven words (`client, device, kFbsrMemlist, class, flags, 0, 0`),
/// `length` at +32, `pages` at +40, `desc = pages << 16` at +48, then one 64-bit
/// PFN per page from +56.
pub fn build_fbsr_memlist(
    client: u32,
    device: u32,
    fbsr_bytes: u64,
    pfns: &[u64],
) -> Option<Vec<u8>> {
    let pages_u64 = fbsr_bytes / 4096;
    if pages_u64 == 0 || pages_u64 > u64::from(u32::MAX) {
        return None;
    }
    let pages = pages_u64 as u32;
    if pfns.len() != pages as usize {
        return None;
    }
    let bytes = FBSR_MEMLIST_HEADER_BYTES.checked_add(pfns.len().checked_mul(8)?)?;
    let mut out = vec![0u8; bytes];
    let words = [
        client,
        device,
        FBSR_MEMLIST,
        FBSR_MEMLIST_CLASS,
        FBSR_MEMLIST_FLAGS,
        0,
        0,
    ];
    for (i, w) in words.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    out[32..40].copy_from_slice(&fbsr_bytes.to_le_bytes());
    out[40..44].copy_from_slice(&pages.to_le_bytes());
    // `const UInt32 desc = pages << 16;  // idr 0, length = pages` — 32-bit
    // shift, so a very large page count truncates exactly like the C++.
    out[48..52].copy_from_slice(&pages.wrapping_shl(16).to_le_bytes());
    for (i, pfn) in pfns.iter().enumerate() {
        let at = FBSR_MEMLIST_HEADER_BYTES + i * 8;
        out[at..at + 8].copy_from_slice(&pfn.to_le_bytes());
    }
    Some(out)
}

/// `srStageBuffers()` (`:16484-16530`): the plan, the trait allocation and the
/// four properties, in source order.
fn sr_stage_buffers(m: &mut Machine<'_>) -> bool {
    if m.state.sr_buffers_ready {
        return true;
    }
    // `if (!meta || !booterUnload_.ready() || !dispInstOffset_) return false;`
    // — the C++ short-circuits, so `unload_ready()` is not called without meta.
    let Some(meta) = m.state.gsp_meta else {
        return false;
    };
    let ready = m.booter.unload_ready();
    if !ready || m.state.disp_inst_offset == 0 {
        return false;
    }
    let plan = match sr_stage_plan(
        Some(&meta),
        ready,
        m.state.disp_inst_offset,
        m.state.fb_free_limit,
    ) {
        Ok(plan) => plan,
        Err(_) => return false,
    };
    let bus = m.booter.stage_sr_buffers(&plan);
    m.props.set_u64("NVGspControl-sr-data-bytes", plan.sr_bytes);
    m.props
        .set_u64("NVGspControl-sr-fbsr-bytes", plan.fbsr_bytes);
    m.props
        .set_u64("NVGspControl-sr-rsvd-bytes", plan.rsvd_bytes);
    m.props.set_bool("NVGspControl-sr-buffers", bus.is_some());
    match bus {
        Some(bus) => {
            m.state.sr_meta_bus = bus;
            m.state.sr_fbsr_bytes = plan.fbsr_bytes;
            m.state.sr_buffers_ready = true;
            true
        }
        None => {
            // `srData_.release(); srRadix_.release(); srMeta_.release();
            // fbsrBuf_.release();` — the metadata address is 0 afterwards, which
            // is what a later forced `srSuspend` tests at `:16609`.
            m.state.sr_meta_bus = 0;
            m.state.sr_fbsr_bytes = 0;
            false
        }
    }
}

/// `srSuspend(force)` (`:16600-16720`).
pub fn sr_suspend(m: &mut Machine<'_>, force: bool) -> IoReturn {
    if m.state.native615_attempted {
        return IoReturn::Busy;
    }
    m.state.sr_step = 1;
    m.props.set_bool("NVGspControl-sr-force-unload", force);
    m.props.set_u32("NVGspControl-sr-step", m.state.sr_step);
    if !sr_stage_buffers(m) {
        m.props.set_bool("NVGspControl-sr-stage-failed", true);
        // A reset may still tear the old WPR2 down with metadata from the
        // previous attempt; only a missing meta stops it (`:16607-16609`).
        if !force || m.state.sr_meta_bus == 0 {
            return IoReturn::NoMemory;
        }
    } else {
        m.props.set_bool("NVGspControl-sr-stage-failed", false);
    }

    // 1. stop channel scheduling (`:16614-16619`).
    {
        let st = m.rpc.sr_ctrl(
            m.state.internal_client,
            m.state.internal_subdevice,
            SR_CTRL_FIFO,
            &[1],
        );
        m.props.set_u32("NVGspControl-sr-fifo-off", st);
    }
    m.state.sr_step = 2;

    // 2. our own VRAM: display RAMIN (RAMHT, ctxdmas, core/window PBs)
    //    (`:16621-16627`).
    let mut saved = true;
    let mut off = 0u64;
    while saved && off < DISP_SAVE_BYTES {
        saved = m.vram.access(m.state.disp_inst_offset + off, 1024, false);
        off += DISP_SAVE_BLOCK;
    }
    m.props.set_bool("NVGspControl-sr-disp-saved", saved);
    m.state.sr_step = 3;

    // 3. FBSR: memlist over fbsrBuf_ + FBSR_INIT (`:16629-16680`).
    {
        let pages = (m.state.sr_fbsr_bytes / 4096) as u32;
        let pfns = m.vram.fbsr_pages(pages);
        let memlist = pfns.as_deref().and_then(|pfns| {
            build_fbsr_memlist(
                m.state.internal_client,
                m.state.internal_device,
                m.state.sr_fbsr_bytes,
                pfns,
            )
        });
        let reply = match memlist {
            Some(bytes) => m.rpc.user_rpc_large(4, &bytes),
            None => RpcReply::failed(IoReturn::BadArgument),
        };
        m.props
            .set_u32("NVGspControl-sr-memlist-kr", reply.status.raw());
        m.props
            .set_u32("NVGspControl-sr-memlist-result", reply.result);
        if reply.status != IoReturn::Success || reply.result != 0 {
            m.props.set_bool("NVGspControl-sr-memlist-forced", force);
            if !force {
                return IoReturn::IoError;
            }
        }
        let mut params = [0u8; 24];
        params[0..4].copy_from_slice(&m.state.internal_client.to_le_bytes());
        params[4..8].copy_from_slice(&FBSR_MEMLIST.to_le_bytes());
        // params[8] = bEnteringGcoffState = 0
        params[16..24].copy_from_slice(&m.state.sr_meta_bus.to_le_bytes());
        let st = m.rpc.sr_ctrl(
            m.state.internal_client,
            m.state.internal_subdevice,
            SR_CTRL_FBSR_INIT,
            &params,
        );
        m.props.set_u32("NVGspControl-sr-fbsr-init", st);
        let mut f = [0u8; 16];
        f[0..4].copy_from_slice(&m.state.internal_client.to_le_bytes());
        f[4..8].copy_from_slice(&m.state.internal_device.to_le_bytes());
        f[8..12].copy_from_slice(&FBSR_MEMLIST.to_le_bytes());
        m.rpc.user_rpc(10, &f);
        if st != 0 {
            m.props.set_bool("NVGspControl-sr-fbsr-forced", force);
            if !force {
                return IoReturn::IoError;
            }
        }
    }
    m.state.sr_step = 4;
    m.clock.sleep_ms(200);

    // 4. UNLOADING_GUEST_DRIVER {bInPMTransition 1, bGc6Entering 0, newLevel 3}
    //    (`:16683-16701`).
    {
        let reply = m.rpc.user_rpc(47, &[1, 0, 0, 0, 3, 0, 0, 0]);
        m.props
            .set_u32("NVGspControl-sr-unload-rpc", reply.status.raw());
        m.props
            .set_u32("NVGspControl-sr-unload-result", reply.result);
        let mut mbox = 0u32;
        for _ in 0..2000 {
            if let Some(v) = m.mmio.read32(GSP_MBOX0) {
                mbox = v;
                if v == GSP_MBOX0_READY {
                    break;
                }
            }
            m.clock.sleep_ms(1);
        }
        m.props.set_u32("NVGspControl-sr-gsp-mbox0", mbox);
        if mbox != GSP_MBOX0_READY {
            m.props.set_bool("NVGspControl-sr-unload-forced", force);
            if !force {
                return IoReturn::Timeout;
            }
        }
    }
    m.state.sleeping = true; // GSP-RM is gone: fence every RPC path
    m.state.sr_step = 5;

    // 5. GSP falcon reset + FWSEC-SB + SEC2 Booter Unload (`:16705-16717`).
    let u = execute_unload(m);
    m.state.sr_step = if u.is_success() {
        6
    } else {
        0x80 | m.state.sr_step
    };
    m.props.set_u32("NVGspControl-sr-step", m.state.sr_step);
    m.state.sr_suspended = u.is_success();
    if !u.is_success() {
        // 0.180.12: the GSP is not gone after a failed unload; leaving
        // sleeping_ set fenced every later RPC/fence call until reboot.
        m.state.sleeping = false;
    }
    u
}

/// `executeUnload()` (`:16722-16825`).
pub(crate) fn execute_unload(m: &mut Machine<'_>) -> IoReturn {
    if !m.mmio.map_bar0() {
        return IoReturn::NoResources;
    }
    let prep = m.booter.prepare_vbios();
    m.props
        .set_u32("NVGspControl-sr-rom-shadow", prep.rom_shadow | 1);
    m.props
        .set_bool("NVGspControl-sr-rom-shadow-ok", prep.rom_shadow_ok);

    // GSP falcon reset, then FWSEC-SB (restore pre-OS apps; non-fatal).
    let gsp_reset = prep.ok && m.state.gsp_meta.is_some() && m.booter.gsp_falcon_reset(prep.boot0);
    let mut sb_ok = false;
    let mut sb_scratch = u32::MAX;
    if gsp_reset {
        let fwsec = m.booter.fwsec_sb(prep.dma_image_size);
        if fwsec.staged {
            sb_scratch = fwsec.scratch;
            sb_ok = (fwsec.scratch & 0xffff) == 0;
        }
    }

    // SEC2 reset + Booter Unload with the SR metadata. A hung GSP can leave
    // SEC2/the booter in a state where the first attempt fails; reset GSP's
    // falcon again and retry once without re-running FWSEC-SB.
    let mut attempts = 0u32;
    let mut unload_ok = false;
    let mut gsp_reset_attempt = gsp_reset;
    let mut last = BooterOutcome::default();
    for attempt in 1..=2u32 {
        if unload_ok {
            break;
        }
        attempts += 1;
        if attempt > 1 {
            m.clock.sleep_us(1000);
            gsp_reset_attempt =
                prep.ok && m.state.gsp_meta.is_some() && m.booter.gsp_falcon_reset(prep.boot0);
            m.props
                .set_bool("NVGspControl-sr-unload-gsp-reset-retry", gsp_reset_attempt);
        }
        let sec2: Sec2Outcome = m.booter.sec2_sequence(prep.boot0, gsp_reset_attempt);
        let sec2_ok = sec2.boot;
        m.props.set_bool("NVGspControl-sr-unload-sec2", sec2_ok);
        m.props
            .set_bool("NVGspControl-sr-unload-sec2-pulse", sec2.pulse);
        m.props
            .set_bool("NVGspControl-sr-unload-sec2-idle", sec2.idle_write);
        m.props
            .set_bool("NVGspControl-sr-unload-sec2-poll", sec2.poll);
        m.props.set_u32("NVGspControl-sr-unload-sec2-bcr", sec2.bcr);
        m.props
            .set_bool("NVGspControl-sr-unload-sec2-read", sec2.read);
        m.props
            .set_bool("NVGspControl-sr-unload-sec2-boot", sec2.boot);
        m.props.set_u32(
            "NVGspControl-sr-unload-sec2-idle-val",
            m.mmio.read32(0x0084_1668).unwrap_or(u32::MAX),
        );
        let mut stage = 0u32;
        if sec2_ok {
            last = m.booter.execute_booter_unload(m.state.sr_meta_bus);
            stage = last.stage;
            unload_ok = last.ok;
        }
        // `booterStage` is reset per attempt; `res` is not, so a short-circuited
        // attempt republishes the previous mailbox (`:16806-16811`).
        m.props
            .set_u32("NVGspControl-sr-unload-booter-stage", stage);
        m.props
            .set_u32("NVGspControl-sr-unload-booter-mbox0", last.mailbox0);
    }
    let wpr2_hi = m.mmio.read32(WPR2_HI).unwrap_or(u32::MAX);
    m.mmio.release_bar0();
    m.props.set_bool("NVGspControl-sr-sb-ok", sb_ok);
    m.props.set_u32("NVGspControl-sr-sb-scratch", sb_scratch);
    m.props
        .set_bool("NVGspControl-sr-unload-gsp-reset", gsp_reset);
    m.props.set_u32("NVGspControl-sr-unload-attempts", attempts);
    m.props
        .set_bool("NVGspControl-sr-booter-unload-ok", unload_ok);
    m.props
        .set_u32("NVGspControl-sr-booter-unload-mbox0", last.mailbox0);
    m.props.set_u32("NVGspControl-sr-wpr2-hi-after", wpr2_hi);
    if unload_ok && wpr2_hi == 0 {
        IoReturn::Success
    } else {
        IoReturn::IoError
    }
}

/// `srResume()` (`:16827-16908`).
pub fn sr_resume(m: &mut Machine<'_>) -> IoReturn {
    if !m.state.sr_suspended || !m.state.have_pci {
        return IoReturn::NotReady;
    }
    m.booter.set_sr_args(true);
    if !m.mmio.map_bar0() {
        return IoReturn::NoResources;
    }
    m.pcie.ensure_bus_master();

    // SEC2 reset chain: `read(kBoot0) && resetPulse && write && sec2Poll &&
    // read(bcr) && write(boot0)` (`:16837-16842`).
    let boot0 = m.booter.read_boot0();
    let sec2 = m.booter.sec2_sequence(boot0.unwrap_or(0), boot0.is_some());

    m.state.init_done = false;
    m.state.gmc_init_ready = false;
    m.state.gmc_hs_resume_deadline = 0;
    m.state.gmc_config_custom = false;

    let load = if sec2.boot {
        m.booter.execute_booter_load(m.state.sr_meta_bus)
    } else {
        BooterOutcome::default()
    };
    let load_ok = load.ok;
    let mut os_ok = false;
    if load_ok {
        let version = m.booter.app_version();
        os_ok = m.mmio.write32(FALCON_OS, version);
    }
    let active = os_ok && m.booter.riscv_active();
    m.mmio.release_bar0();
    m.props.set_bool("NVGspControl-sr-load-ok", load_ok);
    m.props.set_u32("NVGspControl-sr-load-mbox0", load.mailbox0);
    m.props.set_bool("NVGspControl-sr-riscv-active", active);
    if !active {
        return IoReturn::IoError;
    }

    // GSP-RM restores its queues; unfence and wait for INIT_DONE.
    m.state.sleeping = false;
    m.props.set_bool("NVGspControl-sleeping", false);
    let mut init = false;
    let mut ms = 0u32;
    while ms < 20000 {
        let report = m.gpu.poll_status();
        init = report.init_done;
        if init {
            break;
        }
        m.clock.sleep_ms(5);
        ms += 5;
    }
    m.props.set_bool("NVGspControl-sr-init-done", init);
    if !init {
        return IoReturn::Timeout;
    }

    // Our VRAM back, channel scheduling back on.
    let mut restored = true;
    let mut off = 0u64;
    while restored && off < DISP_SAVE_BYTES {
        restored = m.vram.access(m.state.disp_inst_offset + off, 1024, true);
        off += DISP_SAVE_BLOCK;
    }
    m.props.set_bool("NVGspControl-sr-disp-restored", restored);
    let fifo_on = m.rpc.sr_ctrl(
        m.state.internal_client,
        m.state.internal_subdevice,
        SR_CTRL_FIFO,
        &[0],
    );
    m.props.set_u32("NVGspControl-sr-fifo-on", fifo_on);

    // 0.100.1: GSP-RM restored its interrupt state; re-arm our MSI vectors.
    m.pcie.drop_interrupts();
    let rearmed = m.pcie.arm_interrupts();
    m.props.set_bool("NVGspControl-sr-msi-rearmed", rearmed);
    m.booter.set_sr_args(false);
    m.state.sr_suspended = false;
    m.state.sr_buffers_ready = false;
    m.state.sr_meta_bus = 0;
    m.state.sr_fbsr_bytes = 0;
    IoReturn::Success
}

/// `srCycle()` (`:17528-17540`).
pub fn sr_cycle(m: &mut Machine<'_>) -> IoReturn {
    let s = sr_suspend(m, false);
    m.props.set_u32("NVGspControl-sr-cycle-suspend", s.raw());
    if !s.is_success() {
        return s;
    }
    m.clock.sleep_ms(500);
    let r = sr_resume(m);
    m.props.set_u32("NVGspControl-sr-cycle-resume", r.raw());
    if !r.is_success() {
        return r;
    }
    let code = m.gpu.modeset_head0();
    m.props.set_u32("NVGspControl-sr-cycle-modeset", code);
    IoReturn::Success
}

/// The five `srStep_` values a caller can observe in
/// `NVGspControl-sr-step`, plus the failure encoding `0x80 | step`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SrStep {
    /// `srStep_ = 1` — buffers staged, about to stop the FIFO.
    Staged = 1,
    /// `srStep_ = 2` — display RAMIN saved.
    DisplaySaved = 2,
    /// `srStep_ = 3` — FBSR memlist/FBSR_INIT.
    FbsrInit = 3,
    /// `srStep_ = 4` — UNLOADING_GUEST_DRIVER.
    GuestUnload = 4,
    /// `srStep_ = 5` — GSP falcon reset + booter unload.
    BooterUnload = 5,
    /// `srStep_ = 6` — `executeUnload` returned success.
    Complete = 6,
}

impl SrStep {
    /// Decode a raw `srStep_` value: `Ok(step)` for 1..=6, `Err((step, raw))`
    /// for the `0x80 | step` failure form, and `Err((0, raw))` otherwise.
    pub fn decode(raw: u32) -> Result<SrStep, (u32, u32)> {
        match raw {
            1 => Ok(SrStep::Staged),
            2 => Ok(SrStep::DisplaySaved),
            3 => Ok(SrStep::FbsrInit),
            4 => Ok(SrStep::GuestUnload),
            5 => Ok(SrStep::BooterUnload),
            6 => Ok(SrStep::Complete),
            other => Err((other & 0x7f, other)),
        }
    }
}
