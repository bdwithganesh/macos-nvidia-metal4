#!/bin/sh
# Compile-only kext link test: no_std Rust staticlib + minimal IOKit shim.
# It never installs, loads or touches the AuxKC. Run on the macOS guest.
set -e
SDK=${SDK:-/Library/NativeDriverLab/work/MacKernelSDK}
REPO=${REPO:-$HOME/macos-all-drivers-rust}
OUT=$REPO/build/kext-NVShimSmoke
BUNDLE=$OUT/NVShimSmoke.kext

test -f "$SDK/Headers/IOKit/IOService.h"
test -f "$SDK/Library/x86_64/libkmod.a"

cd "$REPO"
"$HOME/.cargo/bin/cargo" build --release -p nv-ffi-kext
rm -rf "$BUNDLE"
mkdir -p "$BUNDLE/Contents/MacOS"

xcrun clang++ -arch x86_64 -mmacosx-version-min=10.15 -std=gnu++14 \
    -mkernel -fapple-kext -fno-exceptions -fno-rtti -fno-builtin \
    -I"$SDK/Headers" -Wall -Wextra -Werror \
    -c shims/kext/NVShimSmoke.cpp -o "$OUT/shim.o"

xcrun ld -arch x86_64 -kext -undefined dynamic_lookup \
    -o "$BUNDLE/Contents/MacOS/NVShimSmoke" \
    "$OUT/shim.o" target/release/libnv_ffi_kext.a "$SDK/Library/x86_64/libkmod.a"

cp shims/kext/Info.plist "$BUNDLE/Contents/Info.plist"
plutil -lint "$BUNDLE/Contents/Info.plist"
echo "== built"
ls -l "$BUNDLE/Contents/MacOS/NVShimSmoke"
xcrun otool -hv "$BUNDLE/Contents/MacOS/NVShimSmoke" | tail -2
echo "== unresolved symbols (kernel resolves at load)"
xcrun nm -u "$BUNDLE/Contents/MacOS/NVShimSmoke" | head -40 || true
echo "== rust symbols in the kext"
xcrun nm -gU "$BUNDLE/Contents/MacOS/NVShimSmoke" | grep nv_gsp_fw || true
echo "kext link OK (compile-only, not installed/loaded)"
