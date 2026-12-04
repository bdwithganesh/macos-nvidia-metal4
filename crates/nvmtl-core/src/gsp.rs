//! `NVGspControl` user-client selectors, typed request layouts, handle flags
//! and error classification.
//!
//! Source: `NVMTLDriver/NVMTLGsp.m`
//!
//! * selectors — G:22-23, 590; plus the inline selector numbers 18, 37, 40,
//!   45, 47, 48 used at G:1969, 579, 428, 531, 309, 455/469/475/486
//! * `nvMapType` — G:36-38
//! * `NVGSP_ARENA_BASE`, `NVGSP_STAGE_BYTES` — G:19-20
//! * `NVGSP_USER_VA_BASE/END`, `kMaxUserBufs`, `kMaxUFree` — G:588-590
//! * `ExecSegments` segment struct — G:1574, 1954
//! * `ceFenceWait` — G:1581-1585
//! * `nv615Alloc` — G:306-334 (kind bits at 56)
//! * `nvGspStaging` — G:496-515
//! * `heapAllocChunks` / `heapAllocFlags` — G:710-829 (user mem bind)
//! * `nv615Submit` / `nvGr615WaitSeq` — G:451-494
//! * `nvGspValidate` generation probe — G:574-582
//! * `nvGspOwnChannel` — G:419-430
//! * handle flag bits — G:703, 767, 798, 837, 841, 860-862
//! * failure kinds — G:65-69, 86-93
//! * `callMethod` recovery policy — G:362-394
//!
//! `IOConnectCallMethod` is the boundary: it takes a `uint64_t` scalar array
//! and an optional raw struct. The structs here are `#[repr(C)]` and their
//! byte images are part of the contract; `size_of`/`offset_of!` tests pin
//! them.

use core::fmt;

/// `kIOReturn*` values from `IOKit/IOReturn.h`: `err_system(0x38) |
/// err_sub(0) | code` = `0xE0000000 | code`.
pub const KERN_SUCCESS: i32 = 0;
pub const KIORETURN_BAD_ARGUMENT: i32 = 0xE000_02C2u32 as i32;
pub const KIORETURN_BUSY: i32 = 0xE000_02D5u32 as i32;
pub const KIORETURN_TIMEOUT: i32 = 0xE000_02D6u32 as i32;
pub const KIORETURN_OFFLINE: i32 = 0xE000_02D7u32 as i32;
pub const KIORETURN_NOT_READY: i32 = 0xE000_02D8u32 as i32;
pub const KIORETURN_NO_SPACE: i32 = 0xE000_02DBu32 as i32;
pub const KIORETURN_UNSUPPORTED: i32 = 0xE000_02C7u32 as i32;

/// `NVGSP_ARENA_BASE` (G:19).
pub const NVGSP_ARENA_BASE: u64 = 0x28_0000_0000;
/// `NVGSP_STAGE_BYTES` (G:20).
pub const NVGSP_STAGE_BYTES: u64 = 22 << 20;
/// `NVGSP_USER_VA_BASE` (G:588).
pub const NVGSP_USER_VA_BASE: u64 = 0x2C_0000_0000;
/// `NVGSP_USER_VA_END` (G:589).
pub const NVGSP_USER_VA_END: u64 = 0x2F_0000_0000;
/// `kMaxUserBufs` (G:590).
pub const MAX_USER_BUFS: usize = 16384;
/// `kMaxUFree` (G:590).
pub const MAX_USER_FREE: usize = 16384;
/// `NV615_STAGE_BYTES` (G:157).
pub const NV615_STAGE_BYTES: u64 = 6 << 20;
/// `NV615_HEAP_SLAB` (G:161).
pub const NV615_HEAP_SLAB: u64 = 32 << 20;
/// `NV615_BIG_MAX` (G:163).
pub const NV615_BIG_MAX: u64 = 512 << 20;
/// `NV615_HEAP_SLABS` (G:164).
pub const NV615_HEAP_SLABS: usize = 60;
/// `NV615_WINDOW_BYTES` (G:285).
pub const NV615_WINDOW_BYTES: u64 = 16384 << 20;
/// `NVGSP_CE_SUBCH` (G:34).
pub const NVGSP_CE_SUBCH: u32 = 4;
/// Default fence timeout, 2 s (`NVMTL_FENCE_US` unset; G:30-34).
pub const DEFAULT_FENCE_TIMEOUT_US: u64 = 2_000_000;

/// `NVGspControl` selectors (G:22-23, 590 and the inline numbers).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum Selector {
    /// Selector 21: submit a method stream on engine 0 (GR) or 1 (CE)
    /// (G:23, 1575-1578).
    ExecSegments = 21,
    /// Selector 22: allocate a kernel memory object (`{bytes, align}`).
    MemAlloc = 22,
    /// Selector 23: free a handle.
    MemFree = 23,
    /// Selector 24: bind an object at a VA (`{handle, va, kind}`).
    VaBindObj = 24,
    /// Selector 29: wait for a CE fence (G:23, 1583).
    CeFenceWait = 29,
    /// Selector 33: bind process pages at a VA (`kSelUserMemBind`, G:590).
    UserMemBind = 33,
    /// Selector 37: read the reset generation (G:359, 579).
    Generation = 37,
    /// Selector 38: adopt an existing object (`kSelMemAdopt`).
    MemAdopt = 38,
    /// Selector 40: request an owned GR channel (G:428).
    OwnChannel = 40,
    /// Selector 45: native615 client create; `op = 3` (G:531).
    Native615Create = 45,
    /// Selector 47: native615 alloc/free (G:309).
    Native615Alloc = 47,
    /// Selector 48: native615 submit/wait (G:455, 475, 486).
    Native615Submit = 48,
    /// Selector 18: GR fence wait (G:1969).
    FenceWait = 18,
}

impl Selector {
    pub fn raw(self) -> u32 {
        self as u32
    }
}

/// `nvMapType` (G:36-38): map type for `IOConnectMapMemory64`; handles below
/// 0x1000 use the small range, everything else the 0x40000000 range.
pub fn map_type(handle: u32) -> u32 {
    if handle < 0x1000 {
        0x1000 | handle
    } else {
        0x4000_0000 | handle
    }
}

/// Handle flag bits (`NVUserBuf.handle`).
pub const HANDLE_KEXT_SYS: u32 = 0x8000_0000;
pub const HANDLE_WRAPPED: u32 = 0x4000_0000;
pub const HANDLE_NATIVE615: u32 = 0x2000_0000;
pub const HANDLE_INDEX_MASK: u32 = 0x7FFF_FFFF;

/// What a `NVUserBuf.handle` refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleKind {
    /// A user-page binding from selector 33; the low 31 bits are the kext
    /// handle.
    User,
    /// A kext `SYS` object (`IOConnectMapMemory` mapping), G:731.
    KextSysObject,
    /// An IOSurface/NoCopy page wrap; never freed through `nvHeapFree`
    /// (G:837).
    WrappedSurface,
    /// A native615 slab suballocation; released through the free list
    /// (G:841-856).
    Native615,
}

/// Classify a handle. The C tests the flags in this order (G:837, 841, 860).
pub fn handle_kind(handle: u32) -> HandleKind {
    if handle & HANDLE_KEXT_SYS != 0 {
        HandleKind::KextSysObject
    } else if handle & HANDLE_WRAPPED != 0 {
        HandleKind::WrappedSurface
    } else if handle & HANDLE_NATIVE615 != 0 {
        HandleKind::Native615
    } else {
        HandleKind::User
    }
}

/// Low handle number with the client flag bits removed. The C masks with
/// `0x7fffffff` only for handles that do not carry the native615 bit
/// (G:841, 861); for those the result is the same.
pub fn handle_index(handle: u32) -> u32 {
    handle & !(HANDLE_KEXT_SYS | HANDLE_WRAPPED | HANDLE_NATIVE615)
}

/// `execSegments`' segment struct (G:1574, 1954): `{ va, dw, pad }`, 16 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Segment {
    pub va: u64,
    pub dwords: u32,
    pub pad: u32,
}

impl Segment {
    pub const BYTES: usize = 16;

    pub const fn new(va: u64, dwords: u32) -> Self {
        Self { va, dwords, pad: 0 }
    }

    /// Little-endian byte image passed as the struct input.
    pub fn to_le_bytes(self) -> [u8; Self::BYTES] {
        let mut b = [0u8; Self::BYTES];
        b[0..8].copy_from_slice(&self.va.to_le_bytes());
        b[8..12].copy_from_slice(&self.dwords.to_le_bytes());
        b[12..16].copy_from_slice(&self.pad.to_le_bytes());
        b
    }
}

/// `execSegments` scalar input: engine 0 = GR, 1 = CE (G:1575, 1959).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecSegments {
    pub engine: u64,
    pub segment: Segment,
}

impl ExecSegments {
    pub fn scalars(self) -> [u64; 1] {
        [self.engine]
    }
}

/// `GR_ENGINE` / `CE_ENGINE` (G:1575, 1959).
pub const ENGINE_GR: u64 = 0;
pub const ENGINE_CE: u64 = 1;

/// `ceFenceWait` (G:1581-1585): `{fence, timeout_us}` in, one u64 out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CeFenceWait {
    pub fence: u64,
    pub timeout_us: u64,
}

impl CeFenceWait {
    pub fn scalars(self) -> [u64; 2] {
        [self.fence, self.timeout_us]
    }
}

/// Selector 18 GR fence wait, same shape (G:1967-1969).
pub type GrFenceWait = CeFenceWait;

/// Selector 22 `memAlloc` (G:497, 712): `{bytes, align}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemAlloc {
    pub bytes: u64,
    pub align: u64,
}

impl MemAlloc {
    /// The staging/chunk allocation always passes alignment 1 (G:497, 712).
    pub const fn aligned_one(bytes: u64) -> Self {
        Self { bytes, align: 1 }
    }

    pub fn scalars(self) -> [u64; 2] {
        [self.bytes, self.align]
    }
}

/// Selector 24 `vaBindObject` (G:502, 720): `{handle, va, kind}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VaBindObj {
    pub handle: u64,
    pub va: u64,
    pub kind: u64,
}

impl VaBindObj {
    pub fn scalars(self) -> [u64; 3] {
        [self.handle, self.va, self.kind]
    }
}

/// Selector 33 `userMemBind` (G:815): `{cpu_addr, len, va, flags}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserMemBind {
    pub cpu: u64,
    pub len: u64,
    pub va: u64,
    pub flags: u64,
}

impl UserMemBind {
    /// `nvHeapAllocShared` passes flag `0x200` (G:739-746): GPU L2-cacheable
    /// system memory.
    pub const FLAG_L2_CACHEABLE: u64 = 0x200;

    pub fn scalars(self) -> [u64; 4] {
        [self.cpu, self.len, self.va, self.flags]
    }
}

/// Selector 45 native615 create: `op = 3` (G:529-531).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Native615Create {
    pub op: u64,
}

impl Native615Create {
    pub const CREATE: Self = Self { op: 3 };

    pub fn scalars(self) -> [u64; 1] {
        [self.op]
    }
}

/// Selector 47 native615 alloc/free (G:307-309):
/// `{0, bytes | ((kind & 0x17) << 56)}`; the reply is
/// `{slot, va, size}` and must report `size == bytes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Native615Alloc {
    pub bytes: u64,
    pub kind: u32,
}

impl Native615Alloc {
    /// `(kind & 0x17) << 56` (G:307). Bit 4 is the L2-cacheable request
    /// (`kind | 0x10`, G:292).
    pub fn kind_word(self) -> u64 {
        u64::from(self.kind & 0x17) << 56
    }

    pub fn scalars(self) -> [u64; 2] {
        [0, self.bytes | self.kind_word()]
    }

    /// The kernel reports the allocation size in `out[2]`; a mismatch is a
    /// failure (G:316).
    pub fn reply_ok(self, reply: [u64; 3]) -> bool {
        reply[2] == self.bytes
    }
}

/// Selector 48 native615 submit (G:468-493):
/// `{va, words, flags}`; flags 1 selects asynchronous submission, 0 waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Native615Submit {
    pub va: u64,
    pub words: u64,
    pub flags: u64,
}

impl Native615Submit {
    pub const FLAG_ASYNC: u64 = 1;

    pub const fn sync(va: u64, words: u64) -> Self {
        Self {
            va,
            words,
            flags: 0,
        }
    }

    pub const fn asynchronous(va: u64, words: u64) -> Self {
        Self {
            va,
            words,
            flags: Self::FLAG_ASYNC,
        }
    }

    pub fn scalars(self) -> [u64; 3] {
        [self.va, self.words, self.flags]
    }
}

/// Selector 48 wait: `{seq, 0, 2}` (G:453).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Native615Wait {
    pub seq: u32,
}

impl Native615Wait {
    pub fn scalars(self) -> [u64; 3] {
        [u64::from(self.seq), 0, 2]
    }
}

/// Selector 40 own-channel request: `{1}` (G:426).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnChannel {
    pub enable: u64,
}

impl OwnChannel {
    pub const ENABLE: Self = Self { enable: 1 };

    pub fn scalars(self) -> [u64; 1] {
        [self.enable]
    }
}

/// GPU work failure kinds (`nvNoteGpuFailure`, G:65-69).
pub const GPU_FAILURE_REFUSED: u32 = 1;
pub const GPU_FAILURE_FENCE_TIMEOUT: u32 = 2;

/// Thread-local failure accumulator (G:86-93). `reset` clears the kind only,
/// exactly like `nvGpuFailureReset`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuFailures {
    pub count: u32,
    pub kind: u32,
}

impl GpuFailures {
    pub fn note(&mut self, kind: u32) {
        self.count = self.count.saturating_add(1);
        if kind > self.kind {
            self.kind = kind;
        }
    }

    pub fn reset(&mut self) {
        self.kind = 0;
    }
}

/// `kern_return_t` categories the driver distinguishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KernReturn {
    Success,
    BadArgument,
    Busy,
    Timeout,
    Offline,
    NotReady,
    NoSpace,
    Unsupported,
    Other(i32),
}

/// Classify a `kern_return_t`.
pub fn classify_kern_return(kr: i32) -> KernReturn {
    match kr {
        KERN_SUCCESS => KernReturn::Success,
        KIORETURN_BAD_ARGUMENT => KernReturn::BadArgument,
        KIORETURN_BUSY => KernReturn::Busy,
        KIORETURN_TIMEOUT => KernReturn::Timeout,
        KIORETURN_OFFLINE => KernReturn::Offline,
        KIORETURN_NOT_READY => KernReturn::NotReady,
        KIORETURN_NO_SPACE => KernReturn::NoSpace,
        KIORETURN_UNSUPPORTED => KernReturn::Unsupported,
        other => KernReturn::Other(other),
    }
}

/// What `callMethod` should do after a selector returned `kr` (G:362-394).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// The call succeeded.
    Ok,
    /// `NotReady` while a reset is in progress: retry after a short sleep,
    /// at most 400 times (G:371-374).
    RetryWhileResetBusy,
    /// `Offline` or a stuck `NotReady` with a moved generation: reopen the
    /// client and retry, unless encoding is in progress (G:381-387).
    ReopenAndRetry,
    /// Report the error (G:388-392).
    Fail,
}

/// Pure part of `callMethod`'s recovery decision.
///
/// * `reset_busy` — the kext's `NVGspControl-reset-busy` property.
/// * `generation_moved` — the reset counter differs from the one recorded
///   at open (`nvResetCountNow() != gConnReset`).
/// * `encoding` — `tEncoding != 0`; encoding must never reopen.
/// * `is_exec_segments` — an already-encoded stream is not replayable
///   (G:385-386).
pub fn decide_recovery(
    kr: i32,
    reset_busy: bool,
    generation_moved: bool,
    encoding: bool,
    is_exec_segments: bool,
) -> Recovery {
    if kr == KERN_SUCCESS {
        return Recovery::Ok;
    }
    if kr == KIORETURN_NOT_READY && reset_busy {
        return Recovery::RetryWhileResetBusy;
    }
    let stuck_not_ready = kr == KIORETURN_NOT_READY && !reset_busy && generation_moved;
    if (kr == KIORETURN_OFFLINE || stuck_not_ready) && !encoding {
        if is_exec_segments {
            return Recovery::Fail;
        }
        return Recovery::ReopenAndRetry;
    }
    Recovery::Fail
}

/// Failures the driver logs with a fixed message (or a fixed prefix).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GspError {
    NoService,
    OpenFailed { accelerator: i32, control: i32 },
    MemAlloc,
    VaBind,
    MapStaging,
    ClientCreate(i32),
    NativeAlloc { bytes: u64, kr: i32 },
    NativeMap { slot: u64, kr: i32 },
    ExecSegments,
    CeFenceWait,
    GrFenceWait,
    NoCopyEngine { words: u32 },
    AsyncUnsupported,
    AsyncSubmit { words: u32, kr: i32 },
    Submit { words: u32, va: u64, kr: i32 },
    WaitSeq { seq: u32, kr: i32 },
    NoVa { bytes: u64 },
    OutsideMappedMemory,
    PoolExhausted { what: &'static str },
    ScratchFailed { bytes: u64 },
    ScratchHalvesNotAdjacent { first: u64, second: u64 },
    SelectorFailed { selector: u32, kr: i32 },
}

impl GspError {
    /// `nvNoteGpuFailure` kind for this error: 1 for a refused launch, 2 for
    /// a fence/sequence failure, `None` when the C does not note one.
    pub fn failure_kind(&self) -> Option<u32> {
        match self {
            GspError::NoCopyEngine { .. }
            | GspError::ExecSegments
            | GspError::Submit { .. }
            | GspError::AsyncSubmit { .. }
            | GspError::OutsideMappedMemory => Some(GPU_FAILURE_REFUSED),
            GspError::CeFenceWait
            | GspError::GrFenceWait
            | GspError::WaitSeq { .. }
            | GspError::AsyncUnsupported => Some(GPU_FAILURE_FENCE_TIMEOUT),
            _ => None,
        }
    }
}

impl fmt::Display for GspError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GspError::NoService => write!(f, "no NVGspControl service"),
            GspError::OpenFailed {
                accelerator,
                control,
            } => write!(
                f,
                "open failed (accelerator 0x{accelerator:x}, NVGspControl 0x{control:x})"
            ),
            GspError::MemAlloc => write!(f, "memAlloc failed"),
            GspError::VaBind => write!(f, "vaBindObject failed"),
            GspError::MapStaging => write!(f, "map staging failed"),
            GspError::ClientCreate(kr) => write!(f, "native615 client create -> 0x{kr:x}"),
            GspError::NativeAlloc { bytes, kr } => {
                write!(f, "native615 alloc of {bytes} bytes -> 0x{kr:x}")
            }
            GspError::NativeMap { slot, kr } => {
                write!(f, "native615 map of slot {slot} -> 0x{kr:x}")
            }
            GspError::ExecSegments => write!(f, "execSegments failed"),
            GspError::CeFenceWait => write!(f, "ceFenceWait failed"),
            GspError::GrFenceWait => write!(f, "GR fenceWait failed"),
            GspError::NoCopyEngine { words } => {
                write!(f, "native615 has no copy engine ({words} words refused)")
            }
            GspError::AsyncUnsupported => {
                write!(f, "native615 async submission unsupported by the kernel")
            }
            GspError::AsyncSubmit { words, kr } => {
                write!(f, "native615 async submit of {words} words -> 0x{kr:x}")
            }
            GspError::Submit { words, va, kr } => {
                write!(
                    f,
                    "native615 submit of {words} words at 0x{va:x} -> 0x{kr:x}"
                )
            }
            GspError::WaitSeq { seq, kr } => {
                write!(f, "native615 wait for sequence {seq} -> 0x{kr:x}")
            }
            GspError::NoVa { bytes } => write!(f, "no GPU VA left for {bytes} bytes"),
            GspError::OutsideMappedMemory => write!(f, "copy/fill outside mapped memory"),
            GspError::PoolExhausted { what } => write!(f, "{what} pool exhausted"),
            GspError::ScratchFailed { bytes } => {
                write!(f, "scratch area of {bytes} bytes failed")
            }
            GspError::ScratchHalvesNotAdjacent { first, second } => write!(
                f,
                "native615 scratch halves not adjacent (0x{first:x}, 0x{second:x})"
            ),
            GspError::SelectorFailed { selector, kr } => {
                write!(f, "selector {selector} -> 0x{kr:x}")
            }
        }
    }
}

impl std::error::Error for GspError {}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::size_of;

    #[test]
    fn segment_is_16_bytes() {
        assert_eq!(size_of::<Segment>(), Segment::BYTES);
        assert_eq!(core::mem::offset_of!(Segment, va), 0);
        assert_eq!(core::mem::offset_of!(Segment, dwords), 8);
        assert_eq!(core::mem::offset_of!(Segment, pad), 12);
    }

    #[test]
    fn map_type_ranges() {
        assert_eq!(map_type(0), 0x1000);
        assert_eq!(map_type(0xfff), 0x1fff);
        assert_eq!(map_type(0x1000), 0x4000_1000);
    }
}
