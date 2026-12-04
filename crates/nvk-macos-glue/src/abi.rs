//! NVGspControl kernel-ABI glue: selectors, exact request/response layouts,
//! version gating and the IOKit user-client boundary.
//!
//! Source of truth: `vk-macos/nvkmd_macos.c` (the selector table in the file
//! header at lines 5-24 and each `IOConnectCallMethod` call site) plus the
//! BAR0/PTIMER, bind-window and suballocation arithmetic that runs in user
//! space before the call.
//!
//! The kext ABI is a pair of untyped buffers:
//! `IOConnectCallMethod(conn, selector, scalars_in, scalar_count, struct_in,
//! struct_in_size, scalars_out, &scalar_out_count, struct_out, &struct_out_size)`.
//! Every request below records the scalar words and the struct bytes the C
//! glue sends, so a shim can hand them straight to IOKit and a mock can check
//! them byte for byte. No IOKit types are used here; [`KextUserClient`] is the
//! boundary.

use core::fmt;

/// Kernel PTE / bind granularity before kext ABI 114, and the VRAM alloc
/// granularity in `macos_dev_alloc_mem` (`nvkmd_macos.c:66-74, 1108`).
pub const GRAN: u64 = 0x0020_0000;
/// Arena bind granularity from kext ABI 114 on (`nvkmd_macos.c:1489`).
pub const BIND_GRAN_64K: u64 = 0x0001_0000;
/// The kext caps one fence wait at 5 s; longer waits loop
/// (`nvkmd_macos.c:73-74, 228-252`).
pub const WAIT_CHUNK_US: u64 = 5_000_000;
/// GPU VA arena handed to NVK (`nvkmd_macos.c:66-71`).
pub const ARENA_BASE: u64 = 0x0028_0000_0000;
pub const REPLAY_BASE: u64 = 0x2F_0000_0000;
pub const ARENA_END: u64 = 0x0030_0000_0000;
/// Suballocation limits (`nvkmd_macos.c:115-124`).
pub const SUB_MAX: u64 = 1 << 20;
pub const SUB_ALIGN: u64 = 4096;
pub const SLAB_TAG: u64 = 1 << 32;
/// Push-slot bookkeeping for GPU-side semaphore acquires
/// (`nvkmd_macos.c:157-171`).
pub const ACQ_MAX: usize = 8;
pub const ACQ_SLOTS: usize = 1024;
pub const ACQ_SLOT_BYTES: usize = 64;
pub const ACQ_SLOT_DWORDS: usize = 16;
/// Dwords of one `SEM_ADDR_LO .. SEM_EXECUTE` acquire block.
pub const ACQ_WORDS: usize = 6;
/// Segments per selector-21 call (`nvkmd_macos_submit.h:6`).
pub const EXEC_MAX: usize = 64;
/// Per-segment flag recognised by the kext (`nvkmd_macos_submit.h:5`).
pub const EXEC_NO_PREFETCH: u32 = 1 << 0;
/// `IOConnectMapMemory64` memory types (`nvkmd_macos.c:539`).
pub const MAP_SYS_BASE: u32 = 0x1000;
pub const MAP_VRAM_BASE: u32 = 0x4000_0000;
pub const MAP_TYPE_HANDLE_LIMIT: u32 = 0x1000;
/// GPU PTIMER registers peeked for timestamps (`nvkmd_macos.c:1183-1185`).
pub const PTIMER_LO_OFFSET: u32 = 0x9400;
pub const PTIMER_HI_OFFSET: u32 = 0x9410;
/// `hi >= 0xbad00000` means the PRI read failed (`nvkmd_macos.c:1187`).
pub const PTIMER_PRI_ERROR_MIN: u32 = 0xbad0_0000;

/// User-client selectors used by the macOS backend.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[repr(u32)]
pub enum Selector {
    /// selector 8: BAR0 peek `{offset, count}` (PTIMER).
    #[default]
    PeekBar0 = 8,
    /// selector 17: kernel-built async GR submit. Documented in the source
    /// header but not used by this backend; kept so the map is complete.
    GrSubmitAsync = 17,
    /// selector 18: GR fence wait `{seq, timeout_us}`.
    GrFenceWait = 18,
    /// selector 20: legacy/page-wise VA bind `{va, phys, bytes, flags}`.
    VaBind = 20,
    /// selector 21: `execSegments`, scalar engine + segment array -> seq.
    ExecSegments = 21,
    /// selector 22: `memAlloc {bytes, domain}` -> `{handle, phys}`.
    MemAlloc = 22,
    /// selector 23: `memFree {handle}`.
    MemFree = 23,
    /// selector 24: `vaBindObject {handle, va, kind, off, range}`.
    VaBindObject = 24,
    /// selector 25: `vaUnbind {va, bytes}` (kext >= 0.109).
    VaUnbind = 25,
    /// selector 26: `memInfo` -> `{heap, vram used, sys used}` (>= 0.109).
    MemInfo = 26,
    /// selector 27: `present {handle, offset, pitch, width, height, format}`
    /// (>= 0.110).
    Present = 27,
    /// selector 28: `presentStop` (>= 0.110).
    PresentStop = 28,
    /// selector 29: CE fence wait `{seq, timeout_us}` (>= 0.112).
    CeFenceWait = 29,
    /// selector 36: "did another client submit to GR since our last
    /// submission?" (>= 0.145).
    CtxStateLost = 36,
}

impl Selector {
    pub const ALL: [Selector; 14] = [
        Selector::PeekBar0,
        Selector::GrSubmitAsync,
        Selector::GrFenceWait,
        Selector::VaBind,
        Selector::ExecSegments,
        Selector::MemAlloc,
        Selector::MemFree,
        Selector::VaBindObject,
        Selector::VaUnbind,
        Selector::MemInfo,
        Selector::Present,
        Selector::PresentStop,
        Selector::CeFenceWait,
        Selector::CtxStateLost,
    ];

    pub const fn raw(self) -> u32 {
        self as u32
    }

    pub fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            8 => Selector::PeekBar0,
            17 => Selector::GrSubmitAsync,
            18 => Selector::GrFenceWait,
            20 => Selector::VaBind,
            21 => Selector::ExecSegments,
            22 => Selector::MemAlloc,
            23 => Selector::MemFree,
            24 => Selector::VaBindObject,
            25 => Selector::VaUnbind,
            26 => Selector::MemInfo,
            27 => Selector::Present,
            28 => Selector::PresentStop,
            29 => Selector::CeFenceWait,
            36 => Selector::CtxStateLost,
            _ => return None,
        })
    }

    /// True for selectors the backend actually calls.
    pub const fn is_used(self) -> bool {
        !matches!(self, Selector::GrSubmitAsync)
    }
}

/// Kernel engine index in selector 21 (`nvkmd_macos.c:152-155`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    Gr = 0,
    Ce = 1,
}

impl Engine {
    pub const fn raw(self) -> u64 {
        self as u64
    }

    /// Selector used to wait on this engine's fence (18 / 29).
    pub const fn fence_selector(self) -> Selector {
        match self {
            Engine::Gr => Selector::GrFenceWait,
            Engine::Ce => Selector::CeFenceWait,
        }
    }
}

/// Selector-22 memory domain (`nvkmd_macos.c:10, 1109`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemDomain {
    /// domain 0: device-local VRAM.
    Vram,
    /// domain 1: system memory.
    Sys,
    /// domain 2: CPU-visible VRAM through the BAR1 window (kext >= 0.123).
    CpuVram,
}

impl MemDomain {
    pub const fn raw(self) -> u64 {
        match self {
            MemDomain::Vram => 0,
            MemDomain::Sys => 1,
            MemDomain::CpuVram => 2,
        }
    }

    /// `cpu_vram ? 2 : sys ? 1 : 0` (`nvkmd_macos.c:1109`).
    pub const fn for_flags(sys: bool, cpu_vram: bool) -> Self {
        if cpu_vram {
            MemDomain::CpuVram
        } else if sys {
            MemDomain::Sys
        } else {
            MemDomain::Vram
        }
    }
}

/// `kern_return_t` values the backend reacts to.
///
/// Numeric values are Darwin's `IOReturn.h` constants; everything not listed
/// stays `Other(raw)` so a new failure is never silently treated as success.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum KernReturn {
    /// `kIOReturnSuccess`.
    #[default]
    Success,
    Error,
    NoMemory,
    NoResources,
    NoDevice,
    NotPrivileged,
    BadArgument,
    ExclusiveAccess,
    Unsupported,
    InternalError,
    IoError,
    Busy,
    Timeout,
    NotReady,
    Other(i32),
}

impl KernReturn {
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            0 => KernReturn::Success,
            x if x == 0xe000_02bc_u32 as i32 => KernReturn::Error,
            x if x == 0xe000_02bd_u32 as i32 => KernReturn::NoMemory,
            x if x == 0xe000_02be_u32 as i32 => KernReturn::NoResources,
            x if x == 0xe000_02c0_u32 as i32 => KernReturn::NoDevice,
            x if x == 0xe000_02c1_u32 as i32 => KernReturn::NotPrivileged,
            x if x == 0xe000_02c2_u32 as i32 => KernReturn::BadArgument,
            x if x == 0xe000_02c5_u32 as i32 => KernReturn::ExclusiveAccess,
            x if x == 0xe000_02c7_u32 as i32 => KernReturn::Unsupported,
            x if x == 0xe000_02c9_u32 as i32 => KernReturn::InternalError,
            x if x == 0xe000_02ca_u32 as i32 => KernReturn::IoError,
            x if x == 0xe000_02d5_u32 as i32 => KernReturn::Busy,
            x if x == 0xe000_02d6_u32 as i32 => KernReturn::Timeout,
            x if x == 0xe000_02d8_u32 as i32 => KernReturn::NotReady,
            other => KernReturn::Other(other),
        }
    }

    pub const fn raw(self) -> i32 {
        match self {
            KernReturn::Success => 0,
            KernReturn::Error => 0xe000_02bc_u32 as i32,
            KernReturn::NoMemory => 0xe000_02bd_u32 as i32,
            KernReturn::NoResources => 0xe000_02be_u32 as i32,
            KernReturn::NoDevice => 0xe000_02c0_u32 as i32,
            KernReturn::NotPrivileged => 0xe000_02c1_u32 as i32,
            KernReturn::BadArgument => 0xe000_02c2_u32 as i32,
            KernReturn::ExclusiveAccess => 0xe000_02c5_u32 as i32,
            KernReturn::Unsupported => 0xe000_02c7_u32 as i32,
            KernReturn::InternalError => 0xe000_02c9_u32 as i32,
            KernReturn::IoError => 0xe000_02ca_u32 as i32,
            KernReturn::Busy => 0xe000_02d5_u32 as i32,
            KernReturn::Timeout => 0xe000_02d6_u32 as i32,
            KernReturn::NotReady => 0xe000_02d8_u32 as i32,
            KernReturn::Other(other) => other,
        }
    }

    pub const fn is_success(self) -> bool {
        matches!(self, KernReturn::Success)
    }
}

impl fmt::Display for KernReturn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:08x}", self.raw() as u32)
    }
}

/// Kext feature levels implied by the `NVGspControl-abi` property.
///
/// The C code reads one integer property and derives every capability from
/// it (`nvkmd_macos.c:1483-1501`); the per-selector "since" comments are kept
/// as documentation only.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KextAbi(u64);

impl KextAbi {
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u64 {
        self.0
    }

    /// 64 KiB arena pages from ABI 114, otherwise 2 MiB.
    pub const fn bind_granularity(self) -> u64 {
        if self.0 >= 114 { BIND_GRAN_64K } else { GRAN }
    }

    /// selectors 25/26.
    pub const fn has_mem_info(self) -> bool {
        self.0 >= 109
    }

    /// selector 27/28.
    pub const fn has_present(self) -> bool {
        self.0 >= 110
    }

    /// selector 29 and the copy-engine ring.
    pub const fn has_ce(self) -> bool {
        self.0 >= 112
    }

    /// selector 22 domain 2 + the `NVGspControl-vram-cpu-bytes` property.
    pub const fn has_cpu_vram(self) -> bool {
        self.0 >= 123
    }

    /// `NVGspControl-gr-sem-va` / `-ce-sem-va`. The source comment says
    /// 0.128.0 but the code gates on `abi >= 123`; the code is authoritative
    /// here (`nvkmd_macos.c:1496-1501`).
    pub const fn has_fence_sem_va(self) -> bool {
        self.0 >= 123
    }

    /// selector 36.
    pub const fn has_ctx_state_query(self) -> bool {
        self.0 >= 145
    }
}

/// Device properties read out of the IORegistry (`nvkmd_macos.c:1274-1294`).
pub mod properties {
    pub const ABI: &str = "NVGspControl-abi";
    pub const EXEC_SEGMENT_FLAGS: &str = "NVGspControl-exec-segment-flags";
    pub const VRAM_CPU_BYTES: &str = "NVGspControl-vram-cpu-bytes";
    pub const GR_SEM_VA: &str = "NVGspControl-gr-sem-va";
    pub const CE_SEM_VA: &str = "NVGspControl-ce-sem-va";
    pub const RC_COUNT: &str = "NVGspControl-rc-count";
    pub const GR_PERSISTENT: &str = "NVGspControl-gr-persistent";
    pub const GPU_RESET_COUNT: &str = "NVGspControl-gpu-reset-count";
    pub const RC_EXCEPT_TYPE: &str = "NVGspControl-rc-except-type";
    pub const RC_ENGINE: &str = "NVGspControl-rc-engine";
    pub const RC_CHID: &str = "NVGspControl-rc-chid";
    pub const RC_MMU_FAULT_LO: &str = "NVGspControl-rc-mmu-fault-lo";
    pub const RC_MMU_FAULT_HI: &str = "NVGspControl-rc-mmu-fault-hi";
    pub const RC_MMU_FAULT_TYPE: &str = "NVGspControl-rc-mmu-fault-type";

    /// Every property string the backend reads, in source order.
    pub const ALL: [&str; 14] = [
        ABI,
        EXEC_SEGMENT_FLAGS,
        VRAM_CPU_BYTES,
        GR_SEM_VA,
        CE_SEM_VA,
        RC_COUNT,
        GR_PERSISTENT,
        GPU_RESET_COUNT,
        RC_EXCEPT_TYPE,
        RC_ENGINE,
        RC_CHID,
        RC_MMU_FAULT_LO,
        RC_MMU_FAULT_HI,
        RC_MMU_FAULT_TYPE,
    ];
}

/// Human name for an Xid reported in the RC record (`nvkmd_macos.c:1296-1310`).
pub const fn xid_description(xid: u64) -> &'static str {
    match xid {
        8 => "GPU stopped processing (timeout)",
        13 => "graphics engine exception",
        31 => "GPU memory page fault",
        32 => "invalid or corrupted push buffer",
        43 => "GPU stopped processing",
        45 => "preemptive cleanup",
        69 => "graphics engine class error",
        _ => "robust channel error",
    }
}

/// One selector-21 segment: `{u64 va, u32 dwords, u32 flags}` (16 bytes).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ExecSegment {
    pub va: u64,
    pub dwords: u32,
    pub flags: u32,
}

impl ExecSegment {
    pub const BYTES: usize = 16;

    pub const fn new(va: u64, dwords: u32, flags: u32) -> Self {
        Self { va, dwords, flags }
    }

    pub fn to_bytes(self) -> [u8; Self::BYTES] {
        let mut out = [0u8; Self::BYTES];
        out[0..8].copy_from_slice(&self.va.to_le_bytes());
        out[8..12].copy_from_slice(&self.dwords.to_le_bytes());
        out[12..16].copy_from_slice(&self.flags.to_le_bytes());
        out
    }
}

/// Selector-27 payload (`nvkmd_macos.c:1246-1247`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PresentParams {
    pub handle: u32,
    pub offset: u64,
    pub pitch: u32,
    pub width: u32,
    pub height: u32,
    pub wnd_format: u32,
}

/// Selector-22 reply `{handle, phys}`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MemAllocReply {
    pub handle: u32,
    pub phys: u64,
}

/// Selector-26 reply `{heap, vram used, sys used}`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MemInfoReply {
    pub heap_bytes: u64,
    pub vram_used_bytes: u64,
    pub sys_used_bytes: u64,
}

/// One typed kext request.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Request {
    /// selector 8.
    PeekBar0 { offset: u32, count: u32 },
    /// selectors 18/29. `timeout_us` is clamped to 5 s on the wire.
    FenceWait {
        engine: Engine,
        seq: u32,
        timeout_us: u64,
    },
    /// selector 20.
    VaBind {
        va: u64,
        phys: u64,
        bytes: u64,
        flags: u32,
    },
    /// selector 24.
    VaBindObject {
        handle: u32,
        va: u64,
        kind: u8,
        mem_offset: u64,
        range: u64,
    },
    /// selector 25.
    VaUnbind { va: u64, bytes: u64 },
    /// selector 22.
    MemAlloc { bytes: u64, domain: MemDomain },
    /// selector 23.
    MemFree { handle: u32 },
    /// selector 26.
    MemInfo,
    /// selector 21.
    ExecSegments {
        engine: Engine,
        segments: Vec<ExecSegment>,
    },
    /// selector 27. `system_memory` is the kext-side precondition checked
    /// before the call (`mem->sys` -> `VK_ERROR_SURFACE_LOST_KHR`).
    Present {
        params: PresentParams,
        system_memory: bool,
    },
    /// selector 28.
    PresentStop,
    /// selector 36.
    CtxStateLost,
}

/// A request encoded for [`KextUserClient::call`].
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct EncodedRequest {
    pub selector: Selector,
    pub scalars: Vec<u64>,
    pub struct_in: Vec<u8>,
    pub out_scalars: usize,
    pub out_struct: usize,
}

impl Request {
    pub fn encode(&self) -> EncodedRequest {
        let mut e = EncodedRequest::default();
        match self {
            Request::PeekBar0 { offset, count } => {
                e.selector = Selector::PeekBar0;
                e.scalars = vec![u64::from(*offset), u64::from(*count)];
                e.out_struct = 4;
            }
            Request::FenceWait {
                engine,
                seq,
                timeout_us,
            } => {
                e.selector = engine.fence_selector();
                e.scalars = vec![u64::from(*seq), (*timeout_us).min(WAIT_CHUNK_US)];
                e.out_scalars = 1;
            }
            Request::VaBind {
                va,
                phys,
                bytes,
                flags,
            } => {
                e.selector = Selector::VaBind;
                e.scalars = vec![*va, *phys, *bytes, u64::from(*flags)];
            }
            Request::VaBindObject {
                handle,
                va,
                kind,
                mem_offset,
                range,
            } => {
                e.selector = Selector::VaBindObject;
                e.scalars = vec![
                    u64::from(*handle),
                    *va,
                    u64::from(*kind),
                    *mem_offset,
                    *range,
                ];
            }
            Request::VaUnbind { va, bytes } => {
                e.selector = Selector::VaUnbind;
                e.scalars = vec![*va, *bytes];
            }
            Request::MemAlloc { bytes, domain } => {
                e.selector = Selector::MemAlloc;
                e.scalars = vec![*bytes, domain.raw()];
                e.out_scalars = 2;
            }
            Request::MemFree { handle } => {
                e.selector = Selector::MemFree;
                e.scalars = vec![u64::from(*handle)];
            }
            Request::MemInfo => {
                e.selector = Selector::MemInfo;
                e.out_scalars = 3;
            }
            Request::ExecSegments { engine, segments } => {
                e.selector = Selector::ExecSegments;
                e.scalars = vec![engine.raw()];
                e.struct_in = Vec::with_capacity(segments.len() * ExecSegment::BYTES);
                for seg in segments {
                    e.struct_in.extend_from_slice(&seg.to_bytes());
                }
                e.out_scalars = 1;
            }
            Request::Present {
                params,
                system_memory: _,
            } => {
                e.selector = Selector::Present;
                e.scalars = vec![
                    u64::from(params.handle),
                    params.offset,
                    u64::from(params.pitch),
                    u64::from(params.width),
                    u64::from(params.height),
                    u64::from(params.wnd_format),
                ];
            }
            Request::PresentStop => {
                e.selector = Selector::PresentStop;
            }
            Request::CtxStateLost => {
                e.selector = Selector::CtxStateLost;
                e.out_scalars = 1;
            }
        }
        e
    }
}

/// Result of one raw user-client call.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct CallResult {
    pub ret: KernReturn,
    pub scalars: Vec<u64>,
    pub struct_out: Vec<u8>,
}

/// The IOKit boundary: exactly one `IOConnectCallMethod`.
pub trait KextUserClient {
    fn call(
        &mut self,
        selector: Selector,
        scalars_in: &[u64],
        struct_in: &[u8],
        scalars_out: &mut [u64],
        struct_out: &mut [u8],
    ) -> KernReturn;
}

/// Fence-wait outcome (`kext_fence_wait_once`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WaitError {
    /// `kIOReturnTimeout`; the caller may retry until its deadline.
    Timeout,
    /// Any other failure: the C code also calls
    /// `nvkmd_macos_report_device_lost` before mapping it to
    /// `VK_ERROR_DEVICE_LOST`.
    DeviceLost,
}

/// Selector-27 outcome as `nvkmd_macos_mem_present` maps it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KextPresentError {
    OutOfDate,
    SurfaceLost,
}

/// Typed client over [`KextUserClient`].
pub struct Kext<C: KextUserClient> {
    client: C,
}

impl<C: KextUserClient> Kext<C> {
    pub fn new(client: C) -> Self {
        Self { client }
    }

    pub fn client(&self) -> &C {
        &self.client
    }

    pub fn client_mut(&mut self) -> &mut C {
        &mut self.client
    }

    pub fn into_client(self) -> C {
        self.client
    }

    /// Encode and dispatch, returning the untouched reply buffers.
    pub fn raw(&mut self, request: &Request) -> CallResult {
        let encoded = request.encode();
        let mut scalars = vec![0u64; encoded.out_scalars];
        let mut struct_out = vec![0u8; encoded.out_struct];
        let ret = self.client.call(
            encoded.selector,
            &encoded.scalars,
            &encoded.struct_in,
            &mut scalars,
            &mut struct_out,
        );
        CallResult {
            ret,
            scalars,
            struct_out,
        }
    }

    /// selector 8. `None` when the call failed or the kext did not write
    /// exactly one 32-bit word (`nvkmd_macos.c:254-261`).
    pub fn peek(&mut self, offset: u32) -> Option<u32> {
        let mut result = self.raw(&Request::PeekBar0 { offset, count: 1 });
        if !result.ret.is_success() || result.struct_out.len() != 4 {
            return None;
        }
        let bytes: [u8; 4] = result
            .struct_out
            .drain(..4)
            .collect::<Vec<_>>()
            .try_into()
            .ok()?;
        Some(u32::from_le_bytes(bytes))
    }

    /// selector 18/29, one 5 s-clamped wait.
    pub fn fence_wait_once(
        &mut self,
        engine: Engine,
        seq: u32,
        timeout_us: u64,
    ) -> Result<(), WaitError> {
        let result = self.raw(&Request::FenceWait {
            engine,
            seq,
            timeout_us,
        });
        match result.ret {
            KernReturn::Success => Ok(()),
            KernReturn::Timeout => Err(WaitError::Timeout),
            _ => Err(WaitError::DeviceLost),
        }
    }

    /// selector 20.
    pub fn va_bind(&mut self, va: u64, phys: u64, bytes: u64, flags: u32) -> bool {
        self.raw(&Request::VaBind {
            va,
            phys,
            bytes,
            flags,
        })
        .ret
        .is_success()
    }

    /// selector 24.
    pub fn va_bind_object(
        &mut self,
        handle: u32,
        va: u64,
        kind: u8,
        mem_offset: u64,
        range: u64,
    ) -> bool {
        self.raw(&Request::VaBindObject {
            handle,
            va,
            kind,
            mem_offset,
            range,
        })
        .ret
        .is_success()
    }

    /// selector 25. `Unsupported` is returned unchanged so the caller can run
    /// the per-page selector-20 fallback (`nvkmd_macos.c:288-302`).
    pub fn va_unbind(&mut self, va: u64, bytes: u64) -> Result<(), KernReturn> {
        let result = self.raw(&Request::VaUnbind { va, bytes });
        if result.ret.is_success() {
            Ok(())
        } else {
            Err(result.ret)
        }
    }

    /// selector 22.
    pub fn mem_alloc(&mut self, bytes: u64, domain: MemDomain) -> Option<MemAllocReply> {
        let result = self.raw(&Request::MemAlloc { bytes, domain });
        if !result.ret.is_success() || result.scalars.len() < 2 {
            return None;
        }
        Some(MemAllocReply {
            handle: result.scalars[0] as u32,
            phys: result.scalars[1],
        })
    }

    /// selector 23. The C code ignores the return value.
    pub fn mem_free(&mut self, handle: u32) {
        let _ = self.raw(&Request::MemFree { handle });
    }

    /// selector 26.
    pub fn mem_info(&mut self) -> Option<MemInfoReply> {
        let result = self.raw(&Request::MemInfo);
        if !result.ret.is_success() || result.scalars.len() < 3 {
            return None;
        }
        Some(MemInfoReply {
            heap_bytes: result.scalars[0],
            vram_used_bytes: result.scalars[1],
            sys_used_bytes: result.scalars[2],
        })
    }

    /// selector 21. `None` on failure or a short reply.
    pub fn exec_segments(&mut self, engine: Engine, segments: &[ExecSegment]) -> Option<u32> {
        let result = self.raw(&Request::ExecSegments {
            engine,
            segments: segments.to_vec(),
        });
        if !result.ret.is_success() || result.scalars.is_empty() {
            return None;
        }
        Some(result.scalars[0] as u32)
    }

    /// selector 27, including the system-memory precondition and the
    /// `kIOReturnBadArgument` -> `VK_ERROR_OUT_OF_DATE_KHR` mapping.
    pub fn present(
        &mut self,
        params: PresentParams,
        system_memory: bool,
    ) -> Result<(), KextPresentError> {
        if system_memory {
            return Err(KextPresentError::SurfaceLost);
        }
        let result = self.raw(&Request::Present {
            params,
            system_memory,
        });
        match result.ret {
            KernReturn::Success => Ok(()),
            KernReturn::BadArgument => Err(KextPresentError::OutOfDate),
            _ => Err(KextPresentError::SurfaceLost),
        }
    }

    /// selector 28.
    pub fn present_stop(&mut self) {
        let _ = self.raw(&Request::PresentStop);
    }

    /// selector 36. Any failure reads as "no other client" (`false`), which is
    /// what `nvkmd_macos_ctx_state_lost` does.
    pub fn ctx_state_lost(&mut self) -> bool {
        let result = self.raw(&Request::CtxStateLost);
        result.ret.is_success() && result.scalars.first().copied().unwrap_or(0) != 0
    }
}

/// `IOConnectMapMemory64` memory type for a kernel object handle
/// (`nvkmd_macos.c:539, 553`).
pub const fn map_type(handle: u32) -> u32 {
    if handle < MAP_TYPE_HANDLE_LIMIT {
        MAP_SYS_BASE | handle
    } else {
        MAP_VRAM_BASE | handle
    }
}

/// Cache options requested for a mapping. `macos_mem_map` asks for
/// `kIOMapAnywhere` plus `kIOMapWriteCombineCache` for BAR1 VRAM only, because
/// IOKit lets the caller's cache bits override the kext's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MapOptions {
    pub anywhere: bool,
    pub write_combine: bool,
}

pub const fn map_options(cpu_vram: bool) -> MapOptions {
    MapOptions {
        anywhere: true,
        write_combine: cpu_vram,
    }
}

/// Result of the VA bind-window arithmetic in `macos_va_bind_mem`
/// (`nvkmd_macos.c:586-608`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BindWindow {
    pub addr: u64,
    pub mem_offset: u64,
    pub range: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BindError {
    /// VA and memory offset do not share the bind-granule phase.
    PhaseMismatch,
    /// A clamp would have to produce an empty or wrapped range (the C code
    /// would underflow here; the port refuses instead).
    OutOfRange,
}

/// Port of the bind-window computation. `va_size` is the reservation length
/// and `mem_size` the object length; the two clamps keep the kext from writing
/// a neighbouring allocation's PTEs (the Xid-31 fix).
pub fn bind_window(
    va_addr: u64,
    va_offset: u64,
    mem_offset: u64,
    range: u64,
    gran: u64,
    mem_size: u64,
    va_size: u64,
) -> Result<BindWindow, BindError> {
    debug_assert!(gran.is_power_of_two());
    let mut addr = va_addr + va_offset;
    let mut mem_offset = mem_offset;
    if (addr ^ mem_offset) & (gran - 1) != 0 {
        return Err(BindError::PhaseMismatch);
    }
    let head = addr & (gran - 1);
    addr -= head;
    mem_offset -= head;
    let mut range = align64(range + head, gran);
    if mem_offset >= mem_size {
        return Err(BindError::OutOfRange);
    }
    if mem_offset + range > mem_size {
        range = mem_size - mem_offset;
    }
    if addr < va_addr {
        return Err(BindError::OutOfRange);
    }
    if addr + range > va_addr + va_size {
        range = va_addr + va_size - addr;
    }
    if range == 0 {
        return Err(BindError::OutOfRange);
    }
    Ok(BindWindow {
        addr,
        mem_offset,
        range,
    })
}

/// Whole-granule range an unbind covers (`macos_va_unbind`,
/// `nvkmd_macos.c:622-635`): partial ranges stay mapped because a neighbouring
/// suballocation may still use the page. `None` means "nothing to unbind".
pub const fn unbind_range(addr: u64, range: u64, gran: u64) -> Option<(u64, u64)> {
    let start = align64(addr, gran);
    let end = addr.saturating_add(range) & !(gran - 1);
    if end > start {
        Some((start, end))
    } else {
        None
    }
}

/// Whole-granule page list a legacy unbind walks (`nvkmd_macos.c:298-301`).
pub fn legacy_unbind_pages(va: u64, bytes: u64, gran: u64) -> Vec<u64> {
    let mut pages = Vec::new();
    let mut addr = va;
    while addr < va + bytes {
        pages.push(addr);
        addr += gran;
    }
    pages
}

/// Suballocation sizing: system memory uses 4 KiB sub-objects, VRAM one whole
/// bind granule so a kinded rebind maps only that object
/// (`nvkmd_macos.c:1030-1038`).
pub const fn suballoc_layout(size: u64, align: u64, sys: bool, gran: u64) -> (u64, u64) {
    let sub_align = if sys { SUB_ALIGN } else { gran };
    let size = align64(size, sub_align);
    let align = if align > sub_align { align } else { sub_align };
    (size, align)
}

/// `align64` from `u_math.h`.
pub const fn align64(value: u64, align: u64) -> u64 {
    (value + align - 1) & !(align - 1)
}

/// PTIMER sample combination from the three BAR0 reads
/// (`nvkmd_macos.c:1177-1193`). `None` means "fall back to the CPU clock".
pub const fn ptimer_from_samples(hi: u32, lo: u32, hi2: u32) -> Option<u64> {
    if hi != hi2 {
        return None;
    }
    if hi >= PTIMER_PRI_ERROR_MIN || (hi | lo) == 0 {
        return None;
    }
    Some(((hi as u64) << 32) | lo as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selector_numbers_match_source_header() {
        assert_eq!(Selector::PeekBar0.raw(), 8);
        assert_eq!(Selector::ExecSegments.raw(), 21);
        assert_eq!(Selector::CtxStateLost.raw(), 36);
        assert_eq!(Selector::from_raw(21), Some(Selector::ExecSegments));
        assert_eq!(Selector::from_raw(19), None);
    }

    #[test]
    fn kern_return_roundtrips() {
        for value in [
            KernReturn::Success,
            KernReturn::NoMemory,
            KernReturn::BadArgument,
            KernReturn::Unsupported,
            KernReturn::Timeout,
            KernReturn::NotReady,
            KernReturn::Other(7),
        ] {
            assert_eq!(KernReturn::from_raw(value.raw()), value);
        }
        assert_eq!(KernReturn::NoMemory.raw() as u32, 0xe000_02bd);
        assert_eq!(KernReturn::Unsupported.raw() as u32, 0xe000_02c7);
        assert_eq!(KernReturn::Timeout.raw() as u32, 0xe000_02d6);
    }

    #[test]
    fn abi_granularity_and_features() {
        assert_eq!(KextAbi::new(113).bind_granularity(), GRAN);
        assert_eq!(KextAbi::new(114).bind_granularity(), BIND_GRAN_64K);
        assert!(!KextAbi::new(122).has_cpu_vram());
        assert!(KextAbi::new(123).has_cpu_vram());
        assert!(KextAbi::new(123).has_fence_sem_va());
        assert!(!KextAbi::new(144).has_ctx_state_query());
        assert!(KextAbi::new(145).has_ctx_state_query());
    }

    #[test]
    fn suballoc_rules() {
        assert_eq!(suballoc_layout(100, 16, true, GRAN), (4096, 4096));
        assert_eq!(
            suballoc_layout(100, 16, false, BIND_GRAN_64K),
            (BIND_GRAN_64K, BIND_GRAN_64K)
        );
        assert_eq!(suballoc_layout(100, 0, false, GRAN), (GRAN, GRAN));
    }

    #[test]
    fn bind_window_phase_and_clamps() {
        let ws = bind_window(0x1000_0000, 0, 0, 0x4000, GRAN, 0x1000_0000, 0x1000_0000)
            .expect("aligned");
        assert_eq!(ws.addr, 0x1000_0000);
        assert_eq!(ws.mem_offset, 0);
        assert_eq!(ws.range, GRAN);

        assert_eq!(
            bind_window(
                0x1000_0000,
                0x1000,
                0,
                0x4000,
                GRAN,
                0x1000_0000,
                0x1000_0000
            ),
            Err(BindError::PhaseMismatch)
        );

        // Object tail clamp: request runs past the object.
        let tail = bind_window(0x1000_0000, 0, 0, GRAN + 0x1000, GRAN, GRAN, GRAN * 4)
            .expect("object clamp");
        assert_eq!(tail.range, GRAN);

        // Reservation clamp: the 2 MiB arena chunk from nvk_mem_arena.h.
        let arena = bind_window(0x1000_0000, 0, 0, 0x20_0000, GRAN, 0x20_0000, 0x2_0000)
            .expect("reservation clamp");
        assert_eq!(arena.range, 0x2_0000);
    }

    #[test]
    fn legacy_unbind_is_pagewise() {
        assert_eq!(
            legacy_unbind_pages(0x1000_0000, 4 * GRAN, GRAN),
            vec![0x1000_0000, 0x1020_0000, 0x1040_0000, 0x1060_0000]
        );
        assert!(legacy_unbind_pages(0x1000_0000, 0, GRAN).is_empty());
    }

    #[test]
    fn unbind_range_rounds_to_whole_granules() {
        assert_eq!(
            unbind_range(0x1000_0000, GRAN, GRAN),
            Some((0x1000_0000, 0x1020_0000))
        );
        assert_eq!(
            unbind_range(0x1000_1000, 0x1000, GRAN),
            None,
            "a partial page is left mapped"
        );
        assert_eq!(
            unbind_range(0x1000_1000, GRAN, GRAN),
            None,
            "start and end collapse to the same granule"
        );
        assert_eq!(
            unbind_range(0x1000_1000, 0x40_0000, GRAN),
            Some((0x1020_0000, 0x1040_0000)),
            "only whole granules are unbound"
        );
    }

    #[test]
    fn map_types_and_options() {
        assert_eq!(map_type(0), 0x1000);
        assert_eq!(map_type(5), 0x1005);
        assert_eq!(map_type(0x1000), 0x4000_1000);
        assert_eq!(map_type(0xfe), 0x10fe);
        assert!(map_options(true).write_combine);
        assert!(!map_options(false).write_combine);
    }

    #[test]
    fn ptimer_samples() {
        assert_eq!(ptimer_from_samples(1, 2, 1), Some((1 << 32) | 2));
        assert_eq!(ptimer_from_samples(1, 2, 2), None);
        assert_eq!(ptimer_from_samples(0, 0, 0), None);
        assert_eq!(ptimer_from_samples(0xbad0_0000, 1, 0xbad0_0000), None);
    }

    #[test]
    fn xid_names() {
        assert_eq!(xid_description(31), "GPU memory page fault");
        assert_eq!(xid_description(8), "GPU stopped processing (timeout)");
        assert_eq!(xid_description(999), "robust channel error");
    }

    #[test]
    fn property_list_is_complete_and_unique() {
        assert_eq!(properties::ALL.len(), 14);
        let mut seen = properties::ALL.to_vec();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), properties::ALL.len());
        for name in properties::ALL {
            assert!(name.starts_with("NVGspControl-"), "{name}");
        }
    }

    #[test]
    fn selector_map_is_unique_and_used() {
        let mut raw: Vec<u32> = Selector::ALL.iter().map(|s| s.raw()).collect();
        raw.sort_unstable();
        raw.dedup();
        assert_eq!(raw.len(), Selector::ALL.len());
        for selector in Selector::ALL {
            assert_eq!(Selector::from_raw(selector.raw()), Some(selector));
        }
        assert!(!Selector::GrSubmitAsync.is_used());
        assert!(Selector::ExecSegments.is_used());
    }
}
