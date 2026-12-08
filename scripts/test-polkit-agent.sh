#!/usr/bin/env bash
# The polkit agent's dialog, rendered without polkit or a real helper.
#
# `--preview` builds a sample request and shows the window; the headless
# compositor screenshots it. The helper protocol and identity parsing are unit
# tested in `aurora-polkit-agent`; registering with polkit needs a real system
# bus and is verified on a running image.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-polkit-agent

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi
OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-polkit-agent.XXXXXX)"
COMP_PID=""
cleanup() {
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Polkit agent test failed: $1" >&2
    tail -20 "$TMP/comp.log" 2>/dev/null || true
    tail -20 "$TMP/agent.log" 2>/dev/null || true
    exit 1
}

OUT="$OUT_DIR/frame-polkit-agent.png"
rm -f "$OUT"
SOCKET="wayland-polkit-$$"
: >"$TMP/comp.log"
NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 70 \
    --exit-after-frames 120 \
    --no-xwayland \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
sleep 0.5

WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-polkit-agent" --preview \
    >"$TMP/agent.log" 2>&1 || true
wait "$COMP_PID" 2>/dev/null || true
COMP_PID=""

[[ -s "$OUT" ]] || fail "no screenshot was captured"
grep -q "mapped window" "$TMP/comp.log" || fail "the dialog never mapped"

# The dialog is dark with light text; count antialiased text pixels over the
# whole frame so the assertion does not depend on the window size the
# compositor picks.
ink="$(convert "$OUT" -format %c histogram:info:- |
    awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r+g+b > 500) n += $1+0 } END { print n+0 }')"
(( ink > 300 )) || fail "the dialog drew no text ($ink px)"

echo "Polkit agent test passed: $OUT (authentication dialog)"