//! Shared fixtures: the standard WPR metadata, the SR plan it produces, and the
//! golden event arrays for the sub-sequences the bigger ones embed.

#![allow(dead_code)]

use nvgsp_fw::WprMeta;
use nvgsp_reset::event::PropValue;
use nvgsp_reset::hw::{FwsecOutcome, Sec2Outcome};
use nvgsp_reset::mocks::{Method, Rig};
use nvgsp_reset::sr::{SrStagePlan, sr_stage_plan};
use nvgsp_reset::{Event, State};

pub const META_BUS: u64 = 0xdead_0000;
pub const DISP_INST: u64 = 0x1000;
pub const SAVE_BYTES: u64 = 0x20_0000;
pub const BOOT0: u32 = 0x0300_0000;

/// `gsp_.metadata()` for the standard fixture.
///
/// `frtsOffset + frtsSize = 0x300000`, `nonWprHeapOffset + nonWprHeapSize =
/// 0x180000`, so `srBytes = 0x180000`, the radix table is three pages and the
/// FBSR copy is `0x90000` (144 pages).
pub fn meta() -> WprMeta {
    WprMeta {
        magic: nvgsp_fw::wpr::WPR_META_MAGIC,
        revision: nvgsp_fw::wpr::WPR_META_REVISION,
        non_wpr_heap_offset: 0x10_0000,
        non_wpr_heap_size: 0x8_0000,
        frts_offset: 0x20_0000,
        frts_size: 0x10_0000,
        vga_workspace_size: 0x1_0000,
        ..WprMeta::default()
    }
}

pub fn plan() -> SrStagePlan {
    sr_stage_plan(Some(&meta()), true, DISP_INST, 0).expect("standard plan")
}

/// A `Rig` with the metadata, the display instance, the mailbox acknowledgement
/// and the saved-copy size already set.
pub fn std_rig() -> Rig {
    let mut rig = Rig::new();
    rig.state = State {
        gsp_meta: Some(meta()),
        disp_inst_offset: DISP_INST,
        ..State::default()
    };
    rig.vram.save_bytes = SAVE_BYTES;
    rig.booter.vbios.boot0 = BOOT0;
    rig.booter.boot0 = Some(BOOT0);
    rig.booter.app_version = BOOT0;
    rig.booter.fwsec = FwsecOutcome {
        staged: true,
        scratch: 0,
    };
    // The GSP acknowledges UNLOADING_GUEST_DRIVER.
    rig.set_reg(nvgsp_reset::sr::GSP_MBOX0, nvgsp_reset::sr::GSP_MBOX0_READY);
    for offset in [
        nvgsp_reset::sr::WPR2_HI,
        0x0084_1668,
        nvgsp_reset::sr::FALCON_OS,
    ] {
        rig.set_reg(offset, 0);
    }
    rig
}

pub fn pb(key: &'static str, value: bool) -> Event {
    Event::prop(key, PropValue::Bool(value))
}

pub fn pu32(key: &'static str, value: u32) -> Event {
    Event::prop(key, PropValue::U32(value))
}

pub fn pu64(key: &'static str, value: u64) -> Event {
    Event::prop(key, PropValue::U64(value))
}

/// An independent transcription of the FBSR memory list the port must produce
/// (`NVGspControl.cpp:16632-16651`) for 144 pages of synthetic PFNs.
pub fn expected_memlist(pages: u32) -> Vec<u8> {
    let mut out = vec![0u8; 56 + pages as usize * 8];
    for (i, word) in [
        0xc0d0_0001u32,
        0xc0d0_0080,
        0xcaf0_0003,
        0x81,
        0x4000_0010,
        0,
        0,
    ]
    .iter()
    .enumerate()
    {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    let length = u64::from(pages) * 4096;
    out[32..40].copy_from_slice(&length.to_le_bytes());
    out[40..44].copy_from_slice(&pages.to_le_bytes());
    out[48..52].copy_from_slice(&(pages << 16).to_le_bytes());
    for i in 0..pages {
        let pfn = 0x1000u64 + u64::from(i);
        let at = 56 + i as usize * 8;
        out[at..at + 8].copy_from_slice(&pfn.to_le_bytes());
    }
    out
}

/// A SEC2 outcome that reports every step as having worked.
pub fn sec2_ok_outcome() -> Sec2Outcome {
    Sec2Outcome {
        pulse: true,
        idle_write: true,
        poll: true,
        bcr: 1,
        read: true,
        boot: true,
    }
}

/// The nine `sec2-*` property writes of one `executeUnload` attempt
/// (`:16798-16805`), in source order.
pub fn sec2_properties(outcome: &Sec2Outcome, idle_value: u32) -> Vec<Event> {
    vec![
        pb("NVGspControl-sr-unload-sec2", outcome.boot),
        pb("NVGspControl-sr-unload-sec2-pulse", outcome.pulse),
        pb("NVGspControl-sr-unload-sec2-idle", outcome.idle_write),
        pb("NVGspControl-sr-unload-sec2-poll", outcome.poll),
        pu32("NVGspControl-sr-unload-sec2-bcr", outcome.bcr),
        pb("NVGspControl-sr-unload-sec2-read", outcome.read),
        pb("NVGspControl-sr-unload-sec2-boot", outcome.boot),
        Event::Read32 {
            offset: 0x0084_1668,
            value: idle_value,
        },
        pu32("NVGspControl-sr-unload-sec2-idle-val", idle_value),
    ]
}

/// One successful `executeUnload` (`:16722-16825`), including the bar0
/// map/release and the GSP falcon + FWSEC-SB prelude.
pub fn expected_execute_unload_one_attempt() -> Vec<Event> {
    let sec2 = sec2_ok_outcome();
    let mut events = vec![
        Event::MapBar0 { ok: true },
        Event::PrepareVbios(nvgsp_reset::hw::VbiosPrep {
            rom_shadow: 0x1234_0000,
            rom_shadow_ok: true,
            ok: true,
            dma_image_size: 0x1000,
            boot0: BOOT0,
            gsp_fuse: 3,
        }),
        pu32("NVGspControl-sr-rom-shadow", 0x1234_0001),
        pb("NVGspControl-sr-rom-shadow-ok", true),
        Event::GspFalconReset {
            boot0: BOOT0,
            ok: true,
        },
        Event::FwsecSb {
            dma_image_size: 0x1000,
            staged: true,
            scratch: 0,
        },
        Event::Sec2 {
            enabled: true,
            outcome: sec2,
        },
    ];
    events.extend(sec2_properties(&sec2, 0));
    events.extend([
        Event::ExecuteBooterUnload {
            ok: true,
            mailbox0: 0,
            stage: 7,
        },
        pu32("NVGspControl-sr-unload-booter-stage", 7),
        pu32("NVGspControl-sr-unload-booter-mbox0", 0),
        Event::Read32 {
            offset: nvgsp_reset::sr::WPR2_HI,
            value: 0,
        },
        Event::ReleaseBar0,
        pb("NVGspControl-sr-sb-ok", true),
        pu32("NVGspControl-sr-sb-scratch", 0),
        pb("NVGspControl-sr-unload-gsp-reset", true),
        pu32("NVGspControl-sr-unload-attempts", 1),
        pb("NVGspControl-sr-booter-unload-ok", true),
        pu32("NVGspControl-sr-booter-unload-mbox0", 0),
        pu32("NVGspControl-sr-wpr2-hi-after", 0),
    ]);
    events
}

/// One complete `srSuspend(force)` for the standard fixture, from the first
/// property to the final `sr-step` (`:16600-16719`).
pub fn expected_sr_suspend(force: bool) -> Vec<Event> {
    let plan = plan();
    let fbsr_pages = 0x09_0000u64 / 4096;
    let mut events = vec![
        pb("NVGspControl-sr-force-unload", force),
        pu32("NVGspControl-sr-step", 1),
        Event::UnloadReady { ready: true },
        Event::StageSrBuffers {
            plan,
            meta_bus: Some(META_BUS),
        },
        pu64("NVGspControl-sr-data-bytes", 0x18_0000),
        pu64("NVGspControl-sr-fbsr-bytes", 0x09_0000),
        pu64("NVGspControl-sr-rsvd-bytes", 0),
        pb("NVGspControl-sr-buffers", true),
        pb("NVGspControl-sr-stage-failed", false),
        Event::SrCtrl {
            cmd: nvgsp_reset::sr::SR_CTRL_FIFO,
            params: vec![1],
            status: 0,
        },
        pu32("NVGspControl-sr-fifo-off", 0),
    ];
    for i in 0..16u64 {
        events.push(Event::VramAccess {
            offset: DISP_INST + i * 4096,
            words: 1024,
            write: false,
            ok: true,
        });
    }
    events.extend([
        pb("NVGspControl-sr-disp-saved", true),
        Event::FbsrPages {
            pages: fbsr_pages as u32,
            ok: true,
        },
        Event::UserRpcLarge {
            function: 4,
            payload: expected_memlist(fbsr_pages as u32),
            status: nvgsp_reset::IoReturn::Success,
            result: 0,
        },
        pu32("NVGspControl-sr-memlist-kr", 0),
        pu32("NVGspControl-sr-memlist-result", 0),
        Event::SrCtrl {
            cmd: nvgsp_reset::sr::SR_CTRL_FBSR_INIT,
            params: fbsr_init_params(),
            status: 0,
        },
        pu32("NVGspControl-sr-fbsr-init", 0),
        Event::UserRpc {
            function: 10,
            payload: vec![
                0x01, 0x00, 0xd0, 0xc0, // client 0xc0d00001
                0x80, 0x00, 0xd0, 0xc0, // device 0xc0d00080
                0x03, 0x00, 0xf0, 0xca, // kFbsrMemlist 0xcaf00003
                0, 0, 0, 0,
            ],
            status: nvgsp_reset::IoReturn::Success,
            result: 0,
        },
        Event::SleepMs { ms: 200 },
        Event::UserRpc {
            function: 47,
            payload: vec![1, 0, 0, 0, 3, 0, 0, 0],
            status: nvgsp_reset::IoReturn::Success,
            result: 0,
        },
        pu32("NVGspControl-sr-unload-rpc", 0),
        pu32("NVGspControl-sr-unload-result", 0),
        Event::Read32 {
            offset: nvgsp_reset::sr::GSP_MBOX0,
            value: nvgsp_reset::sr::GSP_MBOX0_READY,
        },
        pu32(
            "NVGspControl-sr-gsp-mbox0",
            nvgsp_reset::sr::GSP_MBOX0_READY,
        ),
    ]);
    events.extend(expected_execute_unload_one_attempt());
    events.push(pu32("NVGspControl-sr-step", 6));
    events
}

/// The 24-byte `FBSR_INIT` parameter block (`:16661-16668`).
pub fn fbsr_init_params() -> Vec<u8> {
    let mut params = vec![0u8; 24];
    params[0..4].copy_from_slice(&0xc0d0_0001u32.to_le_bytes());
    params[4..8].copy_from_slice(&0xcaf0_0003u32.to_le_bytes());
    params[16..24].copy_from_slice(&META_BUS.to_le_bytes());
    params
}

/// The `resetForResume` calls for a `gpuReset` (the copy is kept, so no
/// `freeSavedVramLocked`).
pub fn expected_reset_for_resume_keeping_copy() -> Vec<Event> {
    vec![
        Event::DropInterrupts,
        Event::ArenaDropAll {
            keep_contexts: true,
        },
        Event::VideoDrop,
        Event::ClientChannelsDrop,
        Event::Thaw,
        pb("NVGspControl-resumed", true),
    ]
}

/// The `resetForResume` calls when no reset copy is held (S3 slow path), which
/// frees the saved VRAM a second time (`:6405`).
pub fn expected_reset_for_resume_freeing_copy() -> Vec<Event> {
    vec![
        Event::DropInterrupts,
        Event::ArenaDropAll {
            keep_contexts: true,
        },
        Event::VideoDrop,
        Event::ClientChannelsDrop,
        Event::FreeSaved,
        Event::Thaw,
        pb("NVGspControl-resumed", true),
    ]
}

/// Compare two event arrays and report the first difference by index, which is
/// far more readable than the full `Vec` dump for a 200-event golden array.
pub fn assert_events_eq(actual: &[Event], expected: &[Event]) {
    let n = actual.len().min(expected.len());
    for i in 0..n {
        if actual[i] != expected[i] {
            panic!(
                "event {i} differs\n  actual:   {:?}\n  expected: {:?}",
                actual[i], expected[i]
            );
        }
    }
    if actual.len() != expected.len() {
        panic!(
            "length differs: actual {} expected {}",
            actual.len(),
            expected.len()
        );
    }
}

// ---------------------------------------------------------------------------
// Failure-injection fixtures
// ---------------------------------------------------------------------------

/// The flag combination a scenario is allowed to leave behind.
///
/// Every failure test ends with [`assert_window`], so a scenario cannot pass by
/// leaving `resetBusy_` or `sleeping_` in a state no later call could own. The
/// tuple checked is
/// `(reset_busy, reset_driven, resume_active, resume_abort, sleeping)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Window {
    /// No reset and no sleep in flight.
    Idle,
    /// `gpuReset` claimed the window and queued `resumeDriveCallout`.
    ResetQueued,
    /// A resume decided to try again; the window stays closed until the retry.
    RetryPending,
    /// The resume callout hit `resumeAbort_` and returned without cleanup.
    Aborted,
    /// `quiesceForSleep` put the `sleeping_` fence up, VRAM frozen.
    Sleeping,
    /// `srCycle`/`srSuspend` suspended the GSP without freezing VRAM.
    SrSuspended,
    /// The S3 dead path queued a re-boot with no reset window open.
    ColdRebootQueued,
    /// `gpuReset` could not queue its resume: the window is open but
    /// `resetDriven_` is still set. Documented as a model defect, not asserted
    /// as correct.
    QueueFailed,
}

impl Window {
    fn flags(self) -> (bool, bool, bool, bool, bool) {
        match self {
            //    reset_busy, reset_driven, resume_active, resume_abort, sleeping
            Window::Idle => (false, false, false, false, false),
            Window::ResetQueued => (true, true, false, false, false),
            Window::RetryPending => (true, false, false, false, false),
            Window::Aborted => (true, false, false, true, false),
            Window::Sleeping => (false, false, false, false, true),
            Window::SrSuspended => (false, false, false, false, true),
            Window::ColdRebootQueued => (false, false, false, false, false),
            Window::QueueFailed => (false, true, false, false, false),
        }
    }
}

/// Assert the exact window flags after a scenario, then the cross-scenario
/// invariants that must hold in every one of them.
pub fn assert_window(rig: &Rig, window: Window) {
    let s = &rig.state;
    let actual = (
        s.reset_busy,
        s.reset_driven,
        s.resume_active,
        s.resume_abort,
        s.sleeping,
    );
    assert_eq!(actual, window.flags(), "window {window:?}");
    match window {
        Window::Idle | Window::RetryPending => {
            assert!(!s.vram_frozen, "no sleep is in flight");
        }
        Window::ResetQueued => {
            assert!(!s.sr_suspended, "gpuReset clears srSuspended_");
            assert!(!s.vram_frozen, "gpuReset's resetForResume thaws");
        }
        Window::Sleeping => {
            assert!(s.vram_frozen, "quiesceForSleep freezes VRAM");
        }
        Window::SrSuspended => {
            assert!(s.sr_suspended);
            assert!(!s.vram_frozen, "srCycle never takes the S3 copy");
        }
        Window::ColdRebootQueued => {
            assert!(!s.vram_frozen, "the dead path thaws before the re-boot");
            assert!(!s.sr_suspended, "the dead path clears srSuspended_");
        }
        Window::Aborted | Window::QueueFailed => {}
    }
    assert_global_invariants(rig);
}

/// Invariants that hold after every top-level call, independent of scenario.
pub fn assert_global_invariants(rig: &Rig) {
    let s = &rig.state;
    assert!(
        !s.resume_active,
        "resumeActive_ leaked out of a top-level call"
    );
    assert!(
        !s.sleeping || s.vram_frozen || s.sr_suspended,
        "sleeping_ is up but neither vramFrozen_ nor srSuspended_ explains it"
    );
    if s.sr_buffers_ready {
        assert_ne!(s.sr_meta_bus, 0, "srBuffersReady_ without a metadata bus");
    }
    if s.sr_step & 0x80 != 0 {
        assert!(
            (0x81..=0x85).contains(&s.sr_step),
            "srStep_ {:#x} is not a defined 0x80|step abort",
            s.sr_step
        );
    } else {
        assert!(
            s.sr_step <= 6,
            "srStep_ {} is not a defined step",
            s.sr_step
        );
    }
    // `restoreVramLocked(false)` is all-or-nothing: it cannot report success
    // while also reporting objects it had no copy for.
    for event in rig.events() {
        if let Event::Restore {
            allow_skipped,
            restored,
            skipped,
        } = event
        {
            assert!(
                !(!allow_skipped && restored && skipped > 0),
                "restoreVramLocked(false) reported restored with {skipped} skipped objects"
            );
        }
    }
}

/// Assert exactly which injected faults fired.
///
/// A configured rule that never fires fails the test: it means the scenario did
/// not reach the failure point it claims to cover, or reached a different call
/// than the one the test meant to inject.
pub fn assert_faults(rig: &Rig, expected: &[(Method, u32)]) {
    for (method, hits) in expected {
        assert_eq!(
            rig.faults.hits(*method),
            *hits,
            "{} faulted calls",
            method.name()
        );
    }
    for rule in rig.faults.rules() {
        assert!(
            rig.faults.hits(rule.method) > 0,
            "rule {rule:?} never fired"
        );
    }
}

/// Count events that satisfy `predicate`.
pub fn count(events: &[Event], predicate: impl Fn(&Event) -> bool) -> usize {
    events.iter().filter(|e| predicate(e)).count()
}

/// The number of `Event::Fault` entries for one method.
pub fn fault_events(events: &[Event], method: Method) -> usize {
    count(
        events,
        |e| matches!(e, Event::Fault { method: m, .. } if *m == method),
    )
}
