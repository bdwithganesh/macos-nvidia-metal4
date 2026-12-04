# Malformed-input fuzzing (`nv-fuzz-check`)

`crates/nv-fuzz-check` is a std-only, dependency-free test crate that proves
one property for every pure parser and builder in the workspace:

> arbitrary input either returns a typed value/error or is rejected; it never
> panics, aborts, or reads out of bounds.

It complements the per-crate unit/golden tests: those check *semantics*, this
crate checks *totality* on malformed and adversarial inputs, with reproducible
seeds. It does not claim anything about hardware paths (see
[Not covered](#not-covered)).

## How to run

```powershell
cargo test -p nv-fuzz-check --release
```

The run prints one line per target when `-- --nocapture` is used:

```text
[fuzz] target=nvgsp_fw seed=0xd1b54a32d192ed03 randomized=10000 corpus=25871 total=35871 known=0 strict=false result=PASS elapsed=0.011s
```

The same lines are written to `target/nv-fuzz-summary/<target>.txt`, so a
plain `cargo test` (which captures stdout) still leaves evidence.

Measured on the project's Windows host with `rustc 1.100.0`:

| Phase | Time |
|---|---|
| warm `cargo test -p nv-fuzz-check --release` | **~9 s** |
| including a cold build of the workspace deps | ~16 s |
| default randomized iterations | **100,000** (10 targets x 10,000) |
| corpus cases (truncation/bit-flip/structured) | **333,447** |
| known-issue regressions | **9 (all fixed 2026-11-28; pinned by `tests/known_issues.rs`)** |
| total target invocations | **433,456** |

The acceptance budget is < 2 minutes; the slowest target is `nvgsp_video`
(~8 s, because it walks every prefix/bit flip of a 6 KiB HEVC stream).

> The workspace `release` profile sets `panic = "abort"` for the kext, but
> Cargo always builds **test** binaries with unwinding (the `panic` setting is
> ignored for the test profile), so `catch_unwind` is effective here. This is
> why the harness must be run through `cargo test`, not as a `[[bin]]` built
> with the release profile.

## Seeds, iteration count, replay

| Variable | Default | Meaning |
|---|---|---|
| `NV_FUZZ_SEED` | `0xD1B54A32D192ED03` | master seed; decimal or `0x`-prefixed |
| `NV_FUZZ_ITERS` | `10000` | randomized iterations per target |
| `NV_FUZZ_CASE` | unset | run only this randomized iteration (fast replay) |
| `NV_FUZZ_KNOWN` | unset | `1`/`true`/`yes`/`on` turns known issues into hard failures |

Each randomized iteration gets an independent `xorshift64*` stream derived
from `splitmix64(seed ^ iteration * 0x9E3779B97F4A7C15)`. This is why
`NV_FUZZ_CASE=n` can jump straight to iteration `n` without replaying the
first `n-1` iterations.

A failure prints the target, strategy, case index, iteration, seed, panic
message, note, the **exact input bytes as hex**, and a replay command:

```text
================ FUZZ FAILURE ================
target:    nvgsp_fifo
strategy:  random
case:      57 (3 randomized, 55 corpus, 0 known)
iteration: 2
seed:      0xd1b54a32d192ed03
panic:     attempt to add with overflow
note:      ring identity state machine
input len: 32
input hex: 3afb24b7...
artifact:  target/nv-fuzz-artifacts/nvgsp_fifo-case57.bin
replay:   NV_FUZZ_SEED=0xd1b54a32d192ed03 NV_FUZZ_ITERS=10000 NV_FUZZ_CASE=2 cargo test -p nv-fuzz-check --release --test nvgsp_fifo -- --nocapture
==============================================
```

The bytes are also written to `target/nv-fuzz-artifacts/<target>-case<N>.bin`
with a `.txt` sidecar holding the same metadata, so the failing input can be
replayed byte-for-byte without the generator.

Determinism notes:

* The randomized corpus is deterministic for a given `(seed, iters)`.
* The truncation/bit-flip corpus is deterministic and independent of the seed.
* Structures whose inputs are function arguments rather than bytes (ring state,
  `Call`, mode request) serialize a canonical parameter block into the reported
  input, so the hex identifies the case even though the API itself is not a
  byte parser.

## Targets

All targets are path dev-dependencies; nothing is copied. Fixtures are read at
test time from the owning crate's `tests/` directory (or compiled in through
`#[path]` for `nvgsp-fw`'s fixture builders).

| Test binary | Crate | Public entry points exercised | Corpus / fixture anchor | Randomized | Corpus cases | Total |
|---|---|---|---|---|---:|---:|---:|
| `nvgsp_fw` | `nvgsp-fw` | `parse_package`, `parse_booter_load`, `parse_fwsec_v3`, `parse_vbios_fwsec`, `parse_gmc_init_response`, `parse_gmc_mmu_notice615`, all `decode`/`encode` pairs, `WprMeta::from_bytes`, `GspArgumentsCached::from_bytes`, `build_ad103_wpr_meta`, `radix_layout`, `plan_ad103_fb_layout`, `build_gmc_init`, `encode_registry`, `SequencerProgram::{decode,validate}`, `encode_message`, `init_queue_reset_state` | `tests/support/fixtures.rs` (boot loader + FWSEC builders, compiled in), full valid v2 package from `PackageHeader`/`PackageEntry` encoders, valid GMC response | 10,000 | 25,871 | 35,871 |
| `nvgsp_gsp` | `nvgsp-gsp` | `build_control`, `decode_control_reply[_exact]`, `encode_control_reply`, `MsgqV2Header::{production,parse,write_into}`, `plan_enqueue`, `write_record`, `build_rpc_record`, `parse_element`, `build_registry`, `encode_nvkv`, `parse_registry_number`, `AllocHeader615`, `FreeParams615`, `diagnostic_request_615`, command decoders, `DpAuxParams::parse` | builder output (`build_control`, `encode_control_reply`, `build_rpc_record`, production msgq header) | 10,000 | 37,811 | 47,811 |
| `nvmtl_air` | `nvmtl-air` | `Metallib::parse` (+ every `Function` accessor), `is_bitcode`, `unwrap_bitcode`, `is_cacheable_metallib`, `is_cacheable_air`, `is_function_bitcode`, `find_linked_module` | `tests/data/gfx.metallib` (16 KiB, read at runtime) | 10,000 | 146,278 | 156,278 |
| `nvgsp_video` | `nvgsp-video` | `next_nal`, `unescape_into`, `unescape_len`, H.264/HEVC `parse_sps`, `parse_pps`, `parse_slice`, `dpb_frames`, `pps_tiles`, `scaling_default`, `diag_scan`, `write_scaling`, `write_tiles` | `tests/data/main_b_scaling.h265` (6 KiB, full) and the first four NAL units of `tests/data/base_ip.h264` | 10,000 | 73,883 | 83,883 |
| `nvgsp_display` | `nvgsp-display` | `edid::parse`, `parse_dtd`, `parse_standard_timing`, `established_timings`, `vic_timing`, `find_detailed`; DPCD/AUX decode; `mode::validate`, `vpll`, `min_h_blank`, `window_surface_valid`; gamma and cursor validators | synthetic 128-byte EDID built in the test (header, version, one DTD, valid checksum); derived cases keep checksums valid | 10,000 | 1,153 | 11,153 |
| `nvgsp_fifo` | `nvgsp-fifo` | `Ring::{new,plan_host_submit,build_host_batch,commit_host_submit,plan_segments,build_segment_batch,commit_segments}`, `GpEntry`, `Segment::validate`, `segment_tail`, `SemRelease`, `GpuStamp`, `Gpfifo`, `stamp_offset`, `stamp_va_in_region` | parameter block serialized into the reported bytes | 10,000 | 227 | 10,227 |
| `nvgsp_userclient` | `nvgsp-userclient` | `lookup_selector`, `Entry` predicates, `validate_arguments`, `ClientState::evaluate`, `classify`/`map` memory types, `package::parse`/`stage` | every selector x 0..=16 scalars x both privilege levels; package header/entry corpus | 10,000 | 7,463 | 17,463 |
| `nvprobe` | `nvprobe` | `walk_capabilities`, `find_capability`, `walk_chain`, MSI/MSI-X decoders | synthetic config-space linked lists and ROM chains built with `build_image` | 10,000 | 39,170 | 49,170 |
| `known_issues` | (all) | regression tests for the nine overflow panics found by this lane; all are fixed, so the file asserts bounded values instead of expecting panics | serialized argument blocks | 0 | 9 | 9 |

The per-target corpus is composed of:

1. **Random bytes** - uniform and length-skewed, including empty input.
2. **Mutations of a valid fixture** - 1..8 edits per case: bit flip, insert,
   delete, truncate, `0xFF` flood, oversized little-endian length word, zeroed
   byte. Mutations are capped at 1 MiB.
3. **Every truncation prefix** of each declared valid fixture (including the
   empty prefix).
4. **Single-bit sweeps** over every bit of each declared valid fixture.
5. **Oversized counts/lengths** - structured, target-specific inputs:
   package/registry entry counts and offsets, `u32::MAX` lengths, universal
   metallib arch counts and self-referential slices, RBSP capacity boundaries,
   DPCD rate/lane extremes, GPFIFO segment counts/capacities, selector and
   scalar-count extremes, capability-list loops and 48-entry limit, TLV lengths,
   60-dword USB4 payloads, route bits above 54, etc.

## Findings

No byte-driven parser panic was found. The default 100,000 randomized
iterations, the 333,447 corpus cases, and an additional exploratory run
(460,000 randomized iterations with `NV_FUZZ_ITERS=30000`/`50000`) all passed.

Nine **arithmetic-overflow panics** were confirmed in structured builders when
called with out-of-contract arguments. The workspace release profile sets
`overflow-checks = true` deliberately (`docs/HARDENING.md`), so these abort the
driver instead of wrapping; the C++ originals wrap silently. They are
registered in `tests/known_issues.rs` and reproduce with `NV_FUZZ_KNOWN=1`.

| # | Id | Panic site | Call / input (hex) | Panic |
|---|---|---|---|---|
| 4 | `display-ctxdma-words-end-bias-overflow` | `crates/nvgsp-display/src/ramht.rs:70` | `ctxdma_words(0xffffffffffffffff, 1)`: `ffffffffffffffff0100000000000000` | add overflow |
| 5 | `fifo-build-host-batch-pb-va-overflow` | `crates/nvgsp-fifo/src/ring.rs:297` | SharedGr ring `pb_va=0xffffffffffffffff`, commit 256, then `build_host_batch(0,0)`: `0000000000100000ffffffffffffffff000000000000000000010000` | add overflow |
| 6 | `fifo-commit-segments-count-overflow` | `crates/nvgsp-fifo/src/ring.rs:433` | `commit_segments(0xffffffff, true)`: `ffffffff01000000` | add overflow |

Reachability assessment (honest reading):

* **#1 is reachable from a zero-sized caller buffer.** An RX descriptor builder
  should return a typed error for `buffer_bytes == 0`, not underflow. This is
  the one finding with a plausible call path.
* #2, #3, #6 and #9 take loop indices, frame lengths, segment counts or credit
  allocations that are bounded by the driver callers. They are defensive
  hardening gaps, not observed attacker paths.
* #4 and #5 take driver-owned VRAM addresses/VAs; #7 and #8 take 6/5/2-bit
  register fields. The unrestricted `u32`/`u64` domains are wider than the
  hardware contract.

The findings are outside this lane's write scope (only `crates/nv-fuzz-check/**`
and this file are owned), so they are tracked rather than fixed here. To make
CI strict about them:

```powershell
$env:NV_FUZZ_KNOWN = '1'
cargo test -p nv-fuzz-check --release --test known_issues
```

`known_issues` also prints "not reproduced (fixed?)" if a crate starts
returning an error instead, so a fix does not get silently lost.

## Known-issue policy

`TargetRun::check_known` is the only place a panic does not fail the suite.
It still catches the panic, verifies the expected message, prints the exact
bytes, and counts it in `known=`. `NV_FUZZ_KNOWN=1` makes it a hard failure.
Everything else goes through `TargetRun::check`, which converts any panic into
a named failure with seed, iteration, case index, hex input, artifact path and
replay command. There is no global "ignore panics" switch.

## Not covered

Hardware and stateful paths are explicitly out of scope; they cannot be
validated from a Windows host test binary:

* MMIO/BAR reads and writes, PCI config-space access, DMA allocation/mapping,
  IOKit objects, interrupts and workloops.
* GPU/GSP boot, firmware execution, `SequencerIo::execute` (needs a live BAR),
  fence/tail waits that sleep or spin on hardware, and all timeout recovery.
* NVDEC/NVENC hardware decode/encode; only the bitstream parsers are covered.
* Real EDID/DPCD/AUX transactions; only the pure parsers/validators are covered.
* USB4 NHI/router hardware, xHCI register access, WCN7850/RTL8126 hardware and
  firmware loading.
* The kext staticlib, any `unsafe`/FFI boundary, concurrency/races, and
  memory-exhaustion behavior (input sizes are capped).
* Semantic correctness/golden vectors: those are covered by each crate's own
  unit and oracle tests, not here.
* Sanitizers/Miri: the target crates use no `unsafe`, so the failure mode under
  test is the Rust panic, which `catch_unwind` observes directly.

## Adding a target

1. Add the crate under `[dev-dependencies]` in `crates/nv-fuzz-check/Cargo.toml`.
2. Create `tests/<crate>.rs` with one `#[test]` that:
   * asserts the chosen fixture is accepted before fuzzing it,
   * sweeps every truncation prefix and every single-bit flip through a
     `hammer` function,
   * loops `fz::Config::from_env().iterations()` building random/mutated/
     oversized cases from `fz::case_rng(config.seed, iteration)`,
   * calls `fz::TargetRun::check` for each case and `run.finish()` at the end.
3. Keep the `hammer` function total: it may only ignore errors and must not
   `unwrap` input-dependent values.
4. Add the target to the table above.

## Update 2026-11-28 - all nine findings fixed

The coordinator fixed every site named below (saturating, 128-bit intermediate or clamped arithmetic; no silent wrap): rtl8126 rx_opts1/ring_end, wcn7850 credits_needed, display ctxdma_words, fifo build_host_batch/commit_segments, usb4 dp_bandwidth/usb3_bw_to_mbps/usb3_consumed. `cargo test -p nv-fuzz-check --release` is green (10 targets, 0 panics) and `tests/known_issues.rs` now asserts the bounded results instead of expecting panics.
