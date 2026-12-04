//! Automatic GPU recovery after a fault: the `nvgsp-autoreset` gate, the
//! streak/window policy and the callout.
//!
//! Source: `NVGspControl/NVGspControl.cpp:17472-17526`.
//!
//! The policy has three numbers, all of them from the source comments:
//!
//! * one automatic reset per **30 s** window; a fault inside the window is
//!   delayed to its end, not dropped (`:17497-17511`);
//! * **two quiet minutes** reset the streak (`:17502`);
//! * **three** resets in a row without those quiet minutes make the next attempt
//!   wait the full two minutes and increment `NVGspControl-autoreset-skipped`
//!   instead of giving up forever (`:17504-17509`).

use crate::error::IoReturn;
use crate::event::CallId;
use crate::gpu_reset::gpu_reset;
use crate::machine::Machine;

/// `30ULL * 1000000000ULL` (`:17510`).
pub const AUTO_RESET_WINDOW_NS: u64 = 30_000_000_000;
/// `120ULL * 1000000000ULL` (`:17502`, `:17508`).
pub const AUTO_RESET_QUIET_NS: u64 = 120_000_000_000;
/// `1000000000ULL` — the normal delay (`:17503`).
pub const AUTO_RESET_DELAY_NS: u64 = 1_000_000_000;
/// `autoResetStreak_ >= 3` (`:17504`).
pub const AUTO_RESET_STREAK_LIMIT: u32 = 3;

/// A scheduled automatic reset.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AutoResetPlan {
    /// `delayNs` after `nowNs`.
    pub delay_ns: u64,
    /// `lastAutoResetNs_ = nowNs + delayNs`.
    pub last_ns: u64,
    /// `autoResetStreak_` after `++`.
    pub streak: u32,
    /// `autoResetsSkipped_` after the increment, if this took the skip branch.
    pub skipped: u32,
    /// This plan incremented `autoResetsSkipped_` and published it.
    pub skipped_branch: bool,
}

/// The policy half of `scheduleAutoResetLocked` (`:17492-17519`).
///
/// `None` is the early return for "one is already on its way"
/// (`lastAutoResetNs_ > nowNs`).
pub fn plan_auto_reset(
    now_ns: u64,
    last_ns: u64,
    streak: u32,
    skipped: u32,
) -> Option<AutoResetPlan> {
    if last_ns > now_ns {
        return None;
    }
    // A fault inside the quiet window restarts the streak.
    let streak = if last_ns != 0 && now_ns - last_ns > AUTO_RESET_QUIET_NS {
        0
    } else {
        streak
    };
    let mut delay_ns = AUTO_RESET_DELAY_NS;
    let mut skipped_branch = false;
    let mut skipped_out = skipped;
    let mut streak_out = streak;
    if streak >= AUTO_RESET_STREAK_LIMIT {
        // The streak is spent: one more try after two quiet minutes, never
        // "down until someone reboots".
        skipped_branch = true;
        skipped_out = skipped.wrapping_add(1);
        delay_ns = AUTO_RESET_QUIET_NS;
        streak_out = 0;
    } else if last_ns != 0 && now_ns - last_ns < AUTO_RESET_WINDOW_NS {
        delay_ns = AUTO_RESET_WINDOW_NS - (now_ns - last_ns);
    }
    streak_out = streak_out.wrapping_add(1);
    Some(AutoResetPlan {
        delay_ns,
        last_ns: now_ns.wrapping_add(delay_ns),
        streak: streak_out,
        skipped: skipped_out,
        skipped_branch,
    })
}

/// Why `scheduleAutoResetLocked` returned without scheduling (`:17493`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AutoResetSkip {
    /// `!autoResetCall_`.
    NoCallout,
    /// `resumeActive_`.
    ResumeActive,
    /// `nvgsp-autoreset` is not `1`.
    Disabled,
    /// `lastAutoResetNs_ > now` — a callout is already pending.
    AlreadyScheduled,
}

/// `if (!autoResetCall_ || resumeActive_ || !autoResetEnabledByNvram()) return;`
/// (`:17493`).
pub fn auto_reset_gate(
    have_callout: bool,
    resume_active: bool,
    enabled: bool,
) -> Result<(), AutoResetSkip> {
    if !have_callout {
        return Err(AutoResetSkip::NoCallout);
    }
    if resume_active {
        return Err(AutoResetSkip::ResumeActive);
    }
    if !enabled {
        return Err(AutoResetSkip::Disabled);
    }
    Ok(())
}

/// `scheduleAutoResetLocked()` (`:17492-17519`), caller holds `lock_`.
pub fn schedule_auto_reset(
    m: &mut Machine<'_>,
    have_callout: bool,
    resume_active: bool,
) -> Result<AutoResetPlan, AutoResetSkip> {
    auto_reset_gate(have_callout, resume_active, m.nvram.autoreset)?;
    let now = m.clock.uptime_ns();
    let plan = plan_auto_reset(
        now,
        m.state.last_auto_reset_ns,
        m.state.auto_reset_streak,
        m.state.auto_resets_skipped,
    )
    .ok_or(AutoResetSkip::AlreadyScheduled)?;
    if plan.skipped_branch {
        m.state.auto_resets_skipped = plan.skipped;
        m.props
            .set_u32("NVGspControl-autoreset-skipped", plan.skipped);
    }
    m.state.auto_reset_streak = plan.streak;
    m.state.last_auto_reset_ns = plan.last_ns;
    m.props
        .set_u32("NVGspControl-autoreset-streak", plan.streak);
    m.clock.enter_delayed(CallId::AutoReset, plan.delay_ns);
    Ok(plan)
}

/// `autoResetCallout` (`:17521-17526`).
///
/// The counters are published whatever `gpuReset()` returns, including
/// `kIOReturnBusy` when a reset is already running.
pub fn auto_reset_callout(m: &mut Machine<'_>) -> IoReturn {
    let r = gpu_reset(m);
    m.state.auto_resets = m.state.auto_resets.wrapping_add(1);
    m.props
        .set_u32("NVGspControl-autoreset-count", m.state.auto_resets);
    m.props
        .set_u32("NVGspControl-autoreset-last-result", r.raw());
    r
}
