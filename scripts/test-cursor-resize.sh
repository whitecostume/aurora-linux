#!/usr/bin/env bash
# Resize-cursor test: hovering a window edge must switch the software cursor
# to the horizontal double arrow.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-cursor-resize.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-cursor-resize-$$"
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
    --screenshot-frame 120 \
    --exit-after-frames 220 \
    --test-click 896,350 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" timeout 12s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 22C58A \
    >/dev/null 2>&1 || true

wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Resize cursor test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

white_pixels="$(convert "$OUT" -crop 32x28+880+336 +repage -format %c histogram:info:- \
    | awk '$0 ~ /255,255,255/ { gsub(":", "", $1); total += $1 } END { print total + 0 }')"
if (( white_pixels < 20 )); then
    echo "Resize cursor test failed: only $white_pixels cursor pixels at the edge" >&2
    exit 1
fi

echo "Resize cursor test passed: $OUT (white pixels=$white_pixels)"