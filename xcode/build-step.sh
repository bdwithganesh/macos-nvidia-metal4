#!/bin/sh
# One entry point for the Xcode External Build System targets.
# Xcode itself does not compile Rust or link Mach-O; this script calls the
# existing shims/*/build-macos.sh scripts (cargo + clang/ld) and then checks
# that the expected artifact exists. No signing, install or load happens here.
set -eu

REPO=${REPO:-$(cd "$(dirname "$0")/.." && pwd)}
export REPO

step=${1:-}
case "$step" in
kext)
    cd "$REPO"
    sh shims/kext/build-macos.sh
    test -d "$REPO/build/kext-NVShimSmoke/NVShimSmoke.kext"
    ;;
metal)
    OUT="$REPO/build/xcode/NVMTLDriver"
    export OUT
    cd "$REPO"
    sh shims/objc/build-macos.sh
    test -d "$OUT/NVMTLDriver.bundle"
    ;;
vt)
    OUT="$REPO/build/xcode/NVVTDecoder"
    export OUT
    cd "$REPO"
    sh shims/objc/build-macos.sh
    test -d "$OUT/NVVTDecoder.bundle"
    ;;
verify)
    test -d "$REPO/build/xcode/NVMTLDriver/NVMTLDriver.bundle"
    test -d "$REPO/build/xcode/NVVTDecoder/NVVTDecoder.bundle"
    echo "ObjC bundles present under $REPO/build/xcode"
    ;;
test)
    cd "$REPO"
    if [ -x "$HOME/.cargo/bin/cargo" ]; then
        CARGO="$HOME/.cargo/bin/cargo"
    else
        CARGO=cargo
    fi
    "$CARGO" test --workspace
    ;;
*)
    echo "usage: $0 kext|metal|vt|verify|test" >&2
    exit 2
    ;;
esac
