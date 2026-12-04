#!/bin/sh
# Compile-only build of the two user-space Objective-C shells:
#   NVMTLDriver.bundle  (Metal principal class,  shims/objc/NVMTLDeviceShim.m)
#   NVVTDecoder.bundle  (VideoToolbox decoder,   shims/objc/NVVTDecoderShim.m)
#
# The script writes only under $OUT. It does NOT sign, install or load anything;
# no /Library path and no launchd/kext database is touched.
#
# Run on the macOS guest from anywhere:
#   sh shims/objc/build-macos.sh
# Environment overrides: REPO, OUT, ARCH, CARGO.
set -eu

REPO=${REPO:-$HOME/macos-all-drivers-rust}
OUT=${OUT:-$REPO/build/objc-shims}
ARCH=${ARCH:-x86_64}
CARGO=${CARGO:-$HOME/.cargo/bin/cargo}
SRC=$REPO/shims/objc
INC="-I$REPO/shims/include -I$SRC"

test -d "$REPO/shims/include" || { echo "missing $REPO/shims/include" >&2; exit 1; }
test -f "$REPO/shims/include/nv_mtl_caps.h" || exit 1
test -f "$REPO/shims/include/nv_gsp_video.h" || exit 1
SDK=$(xcrun --show-sdk-path)
test -d "$SDK"

# ---------------------------------------------------------------------------
# The SPI copies under shims/objc/spi/ must stay byte-identical to the C
# driver's in-tree copies (NVVTDecoder/spi/). The vtable layout is an ABI.
# ---------------------------------------------------------------------------
check_sha() {
    got=$(shasum -a 256 "$1" | awk '{print $1}')
    if [ "$got" != "$2" ]; then
        echo "SPI header mismatch: $1" >&2
        echo "  expected $2" >&2
        echo "  got      $got" >&2
        exit 1
    fi
}
check_sha "$SRC/spi/CMBaseObjectSPI.h"   2e30b39dadff06145a1dfc29f735b9067eb99d08151a7fe8b9464803df784a62
check_sha "$SRC/spi/VTVideoDecoderSPI.h" 3d3f58450ba71ec689a50dfab37d3d84e3d7e686c20b01d5892300866030092f

# ---------------------------------------------------------------------------
# Rust staticlibs (crates are not modified; this only builds them)
# ---------------------------------------------------------------------------
cd "$REPO"
"$CARGO" build --release -p nv-ffi -p nv-ffi-media
LIBCAPS=$REPO/target/release/libnv_ffi.a
LIBMEDIA=$REPO/target/release/libnv_ffi_media.a
test -f "$LIBCAPS"
test -f "$LIBMEDIA"
ls -l "$LIBCAPS" "$LIBMEDIA"

mkdir -p "$OUT"

# ---------------------------------------------------------------------------
# 1. Metal principal class
#    -fobjc-arc and -undefined dynamic_lookup are the C build's flags
#    (NVMTLDriver/build.sh:22-24): MTLIOAccelDevice is private, so the class
#    reference is resolved by dyld at load time.
# ---------------------------------------------------------------------------
METAL=$OUT/NVMTLDriver.bundle
B=$METAL/Contents
rm -rf "$METAL"
mkdir -p "$B/MacOS"
xcrun clang -arch "$ARCH" -bundle -fobjc-arc -O2 -Wall -Wextra -Werror \
    -undefined dynamic_lookup $INC \
    -framework Foundation -framework Metal -framework IOKit \
    -o "$B/MacOS/NVMTLDriver.new" "$SRC/NVMTLDeviceShim.m" "$LIBCAPS"
mv "$B/MacOS/NVMTLDriver.new" "$B/MacOS/NVMTLDriver"
cp "$SRC/NVMTLDriver-Info.plist" "$B/Info.plist"
plutil -lint "$B/Info.plist"

# ---------------------------------------------------------------------------
# 2. VideoToolbox decoder
#    CoreMedia/CoreVideo/CoreFoundation because the CMBaseObject SPI lives
#    there; the decoder callbacks are C functions (no ObjC runtime use).
# ---------------------------------------------------------------------------
VT=$OUT/NVVTDecoder.bundle
B=$VT/Contents
rm -rf "$VT"
mkdir -p "$B/MacOS"
xcrun clang -arch "$ARCH" -bundle -fobjc-arc -O2 -Wall -Wextra -Werror \
    -undefined dynamic_lookup $INC \
    -framework Foundation -framework VideoToolbox -framework CoreMedia \
    -framework CoreVideo -framework CoreFoundation \
    -o "$B/MacOS/NVVTDecoder.new" "$SRC/NVVTDecoderShim.m" "$LIBMEDIA"
mv "$B/MacOS/NVVTDecoder.new" "$B/MacOS/NVVTDecoder"
cp "$SRC/NVVTDecoder-Info.plist" "$B/Info.plist"
plutil -lint "$B/Info.plist"

# ---------------------------------------------------------------------------
# Verification
# ---------------------------------------------------------------------------
M1=$METAL/Contents/MacOS/NVMTLDriver
M2=$VT/Contents/MacOS/NVVTDecoder

echo "== bundles"
find "$OUT" -name Info.plist -o -name NVMTLDriver -o -name NVVTDecoder | sort
ls -l "$M1" "$M2"

echo "== plist identity"
echo "NVMTLDriver NSPrincipalClass: $(plutil -extract NSPrincipalClass raw -o - "$METAL/Contents/Info.plist")"
echo "NVMTLDriver CFBundleIdentifier: $(plutil -extract CFBundleIdentifier raw -o - "$METAL/Contents/Info.plist")"
echo "NVVTDecoder CMFactoryFunction entries: $(plutil -extract CMClassImplementations json -o - "$VT/Contents/Info.plist" | grep -o CMFactoryFunction | wc -l | tr -d ' ')"

echo "== Mach-O headers"
xcrun otool -hv "$M1" | tail -2
xcrun otool -hv "$M2" | tail -2

echo "== otool -L"
xcrun otool -L "$M1"
xcrun otool -L "$M2"

echo "== undefined symbols (resolved by dyld / dynamic_lookup at load)"
xcrun nm -u "$M1"
xcrun nm -u "$M2"

echo "== ObjC class and factory exported by the bundles"
xcrun nm -gU "$M1" | grep -E "_OBJC_CLASS_\\\$_NVMTLDevice$" || true
xcrun nm -gU "$M2" | grep -E "_NVVT_H264_CreateInstance$" || true

echo "== private classes/SPI that dyld must resolve at load"
xcrun nm -u "$M1" | grep -E "_OBJC_CLASS_\\\$_MTLIOAccelDevice$" || true
xcrun nm -u "$M2" | grep -E "_CMDerivedObjectCreate$|_VTVideoDecoderGetClassID$" || true

echo "== Rust entry points linked into the bundles"
xcrun nm -gU "$M1" | grep -E "_nv_mtl_caps_(abi_info|function_count|decide|supports_family)$" || true
xcrun nm -gU "$M2" | grep -E "_nv_gsp_video_(abi_info|function_count)$" || true

echo "objc shells built: compile-only, NOT signed, NOT installed, NOT loaded"
