//! PMU clock-sample decoding and the activity-boost gates.
//!
//! `clockSample615` sends `NV2080_CTRL_CMD_CLK_PMUMON_CLK_DOMAINS_GET_SAMPLES`
//! (`0x20801037`) with a 24-byte super-structure followed by up to 250 24-byte
//! samples. The reply is decoded into the six words published as
//! `NVGspControl-clk615`:
//!
//! ```text
//! [status, samples, last gpc, max gpc, last active gpc, last dram]  // MHz, kHz
//! ```
//!
//! The boost itself is `INTERNAL_PERF_BOOST_SET_2X` (`0x20800a9a`, mode 2,
//! three seconds) or `INTERNAL_PERF_BOOST_SET_3X` (`0x20800a9b`, mode 3,
//! `0xffffffff` seconds when pinned), followed by `PERF_GET_CURRENT_PSTATE`
//! (`0x20802068`). The gate that guards it is the `nativeControl615` predicate
//! in [`crate::gate::RuntimeGates::native_control_ready`]; a busy or refused
//! call resets `lastBoostAbs_` so the next submission retries.

use crate::Return;
use crate::gate::RuntimeGates;

/// `nvgsp::kClkSamplesParams615` = 24 + 250 * 24.
pub const CLK_SAMPLES_PARAMS_BYTES: usize = 24 + 250 * 24;

/// Maximum samples the ABI returns; the decoder clamps to this.
pub const MAX_SAMPLES: u32 = 250;

/// Command used by `clockSample615`.
pub const CLK_SAMPLES_COMMAND: u32 = 0x2080_1037;

/// `PERF_GET_CURRENT_PSTATE`.
pub const PSTATE_COMMAND: u32 = 0x2080_2068;

/// `INTERNAL_PERF_BOOST_SET_2X` / `BOOST_TO_MAX`.
pub const BOOST_SET_2X_COMMAND: u32 = 0x2080_0a9a;

/// `INTERNAL_PERF_BOOST_SET_3X`.
pub const BOOST_SET_3X_COMMAND: u32 = 0x2080_0a9b;

/// `BOOST_TO_MAX` mode value.
pub const BOOST_MODE_TO_MAX: u8 = 2;

/// `BOOST_SET_3X` mode value.
pub const BOOST_MODE_SET_3X: u8 = 3;

/// Duration of a non-pinned boost.
pub const BOOST_SECONDS: u32 = 3;

/// Duration of a pinned boost (`0xffffffff`, indefinite).
pub const BOOST_PINNED_SECONDS: u32 = 0xffff_ffff;

/// Minimum spacing between auto-boost requests (1 s in `noteGpuBusy`).
pub const BOOST_INTERVAL_NS: u64 = 1_000_000_000;

/// `sizeof(boost)` and `sizeof(pstate)` control payloads.
pub const BOOST_PARAMS_BYTES: usize = 8;
/// PSTATE reply/request payload.
pub const PSTATE_PARAMS_BYTES: usize = 4;

/// Decoded `NVGspControl-clk615` words.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ClockReport {
    /// `out[0]`: the RPC result, header status or transport `IOReturn`.
    pub status: u32,
    /// `out[1]`: number of samples decoded.
    pub samples: u32,
    /// `out[2]`: last sample's GPC clock (MHz).
    pub last_gpc: u32,
    /// `out[3]`: maximum non-invalid GPC clock (MHz).
    pub max_gpc: u32,
    /// `out[4]`: last sample's active GPC mask.
    pub last_active: u32,
    /// `out[5]`: last sample's DRAM clock (kHz).
    pub last_dram: u32,
}

/// The tail index from the previous reply, handed back on the next call.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ClockSamples {
    pub tail: u32,
    pub report: ClockReport,
}

#[inline]
fn u32_at(raw: &[u8], at: usize) -> u32 {
    u32::from(raw[at])
        | u32::from(raw[at + 1]) << 8
        | u32::from(raw[at + 2]) << 16
        | u32::from(raw[at + 3]) << 24
}

/// Decode a successful clock-sample reply.
///
/// Returns `None` when the payload is not exactly
/// [`CLK_SAMPLES_PARAMS_BYTES`]; the caller maps that to
/// `kIOReturnBadMessageID`, as `clockSample615` does. `status` is passed in
/// because the source distinguishes transport failure, RPC result and header
/// status before it decodes anything.
pub fn decode_clock_samples(params: &[u8], status: u32) -> Option<ClockSamples> {
    if params.len() != CLK_SAMPLES_PARAMS_BYTES {
        return None;
    }
    let tail = u32_at(params, 0);
    let mut count = u32_at(params, 12);
    if count > MAX_SAMPLES {
        count = MAX_SAMPLES;
    }
    let mut report = ClockReport {
        status,
        ..ClockReport::default()
    };
    report.samples = count;
    for i in 0..count as usize {
        let entry = 24 + i * 24;
        let gpc = u32_at(params, entry + 8);
        let dram = u32_at(params, entry + 12);
        let active = u32_at(params, entry + 20);
        if gpc != u32::MAX && gpc > report.max_gpc {
            report.max_gpc = gpc;
        }
        report.last_gpc = gpc;
        report.last_active = active;
        report.last_dram = dram;
    }
    Some(ClockSamples { tail, report })
}

/// `clockSample615`'s status selection and decode in one step.
///
/// * transport failure: `status` is the `IOReturn`;
/// * a malformed reply: `kIOReturnBadMessageID`;
/// * otherwise the RPC result or header status; samples decode only when the
///   reply header itself was successful (the source tests
///   `reply.successful()` before reading `reply.params`).
pub fn interpret_clock_reply(
    transport: Return,
    result: u32,
    header_status: u32,
    decoded: bool,
    successful: bool,
    params: Option<&[u8]>,
) -> ClockReport {
    if !transport.is_success() {
        return ClockReport {
            status: transport.raw(),
            ..ClockReport::default()
        };
    }
    if !decoded {
        return ClockReport {
            status: Return::BadMessageId.raw(),
            ..ClockReport::default()
        };
    }
    let status = if result != 0 { result } else { header_status };
    if !successful {
        return ClockReport {
            status,
            ..ClockReport::default()
        };
    }
    match params.and_then(|p| decode_clock_samples(p, status)) {
        Some(samples) => samples.report,
        None => ClockReport {
            status: Return::BadMessageId.raw(),
            ..ClockReport::default()
        },
    }
}

/// What one boost request must contain.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BoostRequest {
    /// `boost[0]`: 2 (`BOOST_TO_MAX`) or 3 (`BOOST_SET_3X`).
    pub mode: u8,
    /// `boost[4..8]`: seconds, `0xffffffff` when pinned.
    pub seconds: u32,
    /// The RM command to send.
    pub command: u32,
}

/// `boostCallout`'s request for the current pin state.
pub const fn boost_request(pinned: bool) -> BoostRequest {
    if pinned {
        BoostRequest {
            mode: BOOST_MODE_SET_3X,
            seconds: BOOST_PINNED_SECONDS,
            command: BOOST_SET_3X_COMMAND,
        }
    } else {
        BoostRequest {
            mode: BOOST_MODE_TO_MAX,
            seconds: BOOST_SECONDS,
            command: BOOST_SET_2X_COMMAND,
        }
    }
}

/// `noteGpuBusy`'s rate limit: may a new boost be requested now?
///
/// `last_abs == 0` means "no boost since the last failure": the source clears
/// it when the call was refused so the next submission retries immediately.
pub const fn boost_allowed(now: u64, last_abs: u64) -> bool {
    last_abs == 0 || now.wrapping_sub(last_abs) >= BOOST_INTERVAL_NS
}

/// `boostCallout`'s outer condition: a runtime exists and init reached phase
/// 27. The full predicate is [`RuntimeGates::native_control_ready`].
pub const fn boost_callout_gate(gates: &RuntimeGates, runtime_allocated: bool) -> bool {
    runtime_allocated && gates.post_init_phase == crate::NATIVE_READY_PHASE
}

/// The predicate under which `nativeControl615` (and therefore the boost)
/// actually runs.
pub const fn boost_transmits(gates: &RuntimeGates, runtime_allocated: bool) -> bool {
    boost_callout_gate(gates, runtime_allocated) && gates.native_control_ready()
}

/// `clockSample615` additionally requires the fault buffers to be claimed.
pub const fn clock_sample_transmits(gates: &RuntimeGates, runtime_allocated: bool) -> bool {
    boost_transmits(gates, runtime_allocated) && gates.fault_attempted
}

/// `nativeClientSubmit615`'s flags: bit 0 returns after the kick, bit 1 only
/// waits. Anything else is `kIOReturnBadArgument`.
pub const fn submit_flags_valid(flags: u64) -> bool {
    flags & !3 == 0
}

/// `noteGpuBusy` is skipped for a wait-only submit and for both pin modes.
pub const fn submit_raises_clocks(
    flags: u64,
    nvram_boost_pinned: bool,
    boost_pinned: bool,
) -> bool {
    (flags & 2) == 0 && !nvram_boost_pinned && !boost_pinned
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_and_auto_requests_differ() {
        let auto = boost_request(false);
        assert_eq!(auto.mode, 2);
        assert_eq!(auto.seconds, 3);
        assert_eq!(auto.command, BOOST_SET_2X_COMMAND);
        let pinned = boost_request(true);
        assert_eq!(pinned.mode, 3);
        assert_eq!(pinned.seconds, 0xffff_ffff);
        assert_eq!(pinned.command, BOOST_SET_3X_COMMAND);
    }
}
