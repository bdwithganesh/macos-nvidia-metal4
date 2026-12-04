# Hardening policy

Status: **enforced by `scripts/ci.ps1` / `scripts/ci.sh`**. This document is the
policy.
The two dev-only tools (`nv-fuzz-check`, `xtask`) are the only crates exempt
from the formatting gate; no shipping crate is exempt from any gate.

The target is not "zero warnings in a dirty tree". It is: **new code cannot add
a panic path, an unchecked truncation, an unbounded wait/allocation, or a new
clippy diagnostic**. Existing debt is frozen in
`scripts/audit-allowlist.txt` and `scripts/clippy-baseline.txt` and must be
burned down by the lane that owns the crate.

## 1. Panics are not an error strategy

Library code must return an error. The following are forbidden in
`crates/*/src/**` outside tests, including in `no_std` crates:

- `.unwrap()`, `.expect(...)`, `panic!(...)`, `todo!(...)`, `unimplemented!(...)`
- `unreachable!()` unless the enclosing match is exhaustive and the arm is
  genuinely impossible (still a panic; review it)
- direct slice/index access without a preceding, local bounds proof
- arithmetic that can overflow or divide by zero (see Â§2)
- `assert!`/`debug_assert!` on values derived from hardware, firmware, a
  user-space client, or a file

Why: the kext staticlib is built with `panic = "abort"`. A panic in a kext is a
kernel abort, not a recoverable error. In user space the same code is a crashed
process at best and a silently skipped cleanup at worst.

Allowed exceptions, all explicit:

| Context | Rule |
|---|---|
| `crates/*/tests/**`, `#[cfg(test)]`, `src/**/tests.rs` | Tests may unwrap/expect; they are excluded by the scanner. |
| `nv-fuzz-check` | Dev-only robustness harness. `panic!` is how it reports a bad fixture or a counterexample; it is excluded from the panic audit and from clippy warnings, but compile errors still fail. |
| `xtask` | Build/report helper, not linked into a driver. Not scanned. |
| A documented invariant | Only with an allowlist entry that names the invariant, the owner lane, and the change that will remove it. "It cannot happen" is not a justification by itself. |

`expect("...")` is not better than `unwrap()`: both abort. Prefer
`Option`/`Result` and an error that the caller can map to `NV_ERR_*` /
`OSStatus`.

### FFI boundary

- Every `extern "C"` function validates null and length arguments before any
  dereference. A non-null pointer with a bad length is not a licence to index.
- `unsafe` blocks carry a `// SAFETY:` comment naming the caller contract.
- No unwinding across the C ABI. Release/staticlib profiles use
  `panic = "abort"`; do not catch-and-ignore at the boundary.
- No `std::process::exit` in a library. `clippy.toml` disallows it;
  `-W clippy::disallowed_methods` is enabled by the ratchet.
- A function that dereferences a raw pointer is `unsafe` (or delegates
  immediately to an internal safe helper with a checked slice). Clippy's
  deny-by-default `not_unsafe_ptr_arg_deref` is part of the baseline only
  because the older exports predate this rule; new exports must be `unsafe`.

## 2. Checked arithmetic and casts

`[profile.release] overflow-checks = true` (and the same in
`release-kext`/`release-user`). Silent wrap in address, page, size or register
math programs the hardware with a wrong value; aborting is strictly better than
continuing. Cost: each non-provably-safe integer add/sub/mul keeps a branch and
loses some vectorisation. The port has not benchmarked that cost; it is
expected to be small relative to MMIO/firmware waits, and correctness wins.
Revisit only with a benchmark that shows a regression and a proof that the
specific operation cannot overflow.

Rules:

- Use `checked_*`, `saturating_*`, or `wrapping_*` **explicitly**. Do not rely
  on debug-only checks or on release wrap.
- Division/modulo by a value derived from hardware or input is checked or
  proven non-zero.
- `as` casts that can truncate or change signedness are `try_from` +
  error, or are justified at the call site. `usize`/`u64` â†’ `u32` in a length
  field is a truncation bug, not a style issue.
- The audit reports integer `as` casts by target width. It is syntactic, not
  type-aware: `250` casts to `u8/u16/i8/i16`, `1189` to `u32/i32`, `858` to
  `usize/isize`, `411` to 64/128-bit.
  Clippy's type-aware `cast_possible_truncation` found 815 in the library
  targets that completed; that is a lower bound, not the full tree. These are
  report-only today; a `clippy::cast_possible_truncation` ratchet is the next
  step.

## 3. Bounded waits, queues and allocation

- Every hardware wait has a deadline and a bounded poll count. A `loop` around
  an MMIO/GSP/fence status bit without a timeout is a bug. Return `Timeout` /
  `NV_ERR_TIMEOUT`, do not spin forever.
- Queues have a fixed capacity or an explicit maximum. A full queue returns
  `NoResources`/`WouldBlock`; it never grows without bound from device events.
- No allocation in interrupt, fence, hotplug, or per-frame paths. Allocation is
  allowed at init, or on a documented slow path with a capacity cap.
- `Vec::with_capacity(x)` / `vec![0; x]` where `x` comes from a length field is
  forbidden unless `x` is clamped to a `MAX_*` constant first. Prefer fixed
  arrays in `no_std` crates.
- Error paths must not allocate either; a failed allocation during recovery
  turns a recoverable fault into an abort.

## 4. Error taxonomy

Each crate exposes one error enum (or a small set) with stable categories:

| Category | Meaning | FFI mapping |
|---|---|---|
| `InvalidArgument` / `BadArgument` | caller supplied a null pointer, bad length, or out-of-range value | `NV_ERR_BAD_ARGUMENT` |
| `Truncated` / `UnexpectedEnd` | input ended before a fixed field | `NV_ERR_TRUNCATED` |
| `BadMagic` / `BadVersion` | firmware/blob/ABI is not the expected format | `NV_ERR_ABI` / `NV_ERR_UNSUPPORTED` |
| `Timeout` | bounded wait expired | `NV_ERR_TIMEOUT` |
| `NoResources` / `WouldBlock` | queue/credit/VRAM exhausted | `NV_ERR_NO_MEMORY` / `NV_ERR_FULL` |
| `Hardware` / `Mmio` | device reported an error | `NV_ERR_HW` |
| `Unsupported` | feature not implemented for this GPU/firmware | `NV_ERR_UNSUPPORTED` |

Rules: no `String` errors across FFI; no panics in `Display`/`Debug`; no
allocation to format an error on the hot path; map at the boundary, do not leak
Rust error types into C. `thiserror` is fine in `std` crates; `no_std` crates
use a hand-written enum and `core::fmt`.

## 5. Fuzz coverage expectation

- Every parser, decoder, and command builder has a malformed-input harness in
  `crates/nv-fuzz-check`. A new parser is not complete without one.
- The harness is deterministic for a given seed and fails on panic, abort, OOM,
  or timeout. It reports the seed, iteration, artifact path, and replay command;
  a failure is a **bug in the parser**, not a flaky test.
- CI runs the harness as part of `cargo test --workspace`. Do not mark a fuzz
  failure `#[ignore]` to get green; fix the parser or file a linked backlog item.
- Corpus/artifact files are build output (`target/nv-fuzz-artifacts`), not
  source.

## 6. Profiles, symbols and stripping

| Profile | Panic | Overflow | Debug | Strip | Use |
|---|---|---|---|---|---|
| `dev` (default) | unwind | on (default) | 2 | none | local tests/debug |
| `release` | abort | on | 1 (line tables) | none | kext staticlib; symbolication |
| `release-kext` | abort | on | 1 | none | explicit kext build |
| `release-user` | abort | on | 0 | symbols | packaged user-space dylib/exe |

Decisions and costs:

- **`panic = "abort"` for staticlibs.** Unwinding across the C ABI is undefined
  behaviour; the kext should abort, not unwind into IOKit. A debug staticlib
  must be built with `-C panic=abort` explicitly (Cargo's dev profile unwinds).
  `cargo test --release` with `panic = "abort"` cannot support
  `#[should_panic]`; tests run in the dev profile.
- **`overflow-checks = true`.** See Â§2.
- **`debug = 1` on `release`/`release-kext`.** Line tables let a field abort be
  symbolicated; full debug info is not needed. Cost: larger staticlib and
  longer link; acceptable for a driver that must be diagnosable.
- **`strip = "symbols"` only on `release-user`.** A staticlib stripped of
  symbols can fail to link into the kext or lose the symbol needed to attribute
  a crash; kext profiles therefore keep symbols. User-space packaging may strip
  because the exported ABI is the dynamic symbol table. If a user-space crash
  needs a dSYM, build `release` first; a stripped artifact cannot produce one.
- `lto = true`, `codegen-units = 1` are retained for the release profiles. They
  increase build time and can make incremental profiling slower; they also make
  cross-crate inlining possible, which is why `debug = 1` matters more than
  `debug = 2`.

## 7. What CI enforces

Both entry points run the same gates and keep going after a failure:

| Step | Command (PowerShell / bash) | Fails on |
|---|---|---|
| fmt | `scripts/fmt-check.ps1` / `.sh` (`cargo fmt -p <crate> -- --check`) | any unformatted shipping crate |
| clippy | `scripts/clippy-ratchet.ps1` / `ci.sh` | a new diagnostic vs `clippy-baseline.txt`; `-Strict` runs `-D warnings` |
| tests | `cargo test --workspace` | any test/fuzz failure |
| no_std | `cargo check -p nvgsp-{mem,va,fifo} --no-default-features --lib` | a `std` leak into the `no_std` build |
| panic audit | `scripts/audit-symbols.ps1` / `.sh` | a production unwrap/expect/panic/todo/unimplemented not in `audit-allowlist.txt` |

`scripts/fmt-check` exists because rustfmt's `ignore` key is unstable and is
ignored by the pinned stable toolchain. It checks every crate individually and
skips only `scripts/fmt-skip.txt` (currently `nv-fuzz-check`, `xtask`).

Clippy is a **ratchet, not `-D warnings`**, because the tree still has 86
diagnostics / 53 keys (snapshot). `ci.ps1 -StrictClippy` (or
`ci.sh --strict-clippy`) is the literal `-D warnings` gate and is the target;
run it when the baseline is empty. Do not add `#[allow]` or `-A` flags to make
the ratchet pass. Do not regenerate the baseline without reviewing every
changed key.

The panic audit allowlist has the same rule. Line shifts produce a stale entry
plus a new entry; update the allowlist in the same commit that moves the code.
New entries need the owning lane and a documented invariant. The audit is
line-based by design: a moved panic still gets reviewed, and a genuinely new
`unwrap` in the same file cannot hide behind an old one.

## 8. Adding a crate / parser checklist

1. `cargo fmt -p <crate>` and add the crate to the workspace (it is picked up by
   the `crates/*` glob; no CI edit needed).
2. No panic constructs in `src/`; errors are per Â§4.
3. Bounded waits/queues and no untrusted-length allocation (Â§3).
4. `cargo check -p <crate> --no-default-features --lib` if it is `no_std`.
5. Add a malformed-input harness under `nv-fuzz-check/tests/` and a seed/artifact
   replay path.
6. Run `scripts/audit-symbols.ps1 -Stats`; if the crate adds a legitimate
   allowlist entry, document it in the PR and in the allowlist header.
7. Run `scripts/ci.ps1 -Stats` and `scripts/ci.sh --stats` before hand-off.

## 9. Deferred (explicitly not enforced yet)

- `clippy::unwrap_used` / `expect_used` / `panic` as crate-level restriction
  lints. They need per-crate opt-in (`[lints]` in each Cargo.toml), which this
  lane does not own; the symbol audit is the interim gate.
- `clippy::cast_possible_truncation` / `arithmetic_side_effects` as mandatory
  denies. The cast report is the measurement step.
- Miri/ASan on the FFI crates (needs a macOS runner and a C harness).
- Coverage thresholds. `xtask coverage` reports the table; it does not fail.
- A per-OS clippy baseline. The current baseline was generated on Windows;
  macOS-specific `cfg` warnings may add keys. Run clippy on one OS until the
  backlog is empty, or add `clippy-baseline-macos.txt` when macOS CI is wired.


