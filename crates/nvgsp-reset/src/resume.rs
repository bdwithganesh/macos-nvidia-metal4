//! The chain-drive callout that finishes a reset: `resumeDriveCallout`.
//!
//! Source: `NVGspControl/NVGspControl.cpp:6204-6329`. The callout runs outside
//! `lock_`, re-stages the GSP init queues, boots the chain to phase 32/33,
//! lights the modeset, ends the `resetBusy_` window and either restores the
//! client VRAM copy or schedules one more reset.

use crate::event::CallId;
use crate::machine::Machine;

/// `resetRetries_ < 2` (`:6272`) — two extra attempts after a reset that came
/// back without a GR channel.
pub const RESET_RETRY_LIMIT: u32 = 2;
/// `polls < 900` with `IOSleep(200)` (`:6240`, `:6249`).
pub const RESUME_POLL_LIMIT: u32 = 900;
/// `IOSleep(200)` between polls.
pub const RESUME_POLL_SLEEP_MS: u32 = 200;
/// `thread_call_enter_delayed(autoResetCall_, 1 s)` (`:6326-6327`).
pub const RESET_RETRY_DELAY_NS: u64 = 1_000_000_000;
/// The `1 s` sleep before the internal `executeBoot` retry (`:6233`).
pub const BOOT_RETRY_SLEEP_MS: u32 = 1000;

/// What the callout decided at its end.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ResumeOutcome {
    /// The reset is over and clients may come back.
    pub clients_released: bool,
    /// Another `gpuReset` was scheduled 1 s out.
    pub retry_scheduled: bool,
    /// `phase` after the poll loop.
    pub phase: u32,
    /// Polls actually performed.
    pub polls: u32,
    /// The client VRAM copy was put back.
    pub vram_restored: bool,
}

/// `resumeDriveCallout` (`:6204-6329`).
///
/// 1. `resumeAbort_` returns immediately — **without** clearing `resetBusy_`
///    (the source has no cleanup on this path);
/// 2. `resumeActive_ = true`, `NVGspControl-resume-drive = true`;
/// 3. `init_.restage(systemInfo_)`, else `restoreQueues(queueSnap_)`;
/// 4. `executeBoot()` with one internal retry 1 s later;
/// 5. poll `pollStatus()` up to 900 times, 200 ms apart, stop on phase 32/33;
/// 6. modeset on phase 33;
/// 7. `resetRetries_`: clear on a persistent GR, +1 (max 2) and reschedule when
///    GR did not come back;
/// 8. restore the `gpuReset` client copy (only with GR persistent and a live
///    kernel copy channel, and never when a retry is pending);
/// 9. one more generation step (`genEnd_`), then the callbacks;
/// 10. clear `resetBusy_`, fire the four `resetDoneFn_` slots when GR is back,
///     publish, release `resumeActive_`, and schedule the retry if any.
pub fn resume_drive(m: &mut Machine<'_>) -> Option<ResumeOutcome> {
    if m.state.resume_abort {
        return None;
    }
    m.state.resume_active = true;
    m.props.set_bool("NVGspControl-resume-drive", true);

    // 0.99.2: re-stage init_ from scratch (fresh queues, rmargs, LibOS args and
    // log buffers). Snapshot restore stays as the fallback.
    let mut restaged = false;
    if m.state.have_lock && m.state.system_info_valid {
        restaged = m.booter.restage();
    }
    m.props.set_bool("NVGspControl-resume-restaged", restaged);
    let mut queues_ok = restaged;
    if !queues_ok && m.state.queue_snap_present {
        queues_ok = m.booter.restore_queues();
    }
    m.props.set_bool("NVGspControl-resume-queues", queues_ok);
    let mut boot_ok = false;
    if queues_ok {
        boot_ok = m.booter.execute_boot();
        // 0.180.3: after a hardware reset the first executeBoot can hit a
        // transient GSP falcon reset/PriError; the second attempt cleared it.
        if !boot_ok && !m.state.resume_abort {
            m.clock.sleep_ms(BOOT_RETRY_SLEEP_MS);
            boot_ok = m.booter.execute_boot();
            m.props.set_bool("NVGspControl-resume-boot-retry", true);
        }
        if !boot_ok {
            m.state.gr_persistent = false;
        }
    }

    let mut polls = 0u32;
    if boot_ok {
        while polls < RESUME_POLL_LIMIT && !m.state.resume_abort {
            let report = m.gpu.poll_status();
            m.state.post_init_phase = report.phase;
            if report.phase == 33 || report.phase == 32 {
                break;
            }
            m.clock.sleep_ms(RESUME_POLL_SLEEP_MS);
            polls = polls.wrapping_add(1);
        }
    }
    m.props.set_u32("NVGspControl-resume-polls", polls);

    let phase = m.state.post_init_phase;
    if !m.state.resume_abort && phase == 33 {
        let code = m.gpu.modeset_head0();
        m.props.set_u32("NVGspControl-resume-code", code);
    }
    m.props.set_bool("NVGspControl-resume-drive", false);

    // 0.145.0: a reset that came back at phase 33 with the GR bring-up not done
    // gets up to two more tries.
    let mut retry = false;
    if m.state.reset_driven {
        m.state.reset_driven = false;
        if m.state.gr_persistent {
            m.state.reset_retries = 0;
        } else if !m.state.resume_abort
            && m.state.auto_reset_call_allocated
            && m.state.reset_retries < RESET_RETRY_LIMIT
        {
            m.state.reset_retries = m.state.reset_retries.wrapping_add(1);
            retry = true;
        }
        m.props
            .set_u32("NVGspControl-reset-retries", m.state.reset_retries);
    }

    // 0.176.0 (T3): put the client objects back before `resetBusy_` lets the
    // clients in again; their tables are rebuilt as before.
    let mut vram_restored = false;
    if m.state.have_lock && m.state.reset_vram_saved && !retry {
        let kce = m.vram.kce_ready();
        let mut skipped = 0u32;
        let had = m.state.vram_saved;
        if m.state.gr_persistent && kce {
            let outcome = m.vram.restore(true);
            skipped = outcome.skipped;
            vram_restored = outcome.restored;
        }
        m.props.set_u32("NVGspControl-reset-vram-skipped", skipped);
        m.props.set_bool("NVGspControl-reset-vram-had-copy", had);
        m.vram.free_saved();
        m.state.vram_saved = false;
        m.state.reset_vram_saved = false;
        m.props
            .set_bool("NVGspControl-reset-vram-restored", vram_restored);
        m.props.set_bool("NVGspControl-reset-vram-kce", kce);
    }

    // 0.164.0: a second generation step once the reset is over, so clients that
    // reopened while the GPU was coming back go through the recovery again.
    if m.state.gpu_resets != m.state.gen_seen_at_end {
        m.state.gen_seen_at_end = m.state.gpu_resets;
        m.state.gen_end = m.state.gen_end.wrapping_add(1);
    }
    m.props
        .set_u32("NVGspControl-client-generation", m.state.reset_generation());

    // 0.170.0
    let event = format!(
        "resume end phase {} gr-persistent {} retry {}",
        phase,
        u8::from(m.state.gr_persistent),
        u8::from(retry)
    );
    m.gpu.note_gpu_event(&event);

    if !retry {
        m.state.reset_busy = false;
    }
    if !retry && m.state.gr_persistent {
        // 0.173.0: the display pipe puts its last frame back into the scan-out
        // memory the reset wiped.
        for slot in 0..4 {
            if let Some(id) = m.state.reset_done[slot] {
                m.gpu.reset_done(slot, id);
            }
        }
    }
    m.props
        .set_bool("NVGspControl-reset-busy", m.state.reset_busy);
    m.state.resume_active = false;
    if retry {
        m.clock
            .enter_delayed(CallId::AutoReset, RESET_RETRY_DELAY_NS);
    }
    Some(ResumeOutcome {
        clients_released: !m.state.reset_busy,
        retry_scheduled: retry,
        phase,
        polls,
        vram_restored,
    })
}
