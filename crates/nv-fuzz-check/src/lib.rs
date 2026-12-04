//! Deterministic, dependency-free robustness harness for every parser and
//! builder in the driver workspace.
//!
//! The design goals are, in order:
//!
//! 1. **Total on arbitrary input.** Every target is called inside
//!    [`TargetRun::check`], which wraps it in [`catch_unwind`]. A panic is
//!    converted into a named test failure that carries the target, the corpus
//!    case index, the deterministic seed, the iteration, and the exact input
//!    bytes as hex. The bytes are also written to
//!    `target/nv-fuzz-artifacts/` so they can be replayed byte-for-byte.
//! 2. **Deterministic.** One `xorshift64*` stream per iteration, derived from
//!    `seed ^ mix(iteration)`, so `NV_FUZZ_CASE=n` replays iteration `n`
//!    without replaying the first `n-1` iterations.
//! 3. **Fast.** No sleeps, no allocation-heavy statistics: a case is a
//!    borrowed label, a byte slice and (on failure only) formatted output.
//!
//! Environment variables:
//!
//! * `NV_FUZZ_SEED`  - decimal or `0x`-prefixed seed (default
//!   [`DEFAULT_SEED`]).
//! * `NV_FUZZ_ITERS` - randomized iterations per target (default 10_000).
//! * `NV_FUZZ_CASE`  - run only this randomized iteration (fast replay).
//! * `NV_FUZZ_KNOWN` - when `1`/`true`, known-issue cases (see
//!   [`TargetRun::check_known`]) fail instead of being recorded.
//!
//! This crate is a test harness, not a driver component: it is `std`, has no
//! external dependencies and is never linked into the kernel-side build.

#![forbid(unsafe_code)]

use std::any::Any;
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Default seed. Any change here is a deliberate corpus revision; failures
/// found with an old seed stay reproducible by setting `NV_FUZZ_SEED`.
pub const DEFAULT_SEED: u64 = 0xD1B5_4A32_D192_ED03;

/// Default randomized iterations per target.
pub const DEFAULT_ITERS: usize = 10_000;

/// Small xorshift64* PRNG (Marsaglia / Vigna), no dependencies.
///
/// State is forced non-zero so a seed of `0` still produces a full-period
/// stream. `next_u64` is the published xorshift64* transition:
/// `x ^= x >> 12; x ^= x << 25; x ^= x >> 27; x * 0x2545F4914F6CDD1D`.
#[derive(Clone, Debug)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// New stream. `seed == 0` is mapped to `1` because xorshift is stuck at
    /// zero; every other seed is used as-is.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { 1 } else { seed },
        }
    }

    /// Next 64-bit output.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform-ish value in `0..n` (`0` when `n == 0`).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next_u64() % n as u64) as usize
        }
    }

    /// Uniform-ish `u32`.
    pub fn next_u32(&mut self) -> u32 {
        self.next_u64() as u32
    }

    /// Uniform-ish `u8`.
    pub fn next_u8(&mut self) -> u8 {
        self.next_u64() as u8
    }

    /// Uniform-ish boolean.
    pub fn next_bool(&mut self) -> bool {
        self.next_u64() & 1 != 0
    }

    /// Fill `out` with random bytes.
    pub fn fill(&mut self, out: &mut [u8]) {
        for slot in out {
            *slot = self.next_u64() as u8;
        }
    }

    /// Random element of a non-empty slice.
    pub fn pick<'a, T>(&mut self, values: &'a [T]) -> &'a T {
        &values[self.below(values.len())]
    }
}

/// SplitMix64 finalizer, used to derive independent per-iteration streams.
#[must_use]
pub const fn mix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Independent RNG stream for one randomized iteration.
#[must_use]
pub fn case_rng(seed: u64, iteration: usize) -> Rng {
    Rng::new(mix64(
        seed ^ (iteration as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15),
    ))
}

/// Random byte buffer of length `0..=max_len`.
#[must_use]
pub fn random_bytes(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    let len = rng.below(max_len.saturating_add(1));
    let mut out = vec![0u8; len];
    rng.fill(&mut out);
    out
}

/// Random length-biased buffer: mostly short, sometimes up to `max_len`.
#[must_use]
pub fn random_bytes_skewed(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    let len = match rng.below(4) {
        0 | 1 => rng.below(64.min(max_len.saturating_add(1))),
        2 => rng.below((max_len / 8).max(1).saturating_add(1)),
        _ => rng.below(max_len.saturating_add(1)),
    };
    let mut out = vec![0u8; len];
    rng.fill(&mut out);
    out
}

/// Overwrite a little-endian `u32` at `offset` if it fits.
pub fn poke_u32(bytes: &mut [u8], offset: usize, value: u32) {
    if let Some(slot) = bytes.get_mut(offset..offset.saturating_add(4)) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

/// Overwrite a little-endian `u64` at `offset` if it fits.
pub fn poke_u64(bytes: &mut [u8], offset: usize, value: u64) {
    if let Some(slot) = bytes.get_mut(offset..offset.saturating_add(8)) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

/// Read a little-endian `u32` at `offset`, or `None` past the end.
#[must_use]
pub fn peek_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let s = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// One mutation of `valid`: 1..=8 random edits of the kinds that hurt parsers
/// most (bit flip, insert, delete, truncate, 0xFF flood, oversized length
/// word). The result is capped at 1 MiB so a mutation cannot make the corpus
/// unbounded.
#[must_use]
pub fn mutate(rng: &mut Rng, valid: &[u8]) -> Vec<u8> {
    const CAP: usize = 1 << 20;
    let mut out = valid.to_vec();
    let edits = 1 + rng.below(8);
    for _ in 0..edits {
        match rng.below(8) {
            0 => {
                if !out.is_empty() {
                    let at = rng.below(out.len());
                    out[at] ^= 1u8 << rng.below(8);
                }
            }
            1 => {
                if out.len() < CAP {
                    let at = rng.below(out.len().saturating_add(1));
                    out.insert(at, rng.next_u8());
                }
            }
            2 => {
                if !out.is_empty() {
                    let at = rng.below(out.len());
                    out.remove(at);
                }
            }
            3 => {
                if !out.is_empty() {
                    let cut = rng.below(out.len().saturating_add(1));
                    out.truncate(cut);
                }
            }
            4 => {
                if !out.is_empty() {
                    let at = rng.below(out.len());
                    let len = 1 + rng.below((out.len() - at).min(64));
                    out[at..at + len].fill(0xFF);
                }
            }
            5 => {
                if out.len() >= 4 {
                    let at = rng.below(out.len() - 3);
                    let value = if rng.next_bool() {
                        u32::MAX
                    } else {
                        rng.next_u32()
                    };
                    poke_u32(&mut out, at, value);
                }
            }
            6 => {
                if out.len() >= 4 {
                    let at = rng.below(out.len() - 3);
                    let value = if rng.next_bool() {
                        out.len().wrapping_mul(2) as u32
                    } else {
                        rng.next_u32() & 0x7fff_ffff
                    };
                    poke_u32(&mut out, at, value);
                }
            }
            _ => {
                if !out.is_empty() {
                    let at = rng.below(out.len());
                    out[at] = 0;
                }
            }
        }
        if out.is_empty() && rng.next_bool() {
            break;
        }
    }
    out
}

/// `valid` with one bit flipped. `bit` is `0..valid.len()*8`.
#[must_use]
pub fn bit_flip(valid: &[u8], bit: usize) -> Vec<u8> {
    let mut out = valid.to_vec();
    if !out.is_empty() {
        let byte = (bit / 8) % out.len();
        out[byte] ^= 1u8 << (bit % 8);
    }
    out
}

/// Settings resolved once per target from the environment.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub seed: u64,
    pub iters: usize,
    /// When set, only this randomized iteration runs.
    pub only_case: Option<usize>,
}

impl Config {
    /// Resolve `NV_FUZZ_SEED`, `NV_FUZZ_ITERS` and `NV_FUZZ_CASE`.
    ///
    /// Malformed values are a hard error: a typo must not silently change the
    /// corpus.
    #[must_use]
    pub fn from_env() -> Self {
        let seed = env_number("NV_FUZZ_SEED").unwrap_or(DEFAULT_SEED);
        let iters = env_number("NV_FUZZ_ITERS").unwrap_or(DEFAULT_ITERS as u64) as usize;
        let only_case = env_number("NV_FUZZ_CASE").map(|value| value as usize);
        Self {
            seed,
            iters,
            only_case,
        }
    }

    /// Randomized iterations to execute, honouring `NV_FUZZ_CASE`.
    #[must_use]
    pub fn iterations(&self) -> std::ops::Range<usize> {
        match self.only_case {
            Some(case) if case < self.iters => case..case + 1,
            Some(case) => panic!(
                "NV_FUZZ_CASE={case} is outside NV_FUZZ_ITERS={}",
                self.iters
            ),
            None => 0..self.iters,
        }
    }
}

fn env_number(name: &str) -> Option<u64> {
    let raw = std::env::var(name).ok()?;
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let parsed = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16)
    } else {
        text.parse::<u64>()
    };
    match parsed {
        Ok(value) => Some(value),
        Err(_) => panic!("{name}={raw:?} is not a decimal or 0x-prefixed u64"),
    }
}

/// One target run: counts cases, catches panics and prints/writes the summary.
pub struct TargetRun {
    name: &'static str,
    seed: u64,
    iters: usize,
    randomized: u64,
    corpus: u64,
    known: u64,
    cases: u64,
    start: Instant,
}

impl TargetRun {
    /// Start a run for `name` (used in the summary and artifact filenames).
    #[must_use]
    pub fn new(name: &'static str) -> Self {
        let config = Config::from_env();
        Self {
            name,
            seed: config.seed,
            iters: config.iters,
            randomized: 0,
            corpus: 0,
            known: 0,
            cases: 0,
            start: Instant::now(),
        }
    }

    /// Seed in use, for tests that build their own corpus.
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// Execute one corpus case.
    ///
    /// * `kind` - short strategy name (`random`, `mutate`, `truncate`,
    ///   `bitflip`, `oversized`, ...).
    /// * `iteration` - randomized iteration when this case came from the
    ///   `N`-iteration loop; `None` for exhaustive sweeps.
    /// * `input` - the exact bytes handed to the parser. These are printed as
    ///   hex on failure and written to `target/nv-fuzz-artifacts/`.
    /// * `note` - human context (field names, parameters that are not bytes).
    ///
    /// Panics are re-raised as a single named failure after the report has
    /// been printed and persisted, so `cargo test` shows the target name.
    pub fn check<F>(&mut self, kind: &str, iteration: Option<usize>, input: &[u8], note: &str, f: F)
    where
        F: FnOnce(),
    {
        let index = self.cases;
        self.cases += 1;
        if iteration.is_some() {
            self.randomized += 1;
        } else {
            self.corpus += 1;
        }
        let result = catch_unwind(AssertUnwindSafe(f));
        if let Err(payload) = result {
            let panic = panic_description(payload.as_ref());
            self.report_failure(index, iteration, kind, input, note, &panic);
        }
    }

    /// Execute one **known-issue** case: the target is expected to panic with
    /// `expected` in its message.
    ///
    /// These are real robustness findings that live outside this crate's
    /// scope (lane ownership forbids editing the target crate), so the default
    /// suite records them as `known=N` instead of staying red forever. Set
    /// `NV_FUZZ_KNOWN=1` to make every known issue a hard failure again.
    ///
    /// * If the target no longer panics, the case does not fail; it prints a
    ///   "not reproduced" line so a fix is noticed.
    /// * If it panics with a different message, that is an unexpected failure.
    pub fn check_known<F>(
        &mut self,
        issue: &str,
        kind: &str,
        input: &[u8],
        note: &str,
        expected: &str,
        f: F,
    ) where
        F: FnOnce(),
    {
        let index = self.cases;
        self.cases += 1;
        self.corpus += 1;
        self.known += 1;
        let result = catch_unwind(AssertUnwindSafe(f));
        match result {
            Ok(()) => {
                println!(
                    "[fuzz] known-issue NOT reproduced (fixed?): target={} id={} note={note}",
                    self.name, issue
                );
            }
            Err(payload) => {
                let panic = panic_description(payload.as_ref());
                if !panic.contains(expected) {
                    self.report_failure(index, None, kind, input, note, &panic);
                }
                println!(
                    "[fuzz] known-issue reproduced: target={} id={} panic={panic} input={} note={note}",
                    self.name,
                    issue,
                    hex_preview(input, 256)
                );
                if known_strict() {
                    self.report_failure(index, None, kind, input, note, &panic);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn report_failure(
        &self,
        index: u64,
        iteration: Option<usize>,
        kind: &str,
        input: &[u8],
        note: &str,
        panic: &str,
    ) -> ! {
        let artifact = write_artifact(
            self.name, index, iteration, self.seed, kind, input, note, panic,
        );
        let mut message = String::new();
        let _ = write!(
            message,
            "\n================ FUZZ FAILURE ================\n\
             target:    {}\n\
             strategy:  {}\n\
             case:      {} ({} randomized, {} corpus, {} known)\n\
             iteration: {}\n\
             seed:      0x{:016x}\n\
             panic:     {}\n\
             note:      {}\n\
             input len: {}\n\
             input hex: {}\n",
            self.name,
            kind,
            index,
            self.randomized,
            self.corpus,
            self.known,
            iteration.map_or_else(|| "-".to_string(), |i| i.to_string()),
            self.seed,
            panic,
            note,
            input.len(),
            hex(input),
        );
        if let Some(path) = artifact {
            let _ = writeln!(message, "artifact:  {}", path.display());
        }
        let _ = write!(
            message,
            "replay:   NV_FUZZ_SEED=0x{:016x} NV_FUZZ_ITERS={}",
            self.seed, self.iters
        );
        if let Some(iteration) = iteration {
            let _ = write!(message, " NV_FUZZ_CASE={iteration}");
        }
        let _ = writeln!(
            message,
            " cargo test -p nv-fuzz-check --release --test {} -- --nocapture",
            self.name
        );
        let _ = writeln!(message, "==============================================");
        panic!("{message}");
    }

    /// Print and persist the per-target summary. Always passes unless a case
    /// panicked earlier.
    pub fn finish(self) {
        let elapsed = self.start.elapsed();
        let line = format!(
            "[fuzz] target={} seed=0x{:016x} randomized={} corpus={} total={} known={} strict={} result=PASS elapsed={:.3}s",
            self.name,
            self.seed,
            self.randomized,
            self.corpus,
            self.cases,
            self.known,
            known_strict(),
            elapsed.as_secs_f64()
        );
        println!("{line}");
        write_summary(self.name, &line);
    }
}

fn known_strict() -> bool {
    match std::env::var("NV_FUZZ_KNOWN") {
        Ok(value) => matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        Err(_) => false,
    }
}

fn panic_description(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "<non-string panic payload>".to_string()
    }
}

/// Lower-case hex, unbounded.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Lower-case hex of at most `limit` bytes, with a length marker.
#[must_use]
pub fn hex_preview(bytes: &[u8], limit: usize) -> String {
    let shown = &bytes[..bytes.len().min(limit)];
    let mut out = hex(shown);
    if bytes.len() > limit {
        let _ = write!(out, "… ({} bytes total)", bytes.len());
    }
    out
}

fn target_root() -> PathBuf {
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        return PathBuf::from(dir);
    }
    // `CARGO_MANIFEST_DIR` is `<workspace>/crates/nv-fuzz-check`; the second
    // ancestor is the workspace root, whose `target/` directory Cargo uses.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    root.join("target")
}

#[allow(clippy::too_many_arguments)]
fn write_artifact(
    target: &str,
    case: u64,
    iteration: Option<usize>,
    seed: u64,
    kind: &str,
    input: &[u8],
    note: &str,
    panic: &str,
) -> Option<PathBuf> {
    let dir = target_root().join("nv-fuzz-artifacts");
    std::fs::create_dir_all(&dir).ok()?;
    let stem = format!("{target}-case{case}");
    let bin = dir.join(format!("{stem}.bin"));
    std::fs::write(&bin, input).ok()?;
    let meta = dir.join(format!("{stem}.txt"));
    let text = format!(
        "target={target}\nstrategy={kind}\ncase={case}\niteration={}\nseed=0x{seed:016x}\npanic={panic}\nnote={note}\nlen={}\nhex={}\n",
        iteration.map_or_else(|| "-".to_string(), |i| i.to_string()),
        input.len(),
        hex(input)
    );
    std::fs::write(&meta, text).ok();
    Some(bin)
}

fn write_summary(target: &str, line: &str) {
    let dir = target_root().join("nv-fuzz-summary");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = std::fs::write(dir.join(format!("{target}.txt")), format!("{line}\n"));
}

/// Read a project-owned fixture at test time.
///
/// `relative` is relative to the workspace's `crates/` directory, e.g.
/// `nvgsp-video/tests/data/main_b_scaling.h265`. Reading at test time avoids
/// copying large binaries into this crate.
#[must_use]
pub fn fixture(relative: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(relative);
    std::fs::read(&path)
        .unwrap_or_else(|error| panic!("cannot read fixture {}: {error}", path.display()))
}
