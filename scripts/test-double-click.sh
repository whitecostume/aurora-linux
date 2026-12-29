#!/usr/bin/env bash
# Double-click the titlebar to maximize, and verify the window covers the
# output with its titlebar.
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

OUT="${1:-out/frame-double-click.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

# Window geometry is persisted per app id, and the test client always uses the
# same id. Without isolation a previous run's maximised geometry is restored
# and the injected clicks miss the titlebar. AURORA_SESSION_FILE is the
# compositor's own override for exactly this.
SESSION_TMP="$(mktemp -d /tmp/aurora-session.XXXXXX)"
export AURORA_SESSION_FILE="$SESSION_TMP/session.json"
export XDG_CONFIG_HOME="$SESSION_TMP/config"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"hide_dock_on_maximize":false,"hide_topbar_on_maximize":false}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"

SOCKET="wayland-double-click-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
COMP_PID=""

cleanup() {
    rm -rf "$SESSION_TMP"
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$CLIENT_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    --test-double-click \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
set +e
WAYLAND_DISPLAY="$SOCKET" timeout 12s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 22C58A \
    >"$CLIENT_LOG" 2>&1
set -e

wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Double-click test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$CLIENT_LOG" >&2
    exit 1
fi
if ! grep -q "toggling maximize.*maximize.*true" "$COMP_LOG"; then
    echo "Double-click test failed: titlebar double-click did not maximize" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# A maximised window now fills the *work area*, not the output: it starts at
# (88, 32) so the ribbon and the Dock stay visible (design-spec §7.3). Pixel
# (20,20) is therefore wallpaper — that is the fix, and asserting the old
# behaviour here would have kept the regression alive. The focused ring is one
# pixel *outside* the frame (y=31); the frame's own top row (y=32) is the
# neutral --glass-border. The client content starts at y=67, so (200,130) is
# inside the checkerboard, past the client's own 48 px header.
read -r r g b <<<"$(convert "$OUT" -format '%[fx:int(255*p{200,31}.r)] %[fx:int(255*p{200,31}.g)] %[fx:int(255*p{200,31}.b)]' info:)"
if (( g < r + 15 )); then
    echo "Double-click test failed: focus ring at 200,31 is $r,$g,$b, window is not maximized" >&2
    exit 1
fi
read -r br bg bb <<<"$(convert "$OUT" -format '%[fx:int(255*p{200,32}.r)] %[fx:int(255*p{200,32}.g)] %[fx:int(255*p{200,32}.b)]' info:)"
if (( br < 30 || br > 44 || bg < 36 || bg > 50 || bb < 40 || bb > 54 )); then
    echo "Double-click test failed: glass border at 200,32 is $br,$bg,$bb" >&2
    exit 1
fi
read -r cr cg cb <<<"$(convert "$OUT" -format '%[fx:int(255*p{200,130}.r)] %[fx:int(255*p{200,130}.g)] %[fx:int(255*p{200,130}.b)]' info:)"
if (( cg < 60 || cg < cr + 30 )); then
    echo "Double-click test failed: content at 200,130 is $cr,$cg,$cb, window is not maximized" >&2
    exit 1
fi
# And the reserved strips must still be wallpaper, not titlebar.
read -r wr wg wb <<<"$(convert "$OUT" -format '%[fx:int(255*p{20,20}.r)] %[fx:int(255*p{20,20}.g)] %[fx:int(255*p{20,20}.b)]' info:)"
if (( wr > 60 || wg > 60 || wb > 90 )); then
    echo "Double-click test failed: the ribbon/Dock strip at 20,20 is $wr,$wg,$wb, maximized window covers it" >&2
    exit 1
fi

echo "Double-click test passed: $OUT (ring=$r,$g,$b border=$br,$bg,$bb content=$cr,$cg,$cb reserved strip=$wr,$wg,$wb)"