//! Hardware-only rendering gate for the macOS NVIDIA driver port.
//!
//! The driver tree still contains CPU implementations that stand in for GPU
//! work (CPU mip generation, CPU MSAA resolve, CPU copy-engine emulation,
//! software cursor, CPU triangle setup, ...). See `docs/SOFTWARE-PATHS.md` for
//! every site and its source line. A benchmark that only measures frame time
//! cannot tell a hardware path from one of those CPU paths, so the claim
//! "hardware-only rendering" needs a counter that must stay at zero.
//!
//! This crate is that counter and the rule on top of it:
//!
//! * [`FallbackKind`] is the closed taxonomy of software fallbacks. Unknown
//!   report sites use [`FallbackKind::Other`] with a stable text token, so a
//!   new fallback can be reported without changing this crate.
//! * [`Telemetry`] counts events per kind. It is `Sync`, uses atomics for the
//!   named kinds and a `Mutex` for the `Other` map, and has no dependencies.
//! * [`Snapshot`] is a frozen point-in-time copy of those counters, plus the
//!   set of kinds that were *ever* recorded in the current epoch.
//! * [`HardwareOnlyGate`] certifies a [`Snapshot`]: every counter must be zero
//!   *and* a calibration phase must have observed every required kind, so a
//!   binary with the probes compiled out cannot pass by staying silent.
//! * [`RunReport`] brackets a measured run and yields the delta between two
//!   snapshots. [`RunReport::verdict`] fails on any delta greater than zero.
//!
//! # Calibration semantics
//!
//! Counters alone are not evidence: a run where nothing was ever recorded
//! looks identical to a run where the instrumentation is missing. The gate
//! therefore has two independent conditions.
//!
//! 1. *Calibration phase*: a workload that deliberately provokes each
//!    fallback the platform is expected to be able to produce, while a
//!    [`Telemetry`] instance is live. Each observed kind is remembered.
//! 2. *Measurement phase*: counters are zeroed with [`Telemetry::reset`],
//!    which keeps the observation set, and the run is measured.
//!
//! [`HardwareOnlyGate::require_instrumented`] passes only when every required
//! kind is in the observation set. [`Telemetry::reset_calibration`] clears
//! that set for a fresh calibration; it does not touch counters or the epoch.
//! Requiring an empty list is rejected ([`GateError::NoRequirements`]) because
//! it would make the check vacuous.
//!
//! # Reset and epoch semantics
//!
//! [`Telemetry::reset`] zeroes every counter and increments the epoch.
//! Observation evidence survives (that is the point of calibration), but any
//! [`RunReport`] whose start and end snapshots carry different epochs fails
//! with [`GateError::ResetDuringRun`]. Without that check a reset in the
//! middle of a run would launder a non-zero counter back to zero and the
//! delta would read as a pass.
//!
//! # Snapshot consistency
//!
//! A snapshot reads each counter once. It is a per-counter point-in-time copy,
//! not an atomic cut across all counters: on a live process, concurrent
//! [`Telemetry::record`] calls can land between two reads. Take snapshots
//! after the work being measured has quiesced (or while it is single-threaded)
//! when the exact total matters.
//!
//! # Example
//!
//! ```
//! use nvhwd::{FallbackKind, HardwareOnlyGate, RunReport, Telemetry};
//!
//! let tel = Telemetry::new();
//! tel.record(FallbackKind::CpuCopy); // calibration: provoke the fallback once
//! tel.reset();                       // counters zero, evidence kept
//!
//! let gate = HardwareOnlyGate::new(&[FallbackKind::CpuCopy]);
//! let mut run = RunReport::start(&tel);
//! // ... run the workload that must stay on the GPU ...
//! run.end(&tel);
//!
//! assert!(gate.certify(run.end_snapshot().unwrap()).is_ok());
//! assert!(run.verdict_with(&gate).is_ok());
//! ```

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Number of named (non-`Other`) fallback kinds.
pub const NAMED_KIND_COUNT: usize = 9;

/// Every software fallback the driver is known to contain.
///
/// The discriminants are explicit because the shim and the documentation
/// refer to the kinds by number as well as by name.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FallbackKind {
    /// CPU mipmap chain generation (`nvGenerateMips`). Source id 1.
    CpuMips = 1,
    /// CPU multisample resolve (`nvResolve`). Source id 2.
    CpuResolve = 2,
    /// CPU block-linear tile / detile copy (the native615 CPU blitter). Id 3.
    CpuDetile = 3,
    /// Any other CPU copy or fill of memory the GPU is supposed to move. Id 4.
    CpuCopy = 4,
    /// The OS compositor composited the frame because no accelerator was
    /// active. Reported by the probe, not by a driver call site. Id 5.
    SoftwareCompositor = 5,
    /// The cursor was drawn by the system instead of the display hardware. Id 6.
    SoftwareCursor = 6,
    /// CPU-side clip-space readback and per-triangle setup (`nvRenderDraw`). Id 7.
    CpuClip = 7,
    /// A CPU shader interpreter. No such path exists in the tree today; the
    /// variant exists so a future one cannot be reported as "nothing". Id 8.
    CpuShader = 8,
    /// CPU-side row repacking for a texture upload. Id 9.
    CpuTextureUpload = 9,
    /// A fallback outside this taxonomy. The token must be stable, lowercase
    /// and unique per site (for example `"sw-raster-on-cpu"`).
    Other(&'static str),
}

impl FallbackKind {
    /// The named kinds in discriminant order.
    pub const NAMED: [FallbackKind; NAMED_KIND_COUNT] = [
        FallbackKind::CpuMips,
        FallbackKind::CpuResolve,
        FallbackKind::CpuDetile,
        FallbackKind::CpuCopy,
        FallbackKind::SoftwareCompositor,
        FallbackKind::SoftwareCursor,
        FallbackKind::CpuClip,
        FallbackKind::CpuShader,
        FallbackKind::CpuTextureUpload,
    ];

    /// Slot in the atomic counter array, or `None` for [`FallbackKind::Other`].
    pub const fn index(self) -> Option<usize> {
        match self {
            FallbackKind::CpuMips => Some(0),
            FallbackKind::CpuResolve => Some(1),
            FallbackKind::CpuDetile => Some(2),
            FallbackKind::CpuCopy => Some(3),
            FallbackKind::SoftwareCompositor => Some(4),
            FallbackKind::SoftwareCursor => Some(5),
            FallbackKind::CpuClip => Some(6),
            FallbackKind::CpuShader => Some(7),
            FallbackKind::CpuTextureUpload => Some(8),
            FallbackKind::Other(_) => None,
        }
    }

    /// Stable lowercase name used in reports and in the telemetry key suffix.
    /// `Other` carries the caller's token verbatim.
    pub const fn name(self) -> &'static str {
        match self {
            FallbackKind::CpuMips => "cpu-mips",
            FallbackKind::CpuResolve => "cpu-resolve",
            FallbackKind::CpuDetile => "cpu-detile",
            FallbackKind::CpuCopy => "cpu-copy",
            FallbackKind::SoftwareCompositor => "software-compositor",
            FallbackKind::SoftwareCursor => "software-cursor",
            FallbackKind::CpuClip => "cpu-clip",
            FallbackKind::CpuShader => "cpu-shader",
            FallbackKind::CpuTextureUpload => "cpu-texture-upload",
            FallbackKind::Other(token) => token,
        }
    }

    /// IORegistry property name the shim must publish for this kind.
    ///
    /// Named kinds have a fixed key (`NVHWD-fallback-<name>`); `Other` has
    /// none, because its token is caller-chosen and must not collide with the
    /// fixed keys. A shim that reports an `Other` event publishes
    /// `NVHWD-fallback-other` and names the token in its event stream instead.
    pub const fn telemetry_key(self) -> Option<&'static str> {
        match self {
            FallbackKind::CpuMips => Some("NVHWD-fallback-cpu-mips"),
            FallbackKind::CpuResolve => Some("NVHWD-fallback-cpu-resolve"),
            FallbackKind::CpuDetile => Some("NVHWD-fallback-cpu-detile"),
            FallbackKind::CpuCopy => Some("NVHWD-fallback-cpu-copy"),
            FallbackKind::SoftwareCompositor => Some("NVHWD-fallback-software-compositor"),
            FallbackKind::SoftwareCursor => Some("NVHWD-fallback-software-cursor"),
            FallbackKind::CpuClip => Some("NVHWD-fallback-cpu-clip"),
            FallbackKind::CpuShader => Some("NVHWD-fallback-cpu-shader"),
            FallbackKind::CpuTextureUpload => Some("NVHWD-fallback-cpu-texture-upload"),
            FallbackKind::Other(_) => None,
        }
    }
}

impl fmt::Display for FallbackKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The kinds and counts that failed a check, in kind order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FallbackHits {
    hits: Vec<(FallbackKind, u64)>,
    total: u64,
}

impl FallbackHits {
    fn from_counts(counts: &BTreeMap<FallbackKind, u64>) -> Option<Self> {
        let hits: Vec<(FallbackKind, u64)> = counts
            .iter()
            .filter(|(_, n)| **n > 0)
            .map(|(kind, n)| (*kind, *n))
            .collect();
        if hits.is_empty() {
            return None;
        }
        let total = hits.iter().fold(0u64, |acc, (_, n)| acc.saturating_add(*n));
        Some(FallbackHits { hits, total })
    }

    /// `(kind, count)` pairs, one per non-zero kind.
    pub fn hits(&self) -> &[(FallbackKind, u64)] {
        &self.hits
    }

    /// Sum of every count in [`FallbackHits::hits`].
    pub fn total(&self) -> u64 {
        self.total
    }

    /// The failing kinds without their counts.
    pub fn kinds(&self) -> impl Iterator<Item = FallbackKind> + '_ {
        self.hits.iter().map(|(kind, _)| *kind)
    }
}

impl fmt::Display for FallbackHits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} fallback event(s) across {} kind(s): ",
            self.total,
            self.hits.len()
        )?;
        for (i, (kind, n)) in self.hits.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{kind}={n}")?;
        }
        Ok(())
    }
}

/// Why a run cannot be certified as hardware-only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateError {
    /// At least one counter was non-zero.
    Fallbacks(FallbackHits),
    /// Counters were clean, but calibration never observed these kinds.
    Uninstrumented { missing: Vec<FallbackKind> },
    /// The gate was constructed without required kinds; a vacuous
    /// instrumentation check is refused.
    NoRequirements,
    /// The run has no end snapshot yet.
    Incomplete,
    /// The telemetry was reset between the start and end snapshot, so the
    /// delta cannot be trusted.
    ResetDuringRun { start_epoch: u64, end_epoch: u64 },
}

impl fmt::Display for GateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GateError::Fallbacks(hits) => write!(f, "hardware-only gate failed: {hits}"),
            GateError::Uninstrumented { missing } => {
                write!(
                    f,
                    "hardware-only gate: calibration never observed {} required fallback kind(s): ",
                    missing.len()
                )?;
                for (i, kind) in missing.iter().enumerate() {
                    if i > 0 {
                        f.write_str(", ")?;
                    }
                    f.write_str(kind.name())?;
                }
                Ok(())
            }
            GateError::NoRequirements => f.write_str(
                "hardware-only gate: no required fallback kinds; an empty calibration list cannot prove instrumentation",
            ),
            GateError::Incomplete => f.write_str(
                "hardware-only verdict: no end snapshot; call RunReport::end before asking for a verdict",
            ),
            GateError::ResetDuringRun { start_epoch, end_epoch } => write!(
                f,
                "hardware-only verdict: telemetry was reset during the run (epoch {start_epoch} -> {end_epoch}); counters cannot be trusted"
            ),
        }
    }
}

impl std::error::Error for GateError {}

/// A frozen copy of the counters plus the calibration evidence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    epoch: u64,
    counts: BTreeMap<FallbackKind, u64>,
    observed: BTreeSet<FallbackKind>,
}

impl Snapshot {
    /// An all-zero snapshot with epoch 0 and no observed kinds.
    pub fn empty() -> Self {
        Snapshot::default()
    }

    /// Epoch of the telemetry this snapshot came from. Increments on reset.
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Count for one kind (0 when it was never recorded).
    pub fn count(&self, kind: FallbackKind) -> u64 {
        self.counts.get(&kind).copied().unwrap_or(0)
    }

    /// Sum of all counts, saturating instead of wrapping.
    pub fn total(&self) -> u64 {
        self.counts
            .values()
            .fold(0u64, |acc, n| acc.saturating_add(*n))
    }

    /// True when every counter is zero.
    pub fn is_clean(&self) -> bool {
        self.counts.values().all(|n| *n == 0)
    }

    /// True when this kind was recorded at least once in this epoch.
    pub fn was_observed(&self, kind: FallbackKind) -> bool {
        self.observed.contains(&kind)
    }

    /// Every kind observed at least once in this epoch, in name order.
    pub fn observed_kinds(&self) -> impl Iterator<Item = FallbackKind> + '_ {
        self.observed.iter().copied()
    }

    /// Non-zero `(kind, count)` pairs in kind order. Zero-count kinds are not
    /// stored, so this is the same set used by [`Snapshot::total`].
    pub fn entries(&self) -> impl Iterator<Item = (FallbackKind, u64)> + '_ {
        self.counts.iter().map(|(kind, n)| (*kind, *n))
    }

    /// Record one event. Also proves the probe for this kind is live.
    pub fn record(&mut self, kind: FallbackKind) {
        self.record_n(kind, 1);
    }

    /// Record `n` events. `n == 0` is a no-op and does not prove
    /// instrumentation, because nothing was observed.
    pub fn record_n(&mut self, kind: FallbackKind, n: u64) {
        if n == 0 {
            return;
        }
        let slot = self.counts.entry(kind).or_insert(0);
        *slot = slot.saturating_add(n);
        self.observed.insert(kind);
    }

    /// Non-zero counters as a typed failure payload, or `None` when clean.
    pub fn nonzero(&self) -> Option<FallbackHits> {
        FallbackHits::from_counts(&self.counts)
    }

    /// Counter difference `self - start`, saturating at zero, with the
    /// observation set restricted to kinds first observed in this window.
    ///
    /// Saturating is deliberate: a delta must never underflow into a huge
    /// number. A reset inside a measured window still has to be rejected by
    /// the caller (see [`RunReport::verdict`]), because saturating would
    /// under-report that window instead of failing it.
    pub fn delta_since(&self, start: &Snapshot) -> Snapshot {
        let mut counts = BTreeMap::new();
        for (kind, end) in &self.counts {
            let base = start.count(*kind);
            let delta = end.saturating_sub(base);
            if delta > 0 {
                counts.insert(*kind, delta);
            }
        }
        let mut observed = BTreeSet::new();
        for kind in &self.observed {
            if !start.observed.contains(kind) {
                observed.insert(*kind);
            }
        }
        Snapshot {
            epoch: self.epoch,
            counts,
            observed,
        }
    }
}

#[derive(Default)]
struct OtherState {
    counts: BTreeMap<&'static str, u64>,
    observed: BTreeSet<&'static str>,
}

/// Per-kind fallback counters shared by the driver, the shims and the tests.
///
/// `record` is safe to call from several threads. Nothing here reads the
/// clock, the filesystem, the environment or IORegistry: the shim decides what
/// to report, this type only counts and certifies.
pub struct Telemetry {
    epoch: AtomicU64,
    counts: [AtomicU64; NAMED_KIND_COUNT],
    observed: [AtomicBool; NAMED_KIND_COUNT],
    other: Mutex<OtherState>,
}

impl Telemetry {
    /// A fresh, all-zero instance in epoch 0.
    pub fn new() -> Self {
        Telemetry {
            epoch: AtomicU64::new(0),
            counts: std::array::from_fn(|_| AtomicU64::new(0)),
            observed: std::array::from_fn(|_| AtomicBool::new(false)),
            other: Mutex::new(OtherState::default()),
        }
    }

    fn other(&self) -> std::sync::MutexGuard<'_, OtherState> {
        // A panic while holding the lock cannot corrupt a counter map; recover
        // the data instead of turning every later record into a panic.
        self.other
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn add(slot: &AtomicU64, n: u64) {
        let mut current = slot.load(Ordering::Relaxed);
        loop {
            let next = current.saturating_add(n);
            match slot.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return,
                Err(actual) => current = actual,
            }
        }
    }

    /// Current epoch; incremented by [`Telemetry::reset`].
    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Relaxed)
    }

    /// Record one fallback event.
    pub fn record(&self, kind: FallbackKind) {
        self.record_n(kind, 1);
    }

    /// Record `n` fallback events. `n == 0` is ignored (it proves nothing).
    pub fn record_n(&self, kind: FallbackKind, n: u64) {
        if n == 0 {
            return;
        }
        match kind.index() {
            Some(i) => {
                Self::add(&self.counts[i], n);
                self.observed[i].store(true, Ordering::Relaxed);
            }
            None => {
                let FallbackKind::Other(token) = kind else {
                    return;
                };
                let mut other = self.other();
                let slot = other.counts.entry(token).or_insert(0);
                *slot = slot.saturating_add(n);
                other.observed.insert(token);
            }
        }
    }

    /// Freeze the counters and the calibration evidence.
    pub fn snapshot(&self) -> Snapshot {
        let epoch = self.epoch.load(Ordering::Relaxed);
        let mut counts = BTreeMap::new();
        let mut observed = BTreeSet::new();
        for (i, kind) in FallbackKind::NAMED.iter().enumerate() {
            let n = self.counts[i].load(Ordering::Relaxed);
            if n > 0 {
                counts.insert(*kind, n);
            }
            if self.observed[i].load(Ordering::Relaxed) {
                observed.insert(*kind);
            }
        }
        {
            let other = self.other();
            for (token, n) in &other.counts {
                if *n > 0 {
                    counts.insert(FallbackKind::Other(token), *n);
                }
            }
            for token in &other.observed {
                observed.insert(FallbackKind::Other(token));
            }
        }
        Snapshot {
            epoch,
            counts,
            observed,
        }
    }

    /// Zero every counter and start a new epoch. Calibration evidence is
    /// kept, because proving a probe alive is a property of the binary, not
    /// of the measurement window.
    pub fn reset(&self) {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        for slot in &self.counts {
            slot.store(0, Ordering::Relaxed);
        }
        let mut other = self.other();
        for n in other.counts.values_mut() {
            *n = 0;
        }
    }

    /// Forget which kinds were observed, without touching counters or the
    /// epoch. Use before a fresh calibration phase.
    pub fn reset_calibration(&self) {
        for flag in &self.observed {
            flag.store(false, Ordering::Relaxed);
        }
        self.other().observed.clear();
    }
}

impl Default for Telemetry {
    fn default() -> Self {
        Telemetry::new()
    }
}

impl fmt::Debug for Telemetry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let snap = self.snapshot();
        f.debug_struct("Telemetry")
            .field("epoch", &snap.epoch)
            .field("counts", &snap.counts)
            .field("observed", &snap.observed)
            .finish()
    }
}

/// The hardware-only rule over [`Snapshot`]s.
///
/// `required` is the calibration list: each kind the platform is expected to
/// be able to produce must have been observed at least once before the gate
/// can certify a clean measurement. Order is preserved and duplicates are
/// removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardwareOnlyGate {
    required: Vec<FallbackKind>,
}

impl HardwareOnlyGate {
    /// Build a gate. Passing an empty slice is allowed here but every
    /// instrumentation check on it fails with [`GateError::NoRequirements`].
    pub fn new(required: &[FallbackKind]) -> Self {
        let mut list = Vec::with_capacity(required.len());
        for kind in required {
            if !list.contains(kind) {
                list.push(*kind);
            }
        }
        HardwareOnlyGate { required: list }
    }

    /// The calibration list, de-duplicated and in the order given.
    pub fn required(&self) -> &[FallbackKind] {
        &self.required
    }

    /// Counter rule only: passes when every counter in `snapshot` is zero.
    pub fn check(&self, snapshot: &Snapshot) -> Result<(), GateError> {
        match snapshot.nonzero() {
            Some(hits) => Err(GateError::Fallbacks(hits)),
            None => Ok(()),
        }
    }

    /// Instrumentation rule only: every required kind must have been observed
    /// at least once in the snapshot's epoch.
    pub fn require_instrumented(&self, snapshot: &Snapshot) -> Result<(), GateError> {
        if self.required.is_empty() {
            return Err(GateError::NoRequirements);
        }
        let missing: Vec<FallbackKind> = self
            .required
            .iter()
            .copied()
            .filter(|kind| !snapshot.was_observed(*kind))
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(GateError::Uninstrumented { missing })
        }
    }

    /// The bench entry point: counters clean *and* instrumentation proven.
    /// Counters are checked first so a real fallback is reported as such
    /// rather than as a calibration problem.
    pub fn certify(&self, snapshot: &Snapshot) -> Result<(), GateError> {
        self.check(snapshot)?;
        self.require_instrumented(snapshot)
    }
}

/// Free-function form of [`HardwareOnlyGate::require_instrumented`], for
/// callers that already have a snapshot and a requirement list.
pub fn require_instrumented(
    snapshot: &Snapshot,
    required: &[FallbackKind],
) -> Result<(), GateError> {
    HardwareOnlyGate::new(required).require_instrumented(snapshot)
}

/// Start and end counters for one measured run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunReport {
    start: Snapshot,
    end: Option<Snapshot>,
}

impl RunReport {
    /// Take the baseline snapshot.
    pub fn start(telemetry: &Telemetry) -> Self {
        RunReport {
            start: telemetry.snapshot(),
            end: None,
        }
    }

    /// Take (or refresh) the end snapshot.
    pub fn end(&mut self, telemetry: &Telemetry) -> &mut Self {
        self.end = Some(telemetry.snapshot());
        self
    }

    /// Baseline snapshot.
    pub fn start_snapshot(&self) -> &Snapshot {
        &self.start
    }

    /// End snapshot, if [`RunReport::end`] has been called.
    pub fn end_snapshot(&self) -> Option<&Snapshot> {
        self.end.as_ref()
    }

    /// `end - start`, or `None` before [`RunReport::end`].
    ///
    /// Counters saturate at zero and the observation set is window-scoped, so
    /// a kind observed during calibration but not during the run is not
    /// counted as instrumentation for this window.
    pub fn delta(&self) -> Option<Snapshot> {
        self.end.as_ref().map(|end| end.delta_since(&self.start))
    }

    /// Fail on any positive delta, on a reset inside the window, or when the
    /// run was never closed.
    pub fn verdict(&self) -> Result<(), GateError> {
        let Some(end) = &self.end else {
            return Err(GateError::Incomplete);
        };
        if end.epoch() != self.start.epoch() {
            return Err(GateError::ResetDuringRun {
                start_epoch: self.start.epoch(),
                end_epoch: end.epoch(),
            });
        }
        let delta = end.delta_since(&self.start);
        match delta.nonzero() {
            Some(hits) => Err(GateError::Fallbacks(hits)),
            None => Ok(()),
        }
    }

    /// [`RunReport::verdict`] plus the gate's instrumentation rule over the
    /// calibration evidence recorded up to the end snapshot.
    ///
    /// Calibration is a separate phase: [`Telemetry::reset`] zeroes the
    /// counters and keeps the evidence, so a kind exercised before the run is
    /// still proof that its probe is live during the run. The delta's
    /// observation set remains window-scoped (useful to see which kinds the
    /// workload *touched*), but it is not what certification uses.
    pub fn verdict_with(&self, gate: &HardwareOnlyGate) -> Result<(), GateError> {
        self.verdict()?;
        let end = self.end.as_ref().ok_or(GateError::Incomplete)?;
        gate.require_instrumented(end)
    }
}
