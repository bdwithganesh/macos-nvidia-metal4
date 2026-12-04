# Kext shim status

## Verified 2026-11-28 (compile-only)

- `NVShimSmoke.cpp` (IOService subclass, 60 lines) + `crates/nv-ffi-kext`
  (`#![no_std]`, no alloc, 3 exports from `nvgsp-fw`) + MacKernelSDK/libkmod
  → `NVShimSmoke.kext`:
  - `Mach header: MH_MAGIC_64 X86_64 KEXTBUNDLE 7 1080 NOUNDEFS DYLDLINK TWOLEVEL`
  - `Info.plist: OK`
  - `nm -gU` shows `_nv_gsp_fw_abi_info`, `_nv_gsp_fw_function_count`,
    `_nv_gsp_fw_kext_package_check`
- Command: `sh shims/kext/build-macos.sh` (guest: `~/macos-all-drivers-rust`).

Not done before H6: signing, AuxKC install, load, unload, recovery test. The
personality matches `IONameMatch = nv-shim-smoke-never-present`, so even a
manual load cannot bind to real hardware.

## Verified 2026-11-29 (installed and loaded on the GPU-less VM)

`NVShimSmoke.kext` was ad-hoc signed, installed to
`/Library/Extensions/NVShimSmoke.kext`, added to the AuxKC and loaded:

- AuxKC `88668E2C-5B28-74A6-BC31-FD685DBCE5AF` (contains this kext and the
  pre-existing `NVAcceleratorDisplay1`); kext UUID
  `9B61B73A-3FF7-3A79-A21B-9D5B0FB77394`.
- `sudo kmutil load -p /Library/Extensions/NVShimSmoke.kext` → rc 0;
  `kextstat` shows `org.local.OpenNVDA.NVShimSmoke (0.0.1)` (PID 129), next to
  the auto-loaded `NVAcceleratorDisplay1` (PID 124).
- `ioreg -rc NVShimSmoke` is empty and there is no `NVShimSmoke: rust abi` log
  line: `start()` did not run because the personality does not match.
- On a cold boot the kext is not auto-loaded (no matching personality); an
  explicit `kmutil load -p` succeeds. That is the honest no-hardware outcome.

Source fixes required to make the bundle loadable (all in this tree):

- `Info.plist`: added `CFBundleExecutable = NVShimSmoke` (without it macOS
  treats the bundle as codeless and refuses a dynamic executable load).
- `NVShimSmoke.cpp`: added `KMOD_EXPLICIT_DECL` / `_kmod_info`, `_start`,
  `_stop`, `_realmain`, `_antimain`, `_kext_apple_cc`.
- `nv-ffi-kext`: no-op `rust_eh_personality` / `_Unwind_Resume` definitions for
  the staticlib references that remain even with `panic = "abort"`.

Install and rollback steps are performed manually on a test machine.


## Loading (requires explicit authorization)

1. Sign the bundle (Developer ID / ad-hoc for a lab machine).
2. `sudo kmutil load -p <bundle>` or install via `/Library/Extensions` + AuxKC.
3. Verify: `ioreg -rc NVShimSmoke`, `log show --last 2m --predicate
   'eventMessage CONTAINS "NVShimSmoke"'` → expect
   `rust abi status=0 version=1 crate=1 funcs=3 empty-reject=-2`.
4. Unload: `sudo kmutil unload -p <bundle>`.

Because a bad kext can panic the machine, this needs a reboot/recovery plan and a
typed confirmation from the user before it is attempted.

## Kernel-bound rules

- Kext code must be `no_std` (Rust `std` needs libSystem). `alloc` only with a
  kernel allocator wrapper.
- Panics go to the kernel `panic()` symbol (see `nv-ffi-kext`), never a silent loop.
- No floating point, no thread-local storage, no unwinding in kernel-bound crates.
- Every Rust `extern "C"` entry point validates pointers/sizes before use.
