# PORT: `no_std` capability for `nvgsp-mem`, `nvgsp-va`, `nvgsp-fifo`

Status: **verified on 2026-11-28** for crate-level `no_std` compilation with
`alloc`. The kext link itself is **not** verified here (see section 4.2).

- Crates: `crates/nvgsp-mem`, `crates/nvgsp-va`, `crates/nvgsp-fifo`
- Host: Windows 11 Pro x86_64, rustc 1.100.0, cargo 1.100.0, edition 2024
  (workspace `rust-version = "1.85"`).
- Consumers: `nv-ffi` (the only `staticlib`; the crate-type of these three
  crates was deliberately **not** changed).
- Lints: `#![forbid(unsafe_code)]` kept in all three crates.

`docs/SHIMS.md` §2.6/§6 listed these three crates as `std`-only and therefore
unusable from the kext's `staticlib`. This lane makes each crate compile with
`core` + `alloc` only, while `cargo test` with default features stays
behaviour-compatible.

---

## 1. Feature design

Each crate now has:

```toml
[features]
default = ["std"]
std = []
```

and `src/lib.rs` starts with:

```rust
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;
```

- `std` is **on by default**, so `cargo test -p nvgsp-mem -p nvgsp-va -p nvgsp-fifo`
  and every downstream user see exactly the old behaviour.
- With `--no-default-features` the crate is `#![no_std]` and may only use
  `core` and `alloc`. `extern crate alloc` is unconditional: `alloc` is a
  sysroot crate in both modes, and the submodules import `Vec`, `Box`, `Arc`,
  `BTreeMap` and `vec!` from it.
- No `HashMap` appears in these crates. The only map is
  `nvgsp-fifo::mmio::MockMmio`, which uses `alloc::collections::BTreeMap` and
  therefore works unchanged in `no_std` + `alloc`.
- No floating-point formatting appears in these crates. If one were added it
  would pull in `alloc::format!` (or stay in `core::fmt` for `{:?}`/`{}` with
  `Display`); nothing needed to be excluded for it.

### Dependencies on `alloc`

| Crate | `alloc` items | Where |
|---|---|---|
| `nvgsp-mem` | `Vec` | `evict::SavePlan`, `quota::placement_order` |
| `nvgsp-va` | `Box`, `vec!` | `arena::ArenaMap::{page,lpt,owners,used}` |
| `nvgsp-fifo` | `Vec`, `vec!` | `ring`, `tail`, `stamp`, `fence`, `mock`, `mmio` |
| `nvgsp-fifo` | `Arc` (`alloc::sync`) | `clock::VirtualClock`, `mock::MockFenceRing` |

This means a kext `staticlib` that links any of the three must provide a
`#[global_allocator]` in `nv-ffi` (same requirement that `nvgsp-gsp` and
`nvmtl-air` already have). Allocation happens at construction and planning
time (`ArenaMap::new`, `Gpfifo::new`, `StampQueue::new`, `plan_save`,
`placement_order`, `segment_tail`); the scalar predicates (`fence_reached`,
`plan_alloc`, the heap fit walk) do not allocate. The shim must install the
allocator before it creates any handle.

---

## 2. What changed per crate

### 2.1 `crates/nvgsp-mem`

- `Cargo.toml`: added the `std` default feature.
- `src/lib.rs`: `no_std` attribute, `extern crate alloc`, compile-time smoke
  module.
- `src/evict.rs`, `src/quota.rs`: `use alloc::vec::Vec;`.
- No `std::` item was present. Nothing is feature-gated or excluded.

### 2.2 `crates/nvgsp-va`

- `Cargo.toml`: added the `std` default feature.
- `src/lib.rs`: `no_std` attribute, `extern crate alloc`, compile-time smoke
  module.
- `src/arena.rs`: `use alloc::boxed::Box; use alloc::vec;`; the only std path,
  `std::array::from_fn`, became `core::array::from_fn`.
- No `std::error::Error` impl exists in this crate. Nothing is feature-gated
  or excluded.

### 2.3 `crates/nvgsp-fifo`

- `Cargo.toml`: added the `std` default feature (the crate already had
  `[lints.rust] unsafe_code = "forbid"`).
- `src/lib.rs`: `no_std` attribute, `extern crate alloc`, compile-time smoke
  module.
- `src/clock.rs`, `src/mock.rs`: `std::sync::Arc` -> `alloc::sync::Arc`;
  `std::sync::atomic` -> `core::sync::atomic`.
- `src/mmio.rs`: `std::collections::BTreeMap` -> `alloc::collections::BTreeMap`;
  added `use alloc::vec::Vec;` for `MockMmio::write_log` and `use alloc::vec;`
  in the test module (test-only `vec!` macro).
- `src/ring.rs`, `src/tail.rs`, `src/stamp.rs`, `src/fence.rs`: `Vec`/`vec!`
  from `alloc`.
- Five `std::error::Error` impls are the only remaining `std` items and are
  gated with `#[cfg(feature = "std")]`:
  `exec::SegmentError`, `ring::RingError`, `stamp::StampQueueFull`,
  `fence::WaitError`, `fence::SubmitError`.
  `Display` impls stay unconditional because `core::fmt` provides them.

### 2.4 Modules that cannot be `no_std`

None. Every module of all three crates compiles under
`--no-default-features`. The only items excluded are the five
`std::error::Error` impls above (feature gate: `std`), because the project
keeps the old trait surface under the default feature instead of switching to
`core::error::Error`. There is no feature-gated module and no floating-point
formatting path to exclude.

---

## 3. No-`std` smoke checks

Each crate contains a `#[cfg(not(feature = "std"))] mod nostd_smoke`. It is
compiled only in the `no_std` build, is never executed, and deliberately
touches the kext-facing surface (heap/quota planning, arena + backend trait,
ring/fence/stamp/mock types). Type-checking those bodies against `core` +
`alloc` is the compile-time assertion.

There is also a runtime check, within the limits of the host: the existing
unit and integration tests can run against a library built with
`--no-default-features`. The test harness itself always links `std` (that is
how `#[test]` works on this host), but the library under test is compiled with
`#![no_std]`, so every test exercises the `no_std` code path. All 156 tests
pass in that mode as well (see 4.1). This is not a kext link — see 4.2 — but it
is stronger than a check-only proof.

The `nostd_smoke` module is still kept separate from `#[cfg(test)]` so that a
plain `cargo build --no-default-features` (no test harness at all) type-checks
the same surface.

---

## 4. CI-style verification

Run from the workspace root (`D:\macos-all-drivers-rust`):

```text
cargo check -p nvgsp-mem  --no-default-features
cargo check -p nvgsp-va   --no-default-features
cargo check -p nvgsp-fifo --no-default-features

cargo build -p nvgsp-mem -p nvgsp-va -p nvgsp-fifo --no-default-features

cargo test  -p nvgsp-mem -p nvgsp-va -p nvgsp-fifo

# same suite, library built as no_std; the test harness itself still links std
cargo test  -p nvgsp-mem -p nvgsp-va -p nvgsp-fifo --no-default-features
```

`cargo check` is enough to type-check the `no_std` configuration;
`cargo build` additionally proves the rlib artifacts are produced. Both were
run on 2026-11-28: exit 0, no warnings from these crates (the only warnings are
the pre-existing root-workspace "unused workspace dependency" notices for
`bitflags`, `thiserror`, `tracing`, `zerocopy`).

Feature activation was confirmed directly:

```text
cargo rustc -p nvgsp-fifo --no-default-features -- --print cfg   # no feature="std"
cargo rustc -p nvgsp-fifo                     -- --print cfg     # feature="std"
```

So the `no_std` attribute is really active in the first command; the check is
not silently running the `std` configuration. The same three checks also pass
with `RUSTFLAGS='-D warnings'` (PowerShell:
`$env:RUSTFLAGS='-D warnings'`), with no rustc warnings from these crates.

### 4.1 Test counts

| Crate | Before H1 | Now | Command |
|---|---:|---:|---|
| `nvgsp-mem` | 40 | 42 | `cargo test -p nvgsp-mem` |
| `nvgsp-va` | 16 | 21 | `cargo test -p nvgsp-va` |
| `nvgsp-fifo` | 100 | 138 | `cargo test -p nvgsp-fifo` |
| **total** | **156** | **201** | `cargo test -p nvgsp-mem -p nvgsp-va -p nvgsp-fifo` |

The "now" column is the 2026-11-28 evening re-measurement, after the H1
hardening pass added 8 tests (5 `nvgsp-va` unit tests for the checked arena
paths, 2 `nvgsp-mem` tests for `VramRange::end` and the owner-less victim, 1
`nvgsp-fifo` table test for the carried stamp) and the owning lanes added the
rest. All 201 pass with default features, 0 failed, 0 ignored, and the same 201
pass with `--no-default-features`, i.e. against the `#![no_std]` build of the
library. The added smoke modules add 0 tests by design; they are compile-time
checks, not runtime tests.

### 4.2 Honest limitations of this check

1. **Host target still ships `std`.** `cargo check --no-default-features` runs
   for the host triple (`x86_64-pc-windows-msvc` here), which has `std` in the
   sysroot. The `#![no_std]` attribute removes the `std` extern prelude, so any
   ungated `std::` path fails to resolve; that is a real crate-level proof, but
   it is not a build for the kext's target.
2. **No `x86_64-apple-darwin`-without-`std` build was performed.** That needs an
   Apple SDK/target, and for a true no-`std` sysroot
   `-Z build-std=core,alloc,compiler_builtins` or a custom target JSON. This
   Windows host cannot do that, so kext triple linkage, symbol visibility and
   `libkmod` interaction remain unverified (owned by `nv-ffi`).
3. **The test harness is not `no_std`.** `#[test]` and the `tests/*.rs`
   binaries always link `std` on this host; only the library under test is
   built with `--no-default-features`. So the runtime pass proves the library's
   `no_std` code path, not that a kext-shaped, `std`-free final link works.
4. **Allocator and panic policy are not proven here.** The crates use `alloc`,
   so the final staticlib needs a `#[global_allocator]`; the workspace release
   profile already sets `panic = "abort"`, and the kext build must also pass
   `-C panic=abort`. Neither is inside these three crates.
5. **No `crate-type` change.** Per the lane constraint, these crates stay
   `rlib`-only; `nv-ffi` owns the single `staticlib`.

---

## 5. Remaining `std` dependencies per crate

| Crate | `no_std`-incompatible items left | Excluded by |
|---|---|---|
| `nvgsp-mem` | none | — |
| `nvgsp-va` | none | — |
| `nvgsp-fifo` | `std::error::Error` for `SegmentError`, `RingError`, `StampQueueFull`, `WaitError`, `SubmitError` | `#[cfg(feature = "std")]` on each impl |

With `--no-default-features` the crates therefore link only `core` + `alloc`
plus the Rust compiler-builtins that `alloc` needs. Everything else the shim
observes (`Vec`, `Box`, `Arc`, `BTreeMap`) is `alloc`, not `std`.

If a future consumer needs `Error` in a `no_std` build, the replacement is
`impl core::error::Error for ...` (stable since Rust 1.81, and the workspace
MSRV is 1.85). It was not done here to keep the default-feature surface
identical and avoid changing trait-object behaviour for existing users.
