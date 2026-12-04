//! The five counters `NVVTGetStats` reports.
//!
//! C keeps them in file-scope `std::atomic<uint64_t>` values
//! (`NVVTDecoder.cpp:24`) and `NVVTGetStats` copies a snapshot. The port keeps
//! them per [`crate::session::Object`] so two tests (or two processes' worth of
//! sessions in one test binary) cannot interfere; a shim that wants the
//! process-wide view adds the live objects up. This is the only place the port
//! deliberately changes the counter scope.

/// `NVVTStats`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Sessions started (`sessions++` at the end of a successful `start`).
    pub sessions: u64,
    /// Pictures submitted to NVDEC (`++submitted` after selector 45 op 5).
    pub submitted: u64,
    /// Frames handed to `VTDecoderSessionEmitDecodedFrame` without an error.
    pub emitted: u64,
    /// Decode failures (`fail()`), one per session that entered the failed
    /// phase.
    pub errors: u64,
    /// Time inside `execute` â€” submit plus the fence wait â€” in nanoseconds.
    pub gpu_ns: u64,
}

impl Stats {
    /// Sum of two snapshots (for a process-wide view).
    pub fn plus(self, other: Self) -> Self {
        Self {
            sessions: self.sessions + other.sessions,
            submitted: self.submitted + other.submitted,
            emitted: self.emitted + other.emitted,
            errors: self.errors + other.errors,
            gpu_ns: self.gpu_ns + other.gpu_ns,
        }
    }

    /// `submitted * 1e9 / gpu_ns` â€” the `submit_wait_fps` `vt_decode_test`
    /// prints. `0` when nothing was measured.
    pub fn submit_wait_fps(self) -> u64 {
        self.submitted
            .saturating_mul(1_000_000_000)
            .checked_div(self.gpu_ns)
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fps_from_counters() {
        let s = Stats {
            submitted: 600,
            gpu_ns: 3_000_000_000,
            ..Stats::default()
        };
        assert_eq!(s.submit_wait_fps(), 200);
        assert_eq!(Stats::default().submit_wait_fps(), 0);
    }

    #[test]
    fn add_is_field_wise() {
        let a = Stats {
            sessions: 1,
            submitted: 2,
            emitted: 3,
            errors: 4,
            gpu_ns: 5,
        };
        assert_eq!(a.plus(Stats::default()), a);
    }
}
