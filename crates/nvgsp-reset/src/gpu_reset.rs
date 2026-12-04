//! `gpuReset()` — the ordering, the preconditions and the reset-busy window.
//!
//! Source: `NVGspControl/NVGspControl.cpp:17392-17470`, with the mechanism
//! decision from `flrModeByNvram` (`:723-739`) and the two hardware reset
//! functions in [`crate::flr`].

use crate::error::IoReturn;
use crate::flr::{ResetMechanism, flr_requested, mechanism};
use crate::machine::Machine;
use crate::sr::sr_suspend;

/// Why `gpuReset()` returned `kIOReturnBusy` before doing anything.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResetRejected {
    /// `!lock_ || !pci_ || !resumeCall_` (`:17393`).
    NotAttached,
    /// `resumeActive_` (`:17393`, `:17397`).
    ResumeActive,
    /// `resetBusy_` — another reset owns the window (`:17393`, `:17397`).
    ResetBusy,
    /// `native615Attempted_` — a Metal client used the GPU this epoch
    /// (`:17397`).
    Native615Attempted,
    /// `diagnosticVramSlots_` — a diagnostic allocation is live (`:17397`).
    DiagnosticVramSlots,
}

impl ResetRejected {
    /// The `kIOReturn` the caller sees. Every rejection is `Busy` in the C++.
    pub const fn code(self) -> IoReturn {
        IoReturn::Busy
    }
}

/// The first two precondition checks of `gpuReset()`, in source order.
pub fn reset_preconditions(
    have_lock: bool,
    have_pci: bool,
    resume_call_allocated: bool,
    resume_active: bool,
    reset_busy: bool,
    native615_attempted: bool,
    diagnostic_vram_slots: u32,
) -> Result<(), ResetRejected> {
    if !have_lock || !have_pci || !resume_call_allocated {
        return Err(ResetRejected::NotAttached);
    }
    if resume_active || reset_busy {
        // First line: `resumeActive_ || resetBusy_`. `resetBusy_` wins the
        // report because it is the window another reset owns.
        return Err(if reset_busy {
            ResetRejected::ResetBusy
        } else {
            ResetRejected::ResumeActive
        });
    }
    // Second, under the lock.
    if native615_attempted {
        return Err(ResetRejected::Native615Attempted);
    }
    if diagnostic_vram_slots != 0 {
        return Err(ResetRejected::DiagnosticVramSlots);
    }
    Ok(())
}

/// `gpuReset()` (`:17392-17470`).
///
/// Order, exactly as the source:
///
/// 1. preconditions (twice: outside and inside the lock);
/// 2. claim `resetBusy_ = true` and note `"reset start"`;
/// 3. publish `NVGspControl-reset-busy = true`;
/// 4. `resetPrivateDiagnostic_ = gpuResets_ == 0 && nvram`;
/// 5. `clientChannelsTeardown()` **before** the generation moves;
/// 6. `++gpuResets_` and the own-channel properties;
/// 7. the client-object VRAM copy (`saveVramLocked(false, true)`), kept on retry;
/// 8. `srSuspend(true)` or `pciFlr()`/`pciBusReset()` (the unload is skipped for
///    both hardware resets: it wedges SEC2 at `0xbadf5620` in PriError);
/// 9. `srSuspended_ = sleeping_ = false`, ring stalls cleared;
/// 10. `resetForResume()`, `resetDriven_ = true`, `thread_call_enter(resumeCall_)`.
pub fn gpu_reset(m: &mut Machine<'_>) -> IoReturn {
    if let Err(rejected) = reset_preconditions(
        m.state.have_lock,
        m.state.have_pci,
        m.state.resume_call_allocated,
        m.state.resume_active,
        m.state.reset_busy,
        m.state.native615_attempted,
        m.state.diagnostic_vram_slots,
    ) {
        return rejected.code();
    }

    // 0.180.12: claim the reset window before dropping into the lock-taking
    // path. Concurrent selector-19 calls (or the automatic reset callout) must
    // not both tear down channels and advance gpuResets_.
    m.state.reset_busy = true;
    m.gpu.note_gpu_event("reset start");
    // 0.175.0: user-space waits on this property.
    m.props.set_bool("NVGspControl-reset-busy", true);
    m.state.reset_private_diagnostic = m.state.gpu_resets == 0 && m.nvram.postreset_private;

    // 0.178.10: before the generation moves.
    let _freed = m.gpu.client_channels_teardown();
    m.state.gpu_resets = m.state.gpu_resets.wrapping_add(1);
    m.props
        .set_u32("NVGspControl-gpu-reset-count", m.state.gpu_resets);
    m.props.set_bool(
        "NVGspControl-ownchannel-reset-diagnostic",
        m.state.reset_private_diagnostic && m.state.gpu_resets == 1,
    );
    m.props.set_bool(
        "NVGspControl-ownchannel-reset-fallback",
        !m.state.private_channel_generation_allowed(),
    );
    let auto = m.own_channel_auto();
    m.props.set_bool("NVGspControl-ownchannel-auto", auto);

    // 0.176.0 (T3): keep the user heap. FBSR covers GSP-RM's VRAM only, so the
    // client objects are copied out while the copy engine still runs and put
    // back at resume end. A retry keeps the first copy.
    if !m.state.reset_vram_saved {
        let ok = m.vram.save(false, true);
        m.state.reset_vram_saved = ok;
        m.state.vram_saved = ok;
        m.state.vram_saved_bytes = m.vram.saved_bytes();
    }
    m.props
        .set_bool("NVGspControl-reset-vram-saved", m.state.reset_vram_saved);
    m.props
        .set_u64("NVGspControl-reset-vram-bytes", m.state.vram_saved_bytes);

    let mode = m.nvram.flr_mode_byte;
    let mech = mechanism(mode);
    m.props
        .set_u32("NVGspControl-pcie-flr-mode", u32::from(mode));
    m.props
        .set_bool("NVGspControl-pcie-flr-enabled", flr_requested(mode));

    let mut s = IoReturn::Success;
    match mech {
        ResetMechanism::SoftUnload => {
            s = sr_suspend(m, true); // 0.178.36: force WPR2 teardown
            m.props.set_u32("NVGspControl-gpu-reset-unload", s.raw());
        }
        ResetMechanism::FunctionLevel | ResetMechanism::ParentBus => {
            // 0.180.1: a hardware reset resets GSP/SEC2 itself. The forced
            // unload left SEC2 at 0xbadf5620, and the post-FLR cold boot could
            // not reset the GSP falcon. Skip it for FLR/bus-reset modes.
            m.props
                .set_bool("NVGspControl-gpu-reset-unload-skipped", true);
            m.props.set_u32("NVGspControl-gpu-reset-unload", 0);
            let reset = if mech == ResetMechanism::ParentBus {
                m.pcie.bus_reset()
            } else {
                m.pcie.flr()
            };
            let ok = reset.succeeded();
            if mech == ResetMechanism::ParentBus {
                m.props.set_bool("NVGspControl-gpu-reset-bus-reset", ok);
            } else {
                m.props.set_bool("NVGspControl-gpu-reset-flr", ok);
            }
            if ok {
                m.props.set_bool("NVGspControl-gpu-reset-flr-ready", true);
            }
        }
    }
    if mech == ResetMechanism::SoftUnload && !s.is_success() {
        m.state.unload_failures = m.state.unload_failures.wrapping_add(1);
        m.props.set_u32(
            "NVGspControl-gpu-reset-unload-failures",
            m.state.unload_failures,
        );
    }

    m.state.sr_suspended = false;
    m.state.sleeping = false;
    m.state.gr_hung = false;
    m.state.ce_hung = false;
    m.gpu.stall_reset();
    m.props.set_bool("NVGspControl-gr-hung", false);
    m.props.set_bool("NVGspControl-ce-hung", false);

    crate::s3::reset_for_resume(m);
    m.state.reset_driven = true;
    if !m.gpu.enter_resume_call() {
        m.state.reset_busy = false;
        m.props
            .set_bool("NVGspControl-gpu-reset-resume-queue-failed", true);
        return IoReturn::NoResources;
    }
    IoReturn::Success
}
