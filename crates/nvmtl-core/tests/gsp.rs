//! `NVGspControl` selector numbers, request byte layouts, handle flags, and
//! the `callMethod` error/recovery classification.

use nvmtl_core::gsp::*;

#[test]
fn selector_values() {
    assert_eq!(Selector::ExecSegments.raw(), 21);
    assert_eq!(Selector::MemAlloc.raw(), 22);
    assert_eq!(Selector::MemFree.raw(), 23);
    assert_eq!(Selector::VaBindObj.raw(), 24);
    assert_eq!(Selector::CeFenceWait.raw(), 29);
    assert_eq!(Selector::UserMemBind.raw(), 33);
    assert_eq!(Selector::Generation.raw(), 37);
    assert_eq!(Selector::MemAdopt.raw(), 38);
    assert_eq!(Selector::OwnChannel.raw(), 40);
    assert_eq!(Selector::Native615Create.raw(), 45);
    assert_eq!(Selector::Native615Alloc.raw(), 47);
    assert_eq!(Selector::Native615Submit.raw(), 48);
    assert_eq!(Selector::FenceWait.raw(), 18);
    assert_eq!(ENGINE_GR, 0);
    assert_eq!(ENGINE_CE, 1);
}

#[test]
fn segment_byte_layout() {
    let seg = Segment::new(0x1122_3344_5566_7788, 0x20);
    assert_eq!(seg.pad, 0);
    assert_eq!(
        seg.to_le_bytes(),
        [
            0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00,
        ]
    );
    // The scalar input and the struct input are separate arguments of
    // IOConnectCallMethod.
    let req = ExecSegments {
        engine: ENGINE_CE,
        segment: seg,
    };
    assert_eq!(req.scalars(), [1]);
    assert_eq!(req.segment.to_le_bytes().len(), 16);
}

#[test]
fn request_scalar_arrays() {
    assert_eq!(
        CeFenceWait {
            fence: 5,
            timeout_us: DEFAULT_FENCE_TIMEOUT_US
        }
        .scalars(),
        [5, 2_000_000]
    );
    assert_eq!(MemAlloc::aligned_one(0x1000).scalars(), [0x1000, 1]);
    assert_eq!(
        VaBindObj {
            handle: 7,
            va: 0x28_0000_0000,
            kind: 0
        }
        .scalars(),
        [7, 0x28_0000_0000, 0]
    );
    assert_eq!(
        UserMemBind {
            cpu: 0x1000,
            len: 0x2000,
            va: 0x2C_0000_0000,
            flags: UserMemBind::FLAG_L2_CACHEABLE
        }
        .scalars(),
        [0x1000, 0x2000, 0x2C_0000_0000, 0x200]
    );
    assert_eq!(Native615Create::CREATE.scalars(), [3]);
    assert_eq!(OwnChannel::ENABLE.scalars(), [1]);
    assert_eq!(Native615Wait { seq: 7 }.scalars(), [7, 0, 2]);
}

#[test]
fn native615_alloc_kind_bits() {
    // kind bits live at 56..59, masked with 0x17 (bit 3 is not part of the
    // encoding).
    let a = Native615Alloc {
        bytes: 0x1000,
        kind: 0x10,
    };
    assert_eq!(a.kind_word(), 0x1000_0000_0000_0000);
    assert_eq!(a.scalars(), [0, 0x1000_0000_0000_1000]);
    assert!(a.reply_ok([1, 0x2A00_0000, 0x1000]));
    assert!(!a.reply_ok([1, 0x2A00_0000, 0x0FFF]));

    assert_eq!(
        Native615Alloc {
            bytes: 1,
            kind: 0x1F
        }
        .kind_word(),
        0x17u64 << 56
    );
    assert_eq!(
        Native615Alloc {
            bytes: 1,
            kind: 0x08
        }
        .kind_word(),
        0
    );
    assert_eq!(
        Native615Alloc {
            bytes: 1,
            kind: 0x04
        }
        .kind_word(),
        0x04u64 << 56
    );
}

#[test]
fn native615_submit_shapes() {
    assert_eq!(Native615Submit::sync(0x2000, 4).scalars(), [0x2000, 4, 0]);
    assert_eq!(
        Native615Submit::asynchronous(0x2000, 4).scalars(),
        [0x2000, 4, 1]
    );
    assert_eq!(Native615Submit::FLAG_ASYNC, 1);
}

#[test]
fn handle_flags_and_kinds() {
    assert_eq!(handle_kind(5), HandleKind::User);
    assert_eq!(handle_kind(0x8000_0005), HandleKind::KextSysObject);
    assert_eq!(handle_kind(0x4000_0005), HandleKind::WrappedSurface);
    assert_eq!(handle_kind(0x2000_0005), HandleKind::Native615);
    // The C tests the SYS bit first, then wrapped, then native615.
    assert_eq!(handle_kind(0xA000_0005), HandleKind::KextSysObject);
    assert_eq!(handle_kind(0x6000_0005), HandleKind::WrappedSurface);
    assert_eq!(handle_index(0x2000_0005), 5);
    assert_eq!(handle_index(0x8000_0005), 5);
    assert_eq!(handle_index(0xE000_0005), 5);
}

#[test]
fn map_type_boundaries() {
    assert_eq!(map_type(0), 0x1000);
    assert_eq!(map_type(1), 0x1001);
    assert_eq!(map_type(0x0FFF), 0x1FFF);
    assert_eq!(map_type(0x1000), 0x4000_1000);
    assert_eq!(map_type(0xFFFF_FFFF), 0xFFFF_FFFF);
}

#[test]
fn kern_return_classification() {
    assert_eq!(classify_kern_return(0), KernReturn::Success);
    assert_eq!(
        classify_kern_return(KIORETURN_BAD_ARGUMENT),
        KernReturn::BadArgument
    );
    assert_eq!(classify_kern_return(KIORETURN_BUSY), KernReturn::Busy);
    assert_eq!(classify_kern_return(KIORETURN_TIMEOUT), KernReturn::Timeout);
    assert_eq!(classify_kern_return(KIORETURN_OFFLINE), KernReturn::Offline);
    assert_eq!(
        classify_kern_return(KIORETURN_NOT_READY),
        KernReturn::NotReady
    );
    assert_eq!(
        classify_kern_return(KIORETURN_NO_SPACE),
        KernReturn::NoSpace
    );
    assert_eq!(
        classify_kern_return(KIORETURN_UNSUPPORTED),
        KernReturn::Unsupported
    );
    assert_eq!(classify_kern_return(0x1234), KernReturn::Other(0x1234));
    // The IOKit common error base is 0xE0000000.
    assert_eq!(KIORETURN_BAD_ARGUMENT, 0xE000_02C2u32 as i32);
    assert_eq!(KIORETURN_OFFLINE, 0xE000_02D7u32 as i32);
    assert_eq!(KIORETURN_NOT_READY, 0xE000_02D8u32 as i32);
}

#[test]
fn recovery_decision_table() {
    let ok = decide_recovery(KERN_SUCCESS, false, false, false, false);
    assert_eq!(ok, Recovery::Ok);

    // NotReady while the reset is still running: bounded retry.
    assert_eq!(
        decide_recovery(KIORETURN_NOT_READY, true, true, false, false),
        Recovery::RetryWhileResetBusy
    );
    // NotReady after the reset finished, generation moved: reopen.
    assert_eq!(
        decide_recovery(KIORETURN_NOT_READY, false, true, false, false),
        Recovery::ReopenAndRetry
    );
    // Same, but encoding must never reopen.
    assert_eq!(
        decide_recovery(KIORETURN_NOT_READY, false, true, true, false),
        Recovery::Fail
    );
    // Offline: reopen, unless encoding.
    assert_eq!(
        decide_recovery(KIORETURN_OFFLINE, false, false, false, false),
        Recovery::ReopenAndRetry
    );
    assert_eq!(
        decide_recovery(KIORETURN_OFFLINE, false, false, true, false),
        Recovery::Fail
    );
    // An already-encoded stream is never replayed.
    assert_eq!(
        decide_recovery(KIORETURN_OFFLINE, false, false, false, true),
        Recovery::Fail
    );
    // NotReady with no reset and no generation move is just an error.
    assert_eq!(
        decide_recovery(KIORETURN_NOT_READY, false, false, false, false),
        Recovery::Fail
    );
    assert_eq!(
        decide_recovery(KIORETURN_BAD_ARGUMENT, false, false, false, false),
        Recovery::Fail
    );
}

#[test]
fn failure_accumulator() {
    let mut f = GpuFailures::default();
    f.note(GPU_FAILURE_REFUSED);
    f.note(GPU_FAILURE_FENCE_TIMEOUT);
    f.note(GPU_FAILURE_REFUSED);
    assert_eq!(f.count, 3);
    assert_eq!(f.kind, GPU_FAILURE_FENCE_TIMEOUT);
    f.reset();
    assert_eq!(f.count, 3); // nvGpuFailureReset clears only the kind
    assert_eq!(f.kind, 0);
}

#[test]
fn gsp_error_messages_and_kinds() {
    assert_eq!(GspError::MemAlloc.to_string(), "memAlloc failed");
    assert_eq!(GspError::VaBind.to_string(), "vaBindObject failed");
    assert_eq!(GspError::MapStaging.to_string(), "map staging failed");
    assert_eq!(GspError::ExecSegments.to_string(), "execSegments failed");
    assert_eq!(GspError::CeFenceWait.to_string(), "ceFenceWait failed");
    assert_eq!(GspError::GrFenceWait.to_string(), "GR fenceWait failed");
    assert_eq!(
        GspError::NoCopyEngine { words: 12 }.to_string(),
        "native615 has no copy engine (12 words refused)"
    );
    assert_eq!(
        GspError::AsyncUnsupported.to_string(),
        "native615 async submission unsupported by the kernel"
    );
    assert_eq!(
        GspError::AsyncSubmit {
            words: 4,
            kr: 0xE00002C2u32 as i32
        }
        .to_string(),
        "native615 async submit of 4 words -> 0xe00002c2"
    );
    assert_eq!(
        GspError::Submit {
            words: 4,
            va: 0x2000,
            kr: 0
        }
        .to_string(),
        "native615 submit of 4 words at 0x2000 -> 0x0"
    );
    assert_eq!(
        GspError::WaitSeq { seq: 3, kr: 1 }.to_string(),
        "native615 wait for sequence 3 -> 0x1"
    );
    assert_eq!(
        GspError::NoVa { bytes: 4096 }.to_string(),
        "no GPU VA left for 4096 bytes"
    );
    assert_eq!(
        GspError::ScratchFailed { bytes: 64 }.to_string(),
        "scratch area of 64 bytes failed"
    );
    assert_eq!(
        GspError::ScratchHalvesNotAdjacent {
            first: 0x1000,
            second: 0x3000
        }
        .to_string(),
        "native615 scratch halves not adjacent (0x1000, 0x3000)"
    );
    assert_eq!(
        GspError::SelectorFailed {
            selector: 48,
            kr: 5
        }
        .to_string(),
        "selector 48 -> 0x5"
    );

    assert_eq!(
        GspError::ExecSegments.failure_kind(),
        Some(GPU_FAILURE_REFUSED)
    );
    assert_eq!(
        GspError::NoCopyEngine { words: 1 }.failure_kind(),
        Some(GPU_FAILURE_REFUSED)
    );
    assert_eq!(
        GspError::CeFenceWait.failure_kind(),
        Some(GPU_FAILURE_FENCE_TIMEOUT)
    );
    assert_eq!(
        GspError::WaitSeq { seq: 1, kr: 0 }.failure_kind(),
        Some(GPU_FAILURE_FENCE_TIMEOUT)
    );
    assert_eq!(GspError::MemAlloc.failure_kind(), None);
}

#[test]
fn address_range_constants() {
    assert_eq!(NVGSP_ARENA_BASE, 0x28_0000_0000);
    assert_eq!(NVGSP_USER_VA_BASE, 0x2C_0000_0000);
    assert_eq!(NVGSP_USER_VA_END, 0x2F_0000_0000);
    assert_eq!(NVGSP_STAGE_BYTES, 22 << 20);
    assert_eq!(NV615_STAGE_BYTES, 6 << 20);
    assert_eq!(NV615_HEAP_SLAB, 32 << 20);
    assert_eq!(NV615_BIG_MAX, 512 << 20);
    assert_eq!(NV615_HEAP_SLABS, 60);
    assert_eq!(NV615_WINDOW_BYTES, 16384 << 20);
    assert_eq!(MAX_USER_BUFS, 16384);
    assert_eq!(NVGSP_CE_SUBCH, 4);
}
