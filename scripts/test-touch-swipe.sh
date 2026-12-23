#!/usr/bin/env bash
# Three-finger workspace swipe: the compositor follows the gesture, commits to
# the next workspace past the threshold, and the old window is no longer drawn.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-touch-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-touch-swipe.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-touch-home.XXXXXX)"
SOCKET="wayland-touch-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
COMP_PID=""

cleanup() {
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
        wait "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG" "$CLIENT_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 140 \
    --exit-after-frames 240 \
    --test-touch-swipe \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
set +e
WAYLAND_DISPLAY="$SOCKET" timeout 12s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1
set -e
wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Touch swipe test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
CLEAN_LOG=$(sed "s/[[0-9;]*m//g" "$COMP_LOG")
if ! grep -q "workspace touch gesture from=0 to=1 commit=true" <<<"$CLEAN_LOG"; then
    echo "Touch swipe test failed: gesture did not commit to workspace 1" >&2
    grep -i "workspace touch" <<<"$CLEAN_LOG" >&2 || true
    exit 1
fi
if ! grep -q "progress=0.29" <<<"$CLEAN_LOG"; then
    echo "Touch swipe test failed: gesture did not follow the finger 1:1" >&2
    grep -i "workspace touch" <<<"$CLEAN_LOG" >&2 || true
    exit 1
fi

# The client window lived on workspace 0; after the commit the next workspace
# is empty, so the old blue client must be gone from the screenshot.
read -r r g b <<<"$(convert "$OUT" -format '%[fx:int(255*p{500,300}.r)] %[fx:int(255*p{500,300}.g)] %[fx:int(255*p{500,300}.b)]' info:)"
if (( b > 120 && r < 100 )); then
    echo "Touch swipe test failed: old workspace window is still visible ($r,$g,$b)" >&2
    exit 1
fi

echo "Touch swipe test passed: $OUT (rgb=$r,$g,$b)"