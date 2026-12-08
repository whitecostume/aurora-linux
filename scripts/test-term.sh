#!/usr/bin/env bash
# Terminal app smoke test: boot the headless compositor, launch aurora-term,
# and verify the shell prompt actually rendered inside a mapped window.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-term

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-term.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-term-$$"
COMP_LOG="$(mktemp)"
TERM_LOG="$(mktemp)"
COMP_PID=""
TERM_PID=""

cleanup() {
    if [[ -n "$TERM_PID" ]]; then
        kill "$TERM_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$TERM_LOG"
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
WAYLAND_DISPLAY="$SOCKET" SHELL=/bin/bash \
    "$CARGO_TARGET_DIR/debug/aurora-term" \
    >"$TERM_LOG" 2>&1 &
TERM_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$TERM_PID" 2>/dev/null || true
wait "$TERM_PID" 2>/dev/null || true
TERM_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Terminal test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$TERM_LOG" >&2
    exit 1
fi
if ! grep -q "new toplevel" "$COMP_LOG"; then
    echo "Terminal test failed: terminal window did not map" >&2
    cat "$COMP_LOG" >&2
    cat "$TERM_LOG" >&2
    exit 1
fi

# The dark terminal background is 0F1116. A real prompt produces many other
# colours inside the window; an empty surface would have almost none.
non_background="$(convert "$OUT" -format %c histogram:info:- \
    | grep -vi '0F1116' \
    | awk '{ gsub(":", "", $1); total += $1 } END { print total + 0 }')"
if (( non_background < 10000 )); then
    echo "Terminal test failed: only $non_background non-background pixels" >&2
    exit 1
fi

# The stock bash prompt paints the user name in ANSI green (8FC265); finding
# those pixels proves the VT parser, PTY and glyph renderer all ran.
prompt_pixels="$(convert "$OUT" -format %c histogram:info:- \
    | grep -i '8FC265' \
    | awk '{ gsub(":", "", $1); total += $1 } END { print total + 0 }')"
if (( prompt_pixels < 100 )); then
    echo "Terminal test failed: prompt pixels=$prompt_pixels, expected a rendered shell prompt" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- terminal ---"
    cat "$TERM_LOG"
fi

echo "Terminal test passed: $OUT (non-background pixels=$non_background prompt=$prompt_pixels)"