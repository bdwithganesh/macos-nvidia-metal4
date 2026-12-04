# Xcode wrapper for the Rust driver artifacts

This directory is a **build wrapper, not a second source tree**. Rust remains the
implementation: `cargo` compiles the workspace crates, and the existing shell
scripts do the macOS-specific link steps (`clang`, `clang++`, `ld`, `libkmod`).
Xcode only sequences those steps and gives the lane a stable `xcodebuild`
interface.

## Layout

```text
xcode/
  DriversRust.xcworkspace        workspace entry point (references the project)
  DriversRust.xcodeproj          one project, aggregate targets only
  README.md                      this file
```

The project has no compiled sources of its own. Every target is an Xcode
**External Build System** target (`PBXLegacyTarget`) that runs
`xcode/build-step.sh <step>` through `/bin/sh`; that script calls the existing
shims scripts. Xcode 26 no longer resolves the old aggregate product type, so
the external-target form is the supported wrapper rather than a native target
with a Run Script phase. The effect is the same: `xcodebuild` executes the
scripts and fails on a non-zero exit.

| Target | Runs | Produces |
|---|---|---|
| `NVShimProbe` | `shims/kext/build-macos.sh` (cargo `nv-ffi-kext` + clang++ + ld) | `build/kext-NVShimSmoke/NVShimSmoke.kext` |
| `NVMTLDriver` | `shims/objc/build-macos.sh` with `OUT=build/xcode/NVMTLDriver` | `build/xcode/NVMTLDriver/NVMTLDriver.bundle` |
| `NVVTDecoder` | `shims/objc/build-macos.sh` with `OUT=build/xcode/NVVTDecoder` | `build/xcode/NVVTDecoder/NVVTDecoder.bundle` |
| `ObjCPlugins` | verifies both bundles (depends on the two targets above) | none |
| `RustTests` | `cargo test --workspace` | none |
| `DriversRust-All` is a scheme, not a target: it builds `NVShimProbe` + `ObjCPlugins`. |

`NVMTLDriver` and `NVVTDecoder` both call the existing bundle script because
that script builds both bundles. Splitting the script was deliberately avoided;
each target gets its own `OUT` so parallel builds cannot race on the same
directory. The target named in the table is the artifact that target claims.

## Schemes

```sh
xcodebuild -workspace xcode/DriversRust.xcworkspace -list
xcodebuild -workspace xcode/DriversRust.xcworkspace -scheme DriversRust-All -configuration Release build
xcodebuild -workspace xcode/DriversRust.xcworkspace -scheme NVShimProbe -configuration Release build
xcodebuild -workspace xcode/DriversRust.xcworkspace -scheme ObjCPlugins -configuration Release build
xcodebuild -workspace xcode/DriversRust.xcworkspace -scheme RustTests build
```

`RustTests` is the `cargo test --workspace` scheme command. Xcode has no native
Rust test action, so the external target runs the exact command in a script
phase; a non-zero cargo status fails the build.

`DriversRust-All` sets `parallelizeBuildables = NO`. Xcode 26's external-target
scheduler produced `never received target ended message` when several
`PBXLegacyTarget`s ran at once; serial execution is reliable. Xcode prints a
harmless "manual order is deprecated" warning for this setting.

## Environment

The scripts read `REPO` (default `$HOME/macos-all-drivers-rust`), and the bundle
script reads `OUT`. The build phases export `REPO=$(SRCROOT)/..`, so the checkout
can live anywhere. Other overrides used by the scripts still apply:
`SDK` (MacKernelSDK, default `/Library/NativeDriverLab/work/MacKernelSDK`),
`ARCH`, `CARGO`.

The kext phase also needs a macOS SDK with kernel headers; the script fails
early if `$SDK/Headers/IOKit/IOService.h` or `$SDK/Library/x86_64/libkmod.a`
is missing. That is intentional: no silent fallback.

## What Xcode does not do

- It does not sign, install, load or unload anything. All install steps are in
  the install notes and are run manually (or from a staged script).- It does not generate an AuxKC, touch `/Library/Extensions`, or reboot the VM.
- It does not build the Rust crates with `rustc` directly. Cargo owns the Rust
  build and the profiles in the root `Cargo.toml`.
