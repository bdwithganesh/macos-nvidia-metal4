#!/usr/bin/env bash
# Hardening CI entry point (macOS/Linux). Keep the step list in sync with
# scripts/ci.ps1.
#
#   bash scripts/ci.sh
#   bash scripts/ci.sh --stats
#   bash scripts/ci.sh --strict-clippy      # literal -D warnings gate
#   bash scripts/ci.sh --skip-test          # fast pre-commit loop
#
# The clippy default is the no-new-debt ratchet because the tree has
# pre-existing diagnostics (docs/HARDENING.md). --strict-clippy is the
# target and must become the default once scripts/clippy-baseline.txt is empty.

set -u

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
BASELINE="$SCRIPT_DIR/clippy-baseline.txt"
STRICT=0
UPDATE=0
STATS=0
SKIP_FMT=0
SKIP_TEST=0
SKIP_NODEFAULT=0
SKIP_AUDIT=0
SKIP_CLIPPY=0

for arg in "$@"; do
    case "$arg" in
        --strict-clippy) STRICT=1 ;;
        --update-clippy) UPDATE=1 ;;
        --stats) STATS=1 ;;
        --skip-fmt) SKIP_FMT=1 ;;
        --skip-test) SKIP_TEST=1 ;;
        --skip-no-default) SKIP_NODEFAULT=1 ;;
        --skip-audit) SKIP_AUDIT=1 ;;
        --skip-clippy) SKIP_CLIPPY=1 ;;
        -h|--help)
            sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        *)
            echo "unknown argument: $arg" >&2
            exit 2
            ;;
    esac
done

export CARGO_TERM_COLOR=never
export CLICOLOR=0
FAILED=""

pass() { echo "PASS: $1"; }
fail() { echo "FAIL: $1${2:+ (exit $2)}"; FAILED="$FAILED $1"; }

step() {
    name="$1"
    shift
    echo ""
    echo "==> $name"
    if "$@"; then pass "$name"; else fail "$name" "$?"; fi
}

TMPDIR="${TMPDIR:-/tmp}"
CLIPPY_LOG="$(mktemp "$TMPDIR/nv-clippy.XXXXXX")"
cleanup() { rm -f "$CLIPPY_LOG"; }
trap cleanup EXIT HUP INT TERM

run_clippy() {
    echo "clippy: cargo clippy --workspace --all-targets --message-format=short"
    if [ "$STRICT" = 1 ]; then
        cargo clippy --workspace --all-targets --message-format=short -- \
            -D warnings -D clippy::disallowed_methods > "$CLIPPY_LOG" 2>&1
        rc=$?
        if [ "$rc" -ne 0 ]; then
            tail -40 "$CLIPPY_LOG"
            echo "strict clippy (-D warnings): FAIL"
            return "$rc"
        fi
        echo "strict clippy (-D warnings): OK"
        return 0
    fi

    cargo clippy --workspace --all-targets --message-format=short -- \
        -W clippy::disallowed_methods > "$CLIPPY_LOG" 2>&1
    rc=$?

    IDS="$(mktemp "$TMPDIR/nv-clippy-ids.XXXXXX")"
    HARD="$(mktemp "$TMPDIR/nv-clippy-hard.XXXXXX")"
    KEYS="$(mktemp "$TMPDIR/nv-clippy-keys.XXXXXX")"
    CURRENT="$(mktemp "$TMPDIR/nv-clippy-current.XXXXXX")"

    while IFS= read -r line; do
        case "$line" in
            *".rs:"*": warning: "*|*".rs:"*": error: "*|*".toml:"*": warning: "*|*".toml:"*": error: "*)
                clean="$(printf '%s' "$line" | tr '\\' '/' | sed -E 's#^.*(crates|xtask)/#\1/#')"
                file="${clean%%:*}"
                rest="${clean#*:}"
                lineno="${rest%%:*}"
                rest="${rest#*:}"
                col="${rest%%:*}"
                rest="${rest#*: }"
                level="${rest%%:*}"
                msg="${rest#*: }"
                msg="${msg%%: help:*}"
                msg="${msg%%: note:*}"
                msg="${msg%%: suggestion:*}"
                msg="$(printf '%s' "$msg" | tr -s ' ' | sed -E 's/^ +| +$//g')"
                msg="${msg:0:160}"
                case "$file" in
                    crates/nv-fuzz-check/*)
                        [ "$level" = "warning" ] && continue
                        ;;
                esac
                if [ "$level" = "error" ]; then
                    case "$msg" in
                        "this public function might dereference a raw pointer"*)
                            tag="E" ;;
                        *)
                            printf '%s\n' "$line" >> "$HARD"
                            continue ;;
                    esac
                else
                    tag="W"
                fi
                printf '%s|%s|%s|%s|%s\n' "$file" "$lineno" "$col" "$level" "$msg" >> "$IDS"
                ;;
            *"error:"*)
                case "$line" in
                    *"could not compile"*|*"aborting due to"*|*"Some errors have detailed explanations"*) ;;
                    *) printf '%s\n' "$line" >> "$HARD" ;;
                esac
                ;;
        esac
    done < "$CLIPPY_LOG"

    if [ -s "$HARD" ] || { [ "$rc" -ne 0 ] && [ ! -s "$IDS" ]; }; then
        echo "clippy ratchet cannot compare: the workspace did not compile (exit $rc)."
        head -20 "$HARD"
        [ -s "$HARD" ] || tail -30 "$CLIPPY_LOG"
        rm -f "$IDS" "$HARD" "$KEYS" "$CURRENT"
        return 1
    fi

    # Distinct diagnostics (file,line,col,level,message), then group by
    # (file,level,message) so line moves do not churn the baseline but a new
    # occurrence of the same message does.
    LC_ALL=C sort -u "$IDS" | awk -F'|' '{
        file=$1; level=$4;
        msg=$0; for (i=0; i<4; i++) sub(/^[^|]*\|/, "", msg);
        tag=(level=="error" ? "E" : "W");
        print file "|" tag ":" msg
    }' | LC_ALL=C sort | uniq -c \
        | sed -E 's/^ *([0-9]+) (.*)$/\1|\2/' | LC_ALL=C sort > "$CURRENT"

    if [ "$UPDATE" = 1 ]; then
        {
            echo "# Clippy baseline -- generated by scripts/clippy-ratchet.ps1 -Update."
            echo "# Format: count|file|W:message (warning) or E:message (known deny-level clippy)."
            echo "# Key drops line/column; a new diagnostic with the same message in the"
            echo "# same file increases the count. Frozen debt: burn it down until -Strict passes."
            echo ""
            cat "$CURRENT"
        } > "$BASELINE"
        echo "wrote $(wc -l < "$CURRENT" | tr -d ' ') diagnostics to $BASELINE"
    fi

    if [ ! -f "$BASELINE" ]; then
        echo "clippy baseline missing: $BASELINE"
        echo "run: bash scripts/ci.sh --update-clippy"
        rm -f "$IDS" "$HARD" "$KEYS" "$CURRENT"
        return 1
    fi

    sed 's/\r$//' "$BASELINE" | grep -v '^[[:space:]]*#' | grep -v '^[[:space:]]*$' | LC_ALL=C sort > "$KEYS"

    COMPARE="$(mktemp "$TMPDIR/nv-clippy-compare.XXXXXX")"
    awk -F'|' '
        NR==FNR {
            line=$0; sub(/^[0-9]+\|/, "", line); base[line]=$1; next
        }
        {
            line=$0; sub(/^[0-9]+\|/, "", line); cur[line]=$1
        }
        END {
            for (k in cur) {
                b=(k in base) ? base[k] : 0;
                if (cur[k] > b) print "NEW\t" k "\t" b "\t" cur[k];
            }
            for (k in base) {
                c=(k in cur) ? cur[k] : 0;
                if (base[k] > c) print "STALE\t" k "\t" base[k] "\t" c;
            }
        }' "$KEYS" "$CURRENT" > "$COMPARE"

    NEW_N="$(grep -c '^NEW' "$COMPARE" || true)"
    STALE_N="$(grep -c '^STALE' "$COMPARE" || true)"
    TOTAL="$(awk -F'|' '{s+=$1} END {print s+0}' "$CURRENT")"
    echo ""
    echo "clippy ratchet: $TOTAL diagnostics; baseline $(wc -l < "$KEYS" | tr -d ' ') keys"

    if [ "$STATS" = 1 ]; then
        echo ""
        echo "top diagnostics:"
        awk -F'|' '{line=$0; sub(/^[0-9]+\|/, "", line); print $1 "\t" line}' "$CURRENT" \
            | sort -rn | head -15
    fi

    if [ "$STALE_N" -gt 0 ]; then
        echo "warning: $STALE_N baseline key(s) improved; prune with --update-clippy" >&2
    fi

    status=0
    if [ "$NEW_N" -gt 0 ]; then
        echo ""
        echo "FAIL: $NEW_N clippy key(s) exceed the baseline:"
        grep '^NEW' "$COMPARE" | while IFS="$(printf '\t')" read -r _ key old new; do
            echo "  $key ($old -> $new)"
        done
        status=1
    else
        echo "clippy ratchet: OK (no new diagnostics)"
    fi

    rm -f "$IDS" "$HARD" "$KEYS" "$CURRENT" "$COMPARE"
    return "$status"
}

echo "repo: $ROOT"
echo "host: $(uname -srm)"
cargo --version || { echo "cargo not available"; exit 1; }
rustc --version

if [ "$SKIP_FMT" = 0 ]; then
    step "fmt --check" bash "$SCRIPT_DIR/fmt-check.sh"
fi

if [ "$SKIP_CLIPPY" = 0 ]; then
    step "clippy (ratchet)" run_clippy
fi

if [ "$SKIP_TEST" = 0 ]; then
    step "test --workspace" cargo test --workspace
fi

if [ "$SKIP_NODEFAULT" = 0 ]; then
    for crate in nvgsp-mem nvgsp-va nvgsp-fifo; do
        step "check $crate --no-default-features" cargo check -p "$crate" --no-default-features --lib
    done
fi

if [ "$SKIP_AUDIT" = 0 ]; then
    step "panic audit" bash "$SCRIPT_DIR/audit-symbols.sh" --stats
fi

echo ""
if [ -n "$FAILED" ]; then
    echo "CI FAILED:$FAILED"
    exit 1
fi
echo "CI PASSED: all selected steps"
exit 0
