#!/usr/bin/env bash
# Settings app smoke test: launch it against the headless compositor and capture
# the rendered window.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-settings.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-settings-$$"
COMP_LOG="$(mktemp)"
APP_LOG="$(mktemp)"
COMP_PID=""
APP_PID=""

cleanup() {
    if [[ -n "$APP_PID" ]]; then
        kill "$APP_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$APP_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --no-xwayland \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

wait_for_socket "$SOCKET"
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-settings" \
    >"$APP_LOG" 2>&1 &
APP_PID=$!

wait_for_log "$COMP_LOG" 'mapped window' 150
sleep .30
capture_headless "$OUT"
kill "$APP_PID" 2>/dev/null || true
wait "$APP_PID" 2>/dev/null || true
APP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Settings test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$APP_LOG" >&2
    exit 1
fi

if ! grep -q "new toplevel" "$COMP_LOG"; then
    echo "Settings test failed: settings window did not map" >&2
    cat "$COMP_LOG" >&2
    cat "$APP_LOG" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- settings ---"
    cat "$APP_LOG"
fi

# The window's position may be restored from the session. Check for the
# window background and legible text without assuming a fixed position.
ink_pixels="$(convert "$OUT" -format %c histogram:info:- |
    awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r < 12 && g >= 4 && g <= 18 && b >= 8 && b <= 24) total += $1+0 }
        END { print total + 0 }')"
(( ink_pixels > 20000 )) || {
    echo "Settings test failed: the settings page is missing ($ink_pixels ink px)" >&2
    cat "$APP_LOG" >&2
    exit 1
}

text_pixels="$(convert "$OUT" -format %c histogram:info:- |
    awk -F'[(,)]' '{ if ($2+0 > 170 && $3+0 > 170 && $4+0 > 170) total += $1+0 }
        END { print total + 0 }')"
(( text_pixels > 800 )) || {
    echo "Settings test failed: the settings page has almost no text ($text_pixels px)" >&2
    cat "$APP_LOG" >&2
    exit 1
}

echo "Settings test passed: $OUT (ink=$ink_pixels text=$text_pixels)"
