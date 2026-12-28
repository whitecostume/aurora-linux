#!/usr/bin/env bash
# Touchpad gestures: pinch and hold are forwarded to the focused client over
# pointer-gestures-v1, while a three-finger swipe is consumed by the desktop
# and switches workspaces. The client also proves that the compositor does not
# leak the consumed swipe to applications.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-touchpad-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-touchpad-gestures.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-touchpad-home.XXXXXX)"
SOCKET="wayland-touchpad-$$"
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
    --screenshot-frame 245 \
    --exit-after-frames 260 \
    --test-touchpad-gesture \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
set +e
WAYLAND_DISPLAY="$SOCKET" timeout 12s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 --gestures \
    >"$CLIENT_LOG" 2>&1
set -e
wait "$COMP_PID" || true
COMP_PID=""

CLEAN_LOG=$(sed "s/$(printf '\033')\[[0-9;]*m//g" "$COMP_LOG")

fail() {
    echo "Touchpad gesture test failed: $1" >&2
    echo "--- compositor ---" >&2
    grep -i "touchpad\|workspace touch gesture" <<<"$CLEAN_LOG" >&2 || true
    echo "--- client ---" >&2
    grep -i "gesture" "$CLIENT_LOG" >&2 || true
    exit 1
}

# Multi-finger swipes belong to the compositor.
grep -q "touchpad workspace swipe begins" <<<"$CLEAN_LOG" ||
    fail "the compositor did not start a workspace swipe"
grep -q "workspace touch gesture from=0 to=1 commit=true" <<<"$CLEAN_LOG" ||
    fail "the swipe did not commit to workspace 1"
# A gesture that catches the keyboard switch mid-flight and pulls back cancels
# to where it started, even though the switch had already advanced the active
# workspace.
grep -q "workspace touch gesture from=1 to=1 commit=false" <<<"$CLEAN_LOG" ||
    fail "the gesture did not hand off an in-flight switch"
# Vertical travel is the overview's: up past 60 px opens it, down closes it.
grep -q "opening overview" <<<"$CLEAN_LOG" ||
    fail "the vertical swipe did not open the overview"
grep -q "closing overview" <<<"$CLEAN_LOG" ||
    fail "the downward swipe did not close the overview"
# UF37: 4-finger pinch inward triggers the launcher; 3-finger right-edge swipe
# triggers the Smart Centre drawer.
grep -q "touchpad pinch launcher gesture" <<<"$CLEAN_LOG" ||
    fail "the 4-finger pinch did not trigger the launcher"
grep -q "touchpad edge drawer gesture" <<<"$CLEAN_LOG" ||
    fail "the right-edge swipe did not trigger the Smart Centre drawer"

# Pinch and hold are forwarded to the focused window (2-finger only; 4-finger is consumed).
grep -q "gesture-pinch-begin fingers=2" "$CLIENT_LOG" ||
    fail "the client did not receive pinch begin"
if grep -q "gesture-pinch-begin fingers=4" "$CLIENT_LOG"; then
    fail "a four-finger pinch leaked to the client"
fi
grep -q "gesture-pinch-update" "$CLIENT_LOG" ||
    fail "the client did not receive pinch updates"
grep -q "gesture-pinch-end cancelled=0" "$CLIENT_LOG" ||
    fail "the client did not receive pinch end"
grep -q "gesture-hold-begin fingers=2" "$CLIENT_LOG" ||
    fail "the client did not receive hold begin"
grep -q "gesture-hold-end cancelled=0" "$CLIENT_LOG" ||
    fail "the client did not receive hold end"

# The desktop consumed the swipe; the app must not see a second interpretation.
if grep -q "gesture-swipe-begin" "$CLIENT_LOG"; then
    fail "a three-finger swipe leaked to the client"
fi

if [[ ! -s "$OUT" ]]; then
    fail "no screenshot"
fi
# The client window lives on workspace 0; after the commit the next workspace
# is empty, so the blue client must be gone from the screenshot.
read -r r g b <<<"$(convert "$OUT" -format '%[fx:int(255*p{500,300}.r)] %[fx:int(255*p{500,300}.g)] %[fx:int(255*p{500,300}.b)]' info:)"
if (( b > 120 && r < 100 )); then
    fail "old workspace window is still visible ($r,$g,$b)"
fi

echo "Touchpad gesture test passed: $OUT (rgb=$r,$g,$b)"