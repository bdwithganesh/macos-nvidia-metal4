#!/usr/bin/env bash
# Per-crate rustfmt check (macOS/Linux counterpart of scripts/fmt-check.ps1).
# Skips only the explicit debt list in scripts/fmt-skip.txt; new crates are
# checked automatically. See the PowerShell file for why `cargo fmt --all` is
# not used (rustfmt `ignore` is unstable on the pinned stable toolchain).

set -u

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="${ROOT:-$(cd "$SCRIPT_DIR/.." && pwd)}"
SKIP_FILE="${SKIP_FILE:-$SCRIPT_DIR/fmt-skip.txt}"

declare -a SKIP=()
if [ -f "$SKIP_FILE" ]; then
    while IFS= read -r line; do
        line="$(printf '%s' "$line" | sed -E 's/#.*$//; s/^ +| +$//g')"
        [ -n "$line" ] && SKIP+=("$line")
    done < "$SKIP_FILE"
fi

is_skipped() {
    for s in "${SKIP[@]:-}"; do
        [ "$s" = "$1" ] && return 0
    done
    return 1
}

FAILED=""
CHECKED=0
for dir in "$ROOT"/crates/*; do
    [ -f "$dir/Cargo.toml" ] || continue
    crate="$(basename "$dir")"
    if is_skipped "$crate"; then
        echo "fmt SKIP (debt): $crate"
        continue
    fi
    echo "fmt check: $crate"
    if ( cd "$ROOT" && cargo fmt -p "$crate" -- --check ); then
        CHECKED=$((CHECKED + 1))
    else
        FAILED="$FAILED $crate"
    fi
done

if [ -f "$ROOT/xtask/Cargo.toml" ]; then
    if is_skipped "xtask"; then
        echo "fmt SKIP (debt): xtask"
    else
        echo "fmt check: xtask"
        if ( cd "$ROOT" && cargo fmt -p xtask -- --check ); then
            CHECKED=$((CHECKED + 1))
        else
            FAILED="$FAILED xtask"
        fi
    fi
fi

echo ""
if [ -n "$FAILED" ]; then
    echo "fmt --check FAILED:$FAILED"
    exit 1
fi
echo "fmt --check OK ($CHECKED crate(s) checked, ${#SKIP[@]} skipped)"
exit 0
