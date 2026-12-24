#!/usr/bin/env bash
# Drag the first window's bottom-right corner and verify both dimensions.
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

OUT="${1:-out/frame-resize.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-resize-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
COMP_PID=""

cleanup() {
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$CLIENT_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --size 1440x900 \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 150 \
    --exit-after-frames 240 \
    --test-place 96,80 --test-resize \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
set +e
WAYLAND_DISPLAY="$SOCKET" timeout 12s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --resize-limits --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1
set -e

wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Resize test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$CLIENT_LOG" >&2
    exit 1
fi
if ! sed -E 's/\x1B\[[0-9;]*[mK]//g' "$COMP_LOG" | grep -Eq 'resizing window .*width=920 height=610'; then
    echo "Resize test failed: compositor did not resize the window" >&2
    cat "$COMP_LOG" >&2
    cat "$CLIENT_LOG" >&2
    exit 1
fi

# The extra horizontal motion at the width cap must not send a duplicate.
if ! grep -qF 'resizing=true size=(Some(410), Some(280))' "$CLIENT_LOG" ||
   [[ $(grep -cF 'resizing=true size=(Some(920), Some(610))' "$CLIENT_LOG") != 1 ]] ||
   [[ $(grep '^resizing=' "$CLIENT_LOG" | tail -1) != 'resizing=false size=(Some(920), Some(610))' ]]; then
    cat "$CLIENT_LOG" >&2
    exit 1
fi

# This point is beyond both of the original edges (x=897, y=635).
read -r r g b <<<"$(convert "$OUT" -format '%[fx:int(255*p{1000,690}.r)] %[fx:int(255*p{1000,690}.g)] %[fx:int(255*p{1000,690}.b)]' info:)"
if (( b < 120 || b <= r + 20 )); then
    echo "Resize test failed: pixel 1000,690 is $r,$g,$b, window did not grow on both axes" >&2
    exit 1
fi

echo "Resize test passed: $OUT (new area pixel=$r,$g,$b)"
