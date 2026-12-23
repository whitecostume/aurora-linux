#!/usr/bin/env bash
# Window-frame opacity test over a 32 px checkerboard wallpaper.
#
# A window titlebar is an opaque design token (`--titlebar` #10191D), not a
# translucent Mica sheet: two 32 px cells under the same titlebar row must
# render exactly the same colour, and the checkerboard outside the window must
# keep its full high-frequency contrast. Shell-panel acrylic is a separate
# surface and is covered by scripts/test-acrylic.sh.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-mica-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-mica.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-mica-home.XXXXXX)"
SOCKET="wayland-mica-$$"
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
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    --test-mica-checker \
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
    echo "Mica test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

pixel() {
    local x="$1" y="$2"
    convert "$OUT" -format "%[fx:int(255*p{$x,$y}.r)] %[fx:int(255*p{$x,$y}.g)] %[fx:int(255*p{$x,$y}.b)]" info:
}

# Adjacent 32 px cells outside the window: the raw wallpaper is high contrast.
read -r wr wg wb <<<"$(pixel 100 700)"
read -r xr xg xb <<<"$(pixel 132 700)"
WALLPAPER_DIFF=$(( (wr - xr) * (wr - xr) + (wg - xg) * (wg - xg) + (wb - xb) * (wb - xb) ))

# Two 32 px cells under the titlebar (the first window lands at (96,96), so
# y=110 is inside the 34 px titlebar). Sample the gap between the title
# glyphs and the controls, including at the default 125% text size.
# An opaque #10191D must give identical
# pixels. A 28 % Mica bleed used to make these differ and pull both towards
# the wallpaper.
read -r mr mg mb <<<"$(pixel 300 110)"
read -r nr ng nb <<<"$(pixel 332 110)"
TITLE_DIFF=$(( (mr - nr) * (mr - nr) + (mg - ng) * (mg - ng) + (mb - nb) * (mb - nb) ))

if (( WALLPAPER_DIFF < 20000 )); then
    echo "Mica test failed: wallpaper is not the checkerboard ($wr,$wg,$wb vs $xr,$xg,$xb)" >&2
    exit 1
fi
if (( TITLE_DIFF != 0 )); then
    echo "Mica test failed: titlebar is not opaque ($mr,$mg,$mb vs $nr,$ng,$nb, diff=$TITLE_DIFF)" >&2
    exit 1
fi
# #10191D, within the renderer's 8-bit rounding.
if (( mr < 15 || mr > 18 || mg < 24 || mg > 27 || mb < 28 || mb > 31 )); then
    echo "Mica test failed: titlebar is $mr,$mg,$mb, not the opaque #10191D token" >&2
    exit 1
fi

# The frame border is the neutral --glass-border over --win, not a Mica tint.
# The first window lands at (96,96), so x=96 is the outer left border row.
read -r br bg bb <<<"$(pixel 96 110)"
if (( br < 30 || br > 44 || bg < 36 || bg > 50 || bb < 40 || bb > 54 )); then
    echo "Mica test failed: frame border is $br,$bg,$bb, not --glass-border" >&2
    exit 1
fi

echo "Mica test passed: $OUT (opaque titlebar rgb=$mr,$mg,$mb, wallpaper_diff=$WALLPAPER_DIFF)"
