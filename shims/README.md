# Rust → C ABI build note

This directory is a specification, not a build. It contains the C headers, the
kext/ObjC integration notes, and this build note. No crate was modified and no
`Cargo.toml` was changed (the task forbids it), so nothing here links yet.

## 1. Staticlib profiles

The workspace already sets the only profile property that matters for a kext:

```toml
# Cargo.toml (workspace root)
[profile.release]
lto = true
codegen-units = 1
panic = "abort"
```

`panic = "abort"` is required because `libkmod.a` has no `__cxa_throw`,
`_Unwind_Resume` or personality routine. Two gaps remain:

1. **No crate declares `crate-type = ["staticlib"]`.** Every crate is a plain
   `lib` today. A `staticlib` artefact has to be produced either by adding
   `crate-type` to each crate or, preferably, by a dedicated `nv-ffi` shell
   crate that depends on the pure crates and owns the `extern "C"` wrappers.
   That Cargo change is deliberately out of scope for this lane.
2. **Debug builds still unwind.** `cargo build` (dev profile) uses
   `panic = "unwind"`. Any kext or plug-in build must pass
   `--release` or `-C panic=abort` explicitly.

Recommended per-crate build (once a `staticlib` target exists):

```
cargo rustc -p nvgsp-fw --release --target x86_64-apple-darwin \
    --crate-type staticlib -- -C panic=abort
```

`x86_64-apple-darwin` is the EVM's architecture (`NVVTDecoder/Info.plist` and
`NVMTLDriver/build.sh` both say `x86_64`). The Metal bundle is a `-bundle`
linked by `clang`; a Rust `staticlib` or `cdylib` is linked the same way.

## 2. Symbol visibility and naming

* Every exported function is
  `#[no_mangle] pub extern "C" fn nv_<crate>_<object>_<verb>(...) -> i32;`
  with the prefixes fixed by the headers:
  `nv_gsp_fw_`, `nv_gsp_control_`, `nv_gsp_mem_`, `nv_gsp_va_`, `nv_gsp_fifo_`,
  `nv_gsp_display_`, `nv_gsp_video_`, `nv_mtl_air_`, `nv_mtl_caps_`,
  `nv_accel_`, `nv_display_`, `nv_hda_`, `nv_cpu_`, `nv_net_`, `nv_usb_`.
* The prefix is the collision guard inside the kext namespace. `#[no_mangle]`
  symbols are global in a staticlib; nothing is hidden automatically.
* Because `lto = true` and `codegen-units = 1`, a staticlib is usually one
  object. The linker still drops archive members that nothing references, so
  the C++ shim should call `nv_<crate>_function_count()` once per crate as a
  link smoke test. If an entry point is missing at link time, that call is the
  first failure.
* Do not add `#[export_name]` aliases. One symbol per function keeps the
  header/`nm` diff auditable.
* Handles are `struct nv_*;` forward declarations in the headers and
  `Box<T>`/`*mut T` on the Rust side. Allocate with `Box::into_raw`, free with
  `Box::from_raw`; never return a pointer to a stack value or to a `Vec` element.

## 3. `no_std` status (verified from each `src/lib.rs`, 2026-11-28)

The porting brief and some `PORT-*.md` files describe `mem`, `va` and `fifo` as
`no_std`. They are **not** today. This is the actual state:

| Crate | Attribute | `alloc` | Evidence |
|---|---|---|---|
| `nvgsp-fw` | `#![no_std]` | no | `lib.rs:29`; no `extern crate alloc` |
| `nvgsp-gsp` | `#![no_std]` | **yes** | `lib.rs:21,23` (`extern crate alloc`) |
| `nvgsp-mem` | none (std) | no | `lib.rs:18` starts at `#![forbid(unsafe_code)]` |
| `nvgsp-va` | none (std) | no | uses `Box<[u16]>` and `std::array::from_fn` in `arena.rs:45-67` |
| `nvgsp-fifo` | none (std) | no | `fence.rs` uses `std::error::Error`; `stamp.rs`/`ring.rs` use `Vec` |
| `nvgsp-display` | `#![cfg_attr(not(test), no_std)]` | no | `lib.rs:21` |
| `nvgsp-video` | `#![cfg_attr(not(test), no_std)]` | no | `lib.rs:46` |
| `nvmtl-air` | `#![no_std]` | **yes** | `lib.rs:32,35` |
| `nvmtl-caps` | none (std) | no | `lib.rs:38` |
| `nvaccel` | none (std) | no | `lib.rs:34` (uses `Vec` in `props`/`agdc`) |
| `nvdisplay-native` | `#![cfg_attr(not(test), no_std)]` | no | `lib.rs:27` |

Consequences:

* Linking `nvgsp-mem`, `nvgsp-va`, `nvgsp-fifo`, `nvmtl-caps`, `nvaccel` into a
  kext pulls in `std`. They must gain `#![no_std]` + `alloc` before a kext
  staticlib can exist. Until then their C entry points are only usable from the
  user-space bundle, or the wrapper crate must re-implement the few `std` uses.
* `nvgsp-gsp` and `nvmtl-air` are `no_std` but use `alloc`. In the user-space
  bundle that is free (system malloc via Rust's default allocator). In a kext
  there is no default allocator: a `#[global_allocator]` backed by
  `IOMalloc`/`IOFree` must be supplied by the wrapper, or the allocating
  functions must not be called. The headers expose `_into`-style variants where
  the crate has one (`build_control_into`, `find_linked_module`); the rest
  (`build_control`, `build_rpc_record`, `registry_build` → `Vec`, `Metallib::parse`
  → `Vec<Function>`) allocate inside the crate.

## 4. `unsafe` conflict that blocks an in-crate FFI module

Every crate except `nvgsp-gsp` carries `#![forbid(unsafe_code)]` (or `deny`); `nvgsp-gsp` simply has no such attribute. An FFI wrapper
must dereference caller pointers (`*const`, `*mut`, out-params) and therefore
needs `unsafe`. Putting `#[no_mangle] pub extern "C"` functions inside these
crates would require relaxing that lint, which this lane must not do.

Therefore the wrapper belongs in a separate crate (for example
`crates/nv-ffi`) that:

* depends on the pure crates,
* is the only place with `unsafe`,
* keeps each `extern "C"` body to argument validation plus one call into the
  pure crate,
* is the crate that gets `crate-type = ["staticlib"]`.

`shims/templates/ffi_skeleton.rs` shows the pattern.

## 5. Header consumption

* The headers are C99 and C++17 clean and use only `<stdint.h>`/`<stddef.h>`.
* Include from C++ inside an `extern "C"` block is unnecessary (the headers
  carry their own guards), but harmless.
* ABI structs start with `nv_abi hdr`; set `hdr.size` before the first call.
  The Rust side returns `NV_ERR_ABI` rather than reading past the size.
* `nv_range`/`nv_span` are plain values, never pointers. A parser returns the
  range of the input buffer it was given; the caller keeps that buffer alive.
* Error values are stable negative `nv_status` constants. Map them to
  `IOReturn` in the kext (see `docs/SHIMS.md` §6).

## 6. Determinism and FP

* `nvgsp-fw`, `nvgsp-gsp`, `nvgsp-display`, `nvgsp-video`, `nvgsp-mem`,
  `nvgsp-va`, `nvgsp-fifo` are integer-only.
  That crate is user-space only today; a kext build would need the FP context
  saved around the calls (the project's own ZenSMC already runs in a kext).
* No crate uses threads, time or randomness at the ABI level; every clock,
  sleep and register access is a callback in the header.
