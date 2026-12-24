#!/usr/bin/env bash
# Browser-style CSD menus: capabilities, placement beyond the frame, input,
# and dismissal. The magenta client is a protocol fixture, not a product UI.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client -p aurora-lock
TMP="$(mktemp -d /tmp/aurora-xdg-popup.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime" XDG_CONFIG_HOME="$TMP/config"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME"
COMP_PID="" CLIENT_PID=""
cleanup() {
    for pid in "$CLIENT_PID" "$COMP_PID"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    done
    rm -rf "$TMP"
}
trap cleanup EXIT
mkdir -p out
fail() { cat "$TMP/comp.log" "$TMP/client.log" >&2; echo "xdg popup test failed: $*" >&2; exit 1; }
run_scene() {
    local mode="$1" target="$2" shot="out/frame-xdg-popup-$1.png"
    local capture_frame=100
    local click_frame=50 extra=()
    [[ "$mode" == visible ]] && capture_frame=70
    if [[ "$mode" == lock ]]; then
        click_frame=20
        extra=(--test-lock --test-lock-password demo --screenshot-on-unlock)
    fi
    rm -f "$shot" "$AURORA_SESSION_FILE"
    RUST_LOG="${RUST_LOG:-aurora_comp=info},aurora_comp::planes=trace" \
    AURORA_LOCK_DEV_PASSWORD=demo "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --size 1440x900 \
        --no-xwayland --socket popup-test --test-click-frame "$click_frame" "${extra[@]}" \
        --test-click 300,300 --test-click "$target" \
        --screenshot "$shot" --screenshot-frame "$capture_frame" --exit-after-frames 240 \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    for _ in {1..100}; do
        [[ -S "$XDG_RUNTIME_DIR/popup-test" ]] && break
        sleep 0.02
    done
    WAYLAND_DISPLAY=popup-test "$CARGO_TARGET_DIR/debug/aurora-test-client" --csd --popup --subsurface \
        >"$TMP/client.log" 2>&1 &
    CLIENT_PID=$!
    wait "$COMP_PID" || fail "compositor failed"
    COMP_PID=""
    kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""
    [[ -s "$shot" ]] || fail "missing screenshot"
    grep -q 'MAXIMIZE' "$TMP/client.log" || fail "maximize not advertised"
    grep -q 'MINIMIZE' "$TMP/client.log" || fail "minimize not advertised"
    grep -q 'FULLSCREEN' "$TMP/client.log" || fail "fullscreen not advertised"
    grep -q 'popup configure position=(761, 41) size=180x120' "$TMP/client.log" \
        || fail "positioner geometry was lost"
    grep -q 'popup frame callback' "$TMP/client.log" || fail "popup animation stalled"
    # Parent content ends at x=896. The popup must remain visible at x=990.
    if [[ "$mode" == visible ]]; then
        [[ "$(convert "$shot" -format '%[pixel:p{215,231}]' info:)" == *'0,255,255'* ]] \
            || fail "parent surface covered its above-parent subsurface"
        grep -Eq 'output elements ready .*xdg_menus=[1-9]' "$TMP/comp.log" \
            || fail "popup did not reach the output element stack"
        [[ "$(convert "$shot" -format '%[pixel:p{990,175}]' info:)" == *'255,0,255'* ]] \
            || fail "popup clipped to parent frame"
    else
        if [[ "$mode" == lock ]]; then
            grep -q 'popup dismissed' "$TMP/client.log" || fail "lock did not dismiss menu"
            grep -q 'session unlocked' "$TMP/comp.log" || fail "menu stole lock password input"
        else
            grep -q "popup $mode" "$TMP/client.log" || fail "missing $mode"
        fi
        [[ "$(convert "$shot" -format '%[pixel:p{990,175}]' info:)" != *'255,0,255'* ]] \
            || fail "popup remained after $mode"
    fi
    if grep -q 'panicked\|protocol error' "$TMP/comp.log" "$TMP/client.log"; then
        fail "protocol failure"
    fi
}
run_subsurface_click() {
    rm -f "$AURORA_SESSION_FILE"
    RUST_LOG="${RUST_LOG:-aurora_comp=info}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --size 1440x900 \
        --no-xwayland --socket popup-test --test-click-frame 50 \
        --test-click 215,231 --exit-after-frames 90 \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    for _ in {1..100}; do
        [[ -S "$XDG_RUNTIME_DIR/popup-test" ]] && break
        sleep 0.02
    done
    WAYLAND_DISPLAY=popup-test "$CARGO_TARGET_DIR/debug/aurora-test-client" --csd --subsurface \
        >"$TMP/client.log" 2>&1 &
    CLIENT_PID=$!
    wait "$COMP_PID" || fail "compositor failed"
    COMP_PID=""
    kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""
    grep -q 'subsurface clicked (19, 55)' "$TMP/client.log" \
        || fail "click on above-parent subsurface did not reach the subsurface"
    if grep -q 'panicked\|protocol error' "$TMP/comp.log" "$TMP/client.log"; then
        fail "protocol failure"
    fi
}
run_scene 'visible' 990,175
run_scene 'clicked' 990,175
run_scene 'dismissed' 1200,700
run_scene 'lock' 1200,700
run_subsurface_click
echo 'xdg popup test passed: CSD capabilities, placement, unclipped menu, subsurface click, frame callback, click, dismissal and lock handoff'
