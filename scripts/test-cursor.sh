#!/usr/bin/env bash
# Software cursor test: after pointer motion the rendered frame must contain
# the arrow cursor at the pointer location.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-cursor.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-cursor-$$"
COMP_LOG="$(mktemp)"
COMP_PID=""

cleanup() {
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 80 \
    --exit-after-frames 160 \
    --test-click 400,300 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Cursor test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

white_pixels="$(convert "$OUT" -crop 24x28+398+298 +repage -format %c histogram:info:- \
    | awk '$0 ~ /255,255,255/ { gsub(":", "", $1); total += $1 } END { print total + 0 }')"
if (( white_pixels < 20 )); then
    echo "Cursor test failed: only $white_pixels white cursor pixels" >&2
    exit 1
fi

echo "Cursor test passed: $OUT (white pixels=$white_pixels)"