#!/usr/bin/env bash
# Notification test: aurora-notify sends JSON to the compositor, which forwards
# it to the shell; the shell renders a toast in the top-right corner.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-notify

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-notify.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-notify-$$"
COMP_LOG="$(mktemp)"
SHELL_LOG="$(mktemp)"
COMP_PID=""
SHELL_PID=""

cleanup() {
    if [[ -n "$SHELL_PID" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$SHELL_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 150 \
    --exit-after-frames 240 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

sleep 0.5
"$CARGO_TARGET_DIR/debug/aurora-notify" \
    --title "Aurora" --body "Build succeeded"

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Notification test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi
if ! grep -q "notification shown" "$SHELL_LOG"; then
    echo "Notification test failed: shell did not receive the notification" >&2
    cat "$SHELL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# Toast text is near-white against the dark card in the bottom-right corner —
# the design puts notifications there, stacked above the Dock's column, not at
# the top right. The card is 336 px wide with a 16 px margin on a 1280 px
# output; the crop covers the text column inside it.
white_pixels="$(convert "$OUT" -crop 300x70+950+715 +repage -format %c histogram:info:- \
    | awk '$0 ~ /2[0-5][0-9],2[0-5][0-9],2[0-5][0-9]/ { gsub(":", "", $1); total += $1 } END { print total + 0 }')"
if (( white_pixels < 30 )); then
    echo "Notification test failed: only $white_pixels toast text pixels" >&2
    exit 1
fi

echo "Notification test passed: $OUT (text pixels=$white_pixels)"