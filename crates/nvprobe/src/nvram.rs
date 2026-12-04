//! NVRAM write gating and beat rate limiting.
//!
//! The probe kexts themselves never touch NVRAM: `NVFBProbe` and
//! `NVMSIProbe` publish IOKit properties only. The `nvfb-nvram` boot argument
//! and the beat schedule belong to `NVFramebuffer.cpp`, which is the only
//! driver that persists anything across a reset. They are modelled here
//! because the survey is useless if the channel that carries it is exhausted,
//! and because the gate is a pure decision that belongs in the Rust port.
//!
//! # Gate
//!
//! ```text
//! fNvram = PE_parse_boot_argn("nvfb-nvram", &arg, sizeof arg) && arg;
//! if (!fNvram)          delete every variable this driver ever wrote;
//! else if (!fProbe)     delete only the variables the heavy probes write;
//! put(): if (!fNvram) return false;                      // never writes
//! ```
//!
//! The reason is documented in the source: this machine has no serial port,
//! the store is small, and 0.5.0 proved writes fail once it is exhausted.
//! Deletes only flip a header bit, which is why cleanup still works.
//!
//! # Rate limits
//!
//! | Constant | Value | Meaning |
//! |---|---:|---|
//! | `kBeatMs` | 30 000 | diagnostic-mode beat spacing |
//! | `kQuietBeatMs` | 1 000 | quiet-mode console tick |
//! | `kMaxBeats` | 20 | diagnostic beats (10 minutes) |
//! | quiet stop | 600 | quiet beats, then the re-arm stops |
//! | `kMaxPsWrites` | 4 | process-list writes per boot |
//! | `kMaxMntWrites` | 2 | mount-table writes per boot |
//! | `kMaxEventFlushes` | 8 | trace flushes |
//! | `kMaxSelectors` | 24 | traced selector slots |
//! | `kEventDelayMs` | 1 000 | coalescing window for a burst of calls |
//! | `kVarBytes` | 2 000 | largest single variable |
//! | `kTraceBytes` | 512 | trace blob |
//! | `kPsBytes` | 1 500 | process list |
//! | `kDmesgBytes` | 1 900 | retained kernel log |
//!
//! Beat indices are 1-based: beat 2 is 60 s, beat 6 is 180 s, beat 10 is
//! 300 s, which is why the source comments name those seconds.

/// Boot argument that turns NVRAM writes on. Off by default.
pub const BOOT_ARG_NVRAM: &str = "nvfb-nvram";
/// Boot argument that enables the heavy PCI/storage probes.
pub const BOOT_ARG_PROBE: &str = "nvfb-probe";
/// Boot argument that enables the interactive diagnostic build.
pub const BOOT_ARG_DIAG: &str = "nvfb-diag";

/// Every variable any version of the driver has written.
pub const ALL_VARIABLES: [&str; 13] = [
    "nvfb-trace",
    "nvfb-beat",
    "nvfb-ps",
    "nvfb-mnt",
    "nvfb-dmesg0",
    "nvfb-dmesg1",
    "nvfb-dmesg2",
    "nvfb-stor",
    "nvfb-pci0",
    "nvfb-pci1",
    "nvfb-pci2",
    "nvfb-pci3",
    "nvfb-pci4",
];

/// Variables only the heavy probes write.
pub const STALE_VARIABLES: [&str; 8] = [
    "nvfb-pci0",
    "nvfb-pci1",
    "nvfb-pci2",
    "nvfb-pci3",
    "nvfb-pci4",
    "nvfb-stor",
    "nvfb-dmesg1",
    "nvfb-dmesg2",
];

pub const BEAT_MS: u32 = 30_000;
pub const QUIET_BEAT_MS: u32 = 1_000;
pub const MAX_BEATS: u32 = 20;
pub const QUIET_MAX_BEATS: u32 = 600;
pub const MAX_PS_WRITES: u32 = 4;
pub const MAX_MNT_WRITES: u32 = 2;
pub const MAX_EVENT_FLUSHES: u32 = 8;
pub const MAX_SELECTORS: u32 = 24;
pub const EVENT_DELAY_MS: u32 = 1_000;
pub const VAR_BYTES: usize = 2_000;
pub const TRACE_BYTES: usize = 512;
pub const PS_BYTES: usize = 1_500;
pub const DMESG_BYTES: usize = 1_900;
pub const DMESG_VARIABLES: u32 = 1;

/// `isProbeBeat`: registry/storage snapshot at beat 2 (60 s).
pub fn is_probe_beat(beat: u32) -> bool {
    beat == 2
}

/// `isDmesgBeat`: kernel log at beat 6 (180 s).
pub fn is_dmesg_beat(beat: u32) -> bool {
    beat == 6
}

/// `isPsBeat`: process list at 60/120/180/300 s.
pub fn is_ps_beat(beat: u32) -> bool {
    matches!(beat, 2 | 4 | 6 | 10)
}

/// Whether a variable name belongs to the driver's namespace.
pub fn is_known_variable(name: &str) -> bool {
    ALL_VARIABLES.contains(&name)
}

/// The three boot arguments, resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvramPolicy {
    pub enabled: bool,
    pub probe: bool,
    pub diag: bool,
}

impl NvramPolicy {
    pub fn new(enabled: bool, probe: bool, diag: bool) -> Self {
        Self {
            enabled,
            probe,
            diag,
        }
    }

    /// Resolve the boot arguments. The parser returns the argument's integer
    /// value, mirroring `PE_parse_boot_argn`; a non-zero value enables.
    pub fn from_boot_args<F>(parse: F) -> Self
    where
        F: Fn(&str) -> Option<i32>,
    {
        let on = |name: &str| parse(name).is_some_and(|value| value != 0);
        Self {
            enabled: on(BOOT_ARG_NVRAM),
            probe: on(BOOT_ARG_PROBE),
            diag: on(BOOT_ARG_DIAG),
        }
    }

    /// Variables to delete at start.
    ///
    /// * Writes off: every variable, so the firmware can reclaim the space.
    /// * Writes on, heavy probes off: only the probe variables.
    /// * Both on: nothing.
    pub fn deletions(&self) -> &'static [&'static str] {
        if !self.enabled {
            &ALL_VARIABLES
        } else if !self.probe {
            &STALE_VARIABLES
        } else {
            &[]
        }
    }

    /// `put()` returns false without writing when the gate is closed.
    pub fn may_write(&self) -> bool {
        self.enabled
    }

    /// `put()` itself: `Some(bytes)` only when writes are enabled.
    pub fn put<'a>(&self, bytes: &'a [u8]) -> Option<&'a [u8]> {
        self.may_write().then_some(bytes)
    }

    /// Beat spacing: 30 s in the diagnostic build, 1 s in the quiet one.
    pub fn beat_interval_ms(&self) -> u32 {
        if self.diag { BEAT_MS } else { QUIET_BEAT_MS }
    }

    /// Last beat index that still re-arms.
    pub fn max_beats(&self) -> u32 {
        if self.diag {
            MAX_BEATS
        } else {
            QUIET_MAX_BEATS
        }
    }

    /// Whether `beat` schedules another callout (`beat < max`).
    pub fn should_rearm(&self, beat: u32) -> bool {
        beat < self.max_beats()
    }

    /// What `start()` does once, before the first timer fires.
    pub fn start_plan(&self) -> StartPlan {
        StartPlan {
            // `if (!fDiag) writeBeat(0);` - proves the write path early in the
            // quiet build; the diagnostic build starts at beat 1.
            write_beat_zero: !self.diag,
            trace_flush: true,
            deletions: self.deletions(),
        }
    }

    /// What one beat does. `dirty` is the trace-dirty flag the caller owns.
    pub fn beat_plan(&self, beat: u32, dirty: bool) -> BeatPlan {
        let probe_scan = self.probe && is_probe_beat(beat);
        if self.diag {
            BeatPlan {
                beat,
                console_alive: false,
                status_log: true,
                nvram_beat: true,
                trace_flush: dirty,
                mounts: beat == 1 || is_ps_beat(beat),
                processes: is_ps_beat(beat),
                probe_scan,
                dmesg: is_dmesg_beat(beat),
            }
        } else {
            // Quiet: the console and nothing else. 0.23.0 showed the thread
            // stops coming back after a handful of NVRAM writes.
            BeatPlan {
                beat,
                console_alive: true,
                status_log: false,
                nvram_beat: false,
                trace_flush: false,
                mounts: false,
                processes: false,
                probe_scan: false,
                dmesg: false,
            }
        }
    }
}

/// One-shot work in `start()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartPlan {
    pub write_beat_zero: bool,
    pub trace_flush: bool,
    pub deletions: &'static [&'static str],
}

/// Per-beat work, after the dirty flag and the beat index are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BeatPlan {
    pub beat: u32,
    /// `IOLog("NVFramebuffer: alive t=%us beat=%u\n", ...)`.
    pub console_alive: bool,
    /// `logStatus()` summary line, diagnostic build only.
    pub status_log: bool,
    pub nvram_beat: bool,
    pub trace_flush: bool,
    pub mounts: bool,
    pub processes: bool,
    pub probe_scan: bool,
    pub dmesg: bool,
}

/// Per-variable write budget, exhausted the same way the source's counters are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WriteBudget {
    pub processes: u32,
    pub mounts: u32,
}

impl WriteBudget {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserve one process-list write.
    pub fn try_processes(&mut self) -> bool {
        if self.processes >= MAX_PS_WRITES {
            return false;
        }
        self.processes += 1;
        true
    }

    /// Reserve one mount-table write.
    pub fn try_mounts(&mut self) -> bool {
        if self.mounts >= MAX_MNT_WRITES {
            return false;
        }
        self.mounts += 1;
        true
    }
}

/// Trace-side budget: flush count and selector slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TraceBudget {
    pub flushes: u32,
    pub selectors: u32,
}

impl TraceBudget {
    pub fn new() -> Self {
        Self::default()
    }

    /// `++fFlushes` has no cap in `flushTrace`, but the callout only fires
    /// while the beat is armed; `kMaxEventFlushes` bounds the event-driven
    /// path. Both are exposed so a caller can enforce either.
    pub fn try_flush(&mut self) -> bool {
        if self.flushes >= MAX_EVENT_FLUSHES {
            return false;
        }
        self.flushes += 1;
        true
    }

    /// Reserve a selector slot; past 24 the slot is dropped.
    pub fn try_selector(&mut self) -> Option<u32> {
        if self.selectors >= MAX_SELECTORS {
            return None;
        }
        let slot = self.selectors;
        self.selectors += 1;
        Some(slot)
    }
}

/// `kEventDelayMs` coalescing: a burst of calls becomes one write, and a new
/// write is due only after the window has elapsed.
pub fn event_flush_due(last_flush_ms: u64, now_ms: u64, dirty: bool) -> bool {
    dirty && now_ms.saturating_sub(last_flush_ms) >= u64::from(EVENT_DELAY_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boot_args(pairs: &[(&str, i32)]) -> NvramPolicy {
        let owned: Vec<(String, i32)> = pairs.iter().map(|(k, v)| ((*k).to_string(), *v)).collect();
        NvramPolicy::from_boot_args(move |name| {
            owned
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| *value)
        })
    }

    #[test]
    fn gate_is_off_by_default() {
        let policy = boot_args(&[]);
        assert!(!policy.enabled);
        assert!(!policy.probe);
        assert!(!policy.diag);
        assert_eq!(policy.deletions().len(), ALL_VARIABLES.len());
        assert_eq!(policy.put(b"x"), None);
        assert!(!policy.may_write());
    }

    #[test]
    fn nvfb_nvram_nonzero_enables_writes() {
        assert!(boot_args(&[("nvfb-nvram", 1)]).enabled);
        // `PE_parse_boot_argn` yields the integer; any non-zero value is truthy
        // in `&& nvramArg`.
        assert!(boot_args(&[("nvfb-nvram", 2)]).enabled);
        assert!(!boot_args(&[("nvfb-nvram", 0)]).enabled);
        assert_eq!(
            boot_args(&[("nvfb-nvram", 1)]).put(b"abc"),
            Some(&b"abc"[..])
        );
    }

    #[test]
    fn stale_variables_are_deleted_when_probes_are_off() {
        let policy = boot_args(&[("nvfb-nvram", 1)]);
        assert_eq!(policy.deletions(), &STALE_VARIABLES);
        assert_eq!(policy.deletions().len(), 8);
        let full = boot_args(&[("nvfb-nvram", 1), ("nvfb-probe", 1)]);
        assert!(full.deletions().is_empty());
    }

    #[test]
    fn every_stale_variable_is_a_known_variable() {
        for name in STALE_VARIABLES {
            assert!(is_known_variable(name), "{name}");
            assert!(ALL_VARIABLES.contains(&name), "{name}");
        }
        assert!(!is_known_variable("nvfb-nvram"));
    }

    #[test]
    fn beat_spacing_and_stop_depend_on_mode() {
        let diag = boot_args(&[("nvfb-diag", 1)]);
        assert_eq!(diag.beat_interval_ms(), BEAT_MS);
        assert_eq!(diag.max_beats(), MAX_BEATS);
        assert!(diag.should_rearm(19));
        assert!(!diag.should_rearm(20));

        let quiet = boot_args(&[]);
        assert_eq!(quiet.beat_interval_ms(), QUIET_BEAT_MS);
        assert_eq!(quiet.max_beats(), QUIET_MAX_BEATS);
        assert!(quiet.should_rearm(599));
        assert!(!quiet.should_rearm(600));
    }

    #[test]
    fn start_plan_writes_beat_zero_only_when_quiet() {
        let quiet = boot_args(&[("nvfb-nvram", 1)]);
        assert!(quiet.start_plan().write_beat_zero);
        // Diagnostic mode needs both nvfb-diag and nvfb-probe to keep every
        // variable; with only nvfb-diag the stale probe set is still deleted.
        let diag = boot_args(&[("nvfb-nvram", 1), ("nvfb-diag", 1)]);
        assert!(!diag.start_plan().write_beat_zero);
        assert_eq!(diag.start_plan().deletions, &STALE_VARIABLES);
        let full = boot_args(&[("nvfb-nvram", 1), ("nvfb-diag", 1), ("nvfb-probe", 1)]);
        assert!(full.start_plan().deletions.is_empty());
    }

    #[test]
    fn diagnostic_beat_schedule_matches_source_indices() {
        let policy = boot_args(&[("nvfb-diag", 1), ("nvfb-probe", 1)]);
        let beat1 = policy.beat_plan(1, false);
        assert!(beat1.nvram_beat);
        assert!(beat1.mounts);
        assert!(!beat1.processes);
        assert!(!beat1.probe_scan);

        let beat2 = policy.beat_plan(2, true);
        assert!(beat2.trace_flush);
        assert!(beat2.mounts);
        assert!(beat2.processes);
        assert!(beat2.probe_scan);
        assert!(!beat2.dmesg);

        let beat3 = policy.beat_plan(3, false);
        assert!(!beat3.mounts);
        assert!(!beat3.processes);
        assert!(!beat3.probe_scan);

        let beat6 = policy.beat_plan(6, false);
        assert!(beat6.processes);
        assert!(beat6.dmesg);

        let beat10 = policy.beat_plan(10, false);
        assert!(beat10.processes);
        assert!(!beat10.dmesg);
    }

    #[test]
    fn probe_scan_requires_nvfb_probe() {
        let policy = boot_args(&[("nvfb-diag", 1)]);
        assert!(!policy.beat_plan(2, false).probe_scan);
        let with_probe = boot_args(&[("nvfb-diag", 1), ("nvfb-probe", 1)]);
        assert!(with_probe.beat_plan(2, false).probe_scan);
    }

    #[test]
    fn quiet_beat_never_writes_nvram() {
        let policy = boot_args(&[("nvfb-nvram", 1)]);
        let plan = policy.beat_plan(2, true);
        assert!(plan.console_alive);
        assert!(!plan.nvram_beat);
        assert!(!plan.trace_flush);
        assert!(!plan.processes);
        assert!(!plan.mounts);
        assert!(!plan.status_log);
    }

    #[test]
    fn process_and_mount_writes_are_capped() {
        let mut budget = WriteBudget::new();
        for _ in 0..MAX_PS_WRITES {
            assert!(budget.try_processes());
        }
        assert!(!budget.try_processes());
        for _ in 0..MAX_MNT_WRITES {
            assert!(budget.try_mounts());
        }
        assert!(!budget.try_mounts());
    }

    #[test]
    fn trace_budget_caps_flushes_and_selectors() {
        let mut budget = TraceBudget::new();
        let slots: Vec<u32> = (0..MAX_SELECTORS)
            .filter_map(|_| budget.try_selector())
            .collect();
        assert_eq!(slots.len(), MAX_SELECTORS as usize);
        assert_eq!(slots.first(), Some(&0));
        assert_eq!(slots.last(), Some(&(MAX_SELECTORS - 1)));
        assert_eq!(budget.try_selector(), None);
        for _ in 0..MAX_EVENT_FLUSHES {
            assert!(budget.try_flush());
        }
        assert!(!budget.try_flush());
    }

    #[test]
    fn event_flush_coalesces_within_one_second() {
        assert!(!event_flush_due(0, 999, true));
        assert!(event_flush_due(0, 1000, true));
        assert!(!event_flush_due(0, 1000, false));
        assert!(event_flush_due(1000, 3000, true));
        // A clock that appears to go backwards must not underflow.
        assert!(!event_flush_due(5000, 1000, true));
    }
}
