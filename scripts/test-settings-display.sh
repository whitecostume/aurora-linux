#!/usr/bin/env bash
# Settings: the Display tab lists the outputs the compositor advertises and
# draws an arrangement map. Run the compositor with two outputs so the map has
# something to lay out.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-settings

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-settings-display.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-settings-home.XXXXXX)"
COMP_PID=""
SET_PID=""
COMP_LOG="$(mktemp)"

cleanup() {
    [[ -n "$SET_PID" ]] && kill "$SET_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG"
    return 0
}
trap cleanup EXIT

SOCKET="wayland-display-$$-$RANDOM"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 150 \
    --exit-after-frames 260 \
    --test-place 95,43 \
    --size 1280x800 \
    --output "640x480+1280+0" \
    --no-xwayland \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.6
WAYLAND_DISPLAY="$SOCKET" env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$CARGO_TARGET_DIR/debug/aurora-settings" --display \
    >/dev/null 2>&1 &
SET_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SET_PID" 2>/dev/null || true
wait "$SET_PID" 2>/dev/null || true
SET_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Display settings test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
if ! grep -q "mapped window" "$COMP_LOG"; then
    echo "Display settings test failed: the settings window never mapped" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# The tab content sits in the card area. Ink is light text on the page's
# surface, and the monitor preview is a tinted panel.
#
# Sample the content column and the monitor preview in the standard frame.
count_ink() {
    convert "$1" -crop 790x530+365+155 +repage -format %c histogram:info:- \
        | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0; if (r+g+b > 300) n += $1+0 }
            END { print n+0 }'
}
# The preview is the design's `.monitor`: an 18 % accent-to-info wash over the
# window surface. Counting "the accent hue" would pin the test to mint; what
# the preview actually is, is a large region that is not the window's own
# #0C1216, so the test counts pixels that differ from it. That holds for all
# four accents and for both themes.
count_preview() {
    convert "$1" -crop 760x125+380+233 +repage -format %c histogram:info:- \
        | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if ((r-12)*(r-12) + (g-18)*(g-18) + (b-22)*(b-22) > 144) n += $1+0 }
            END { print n+0 }'
}

ink="$(count_ink "$OUT")"
preview="$(count_preview "$OUT")"
(( ink > 2000 )) || {
    echo "Display settings test failed: the tab has no readable text ($ink px)" >&2
    exit 1
}
(( preview > 9000 )) || {
    echo "Display settings test failed: no monitor preview drawn ($preview px)" >&2
    exit 1
}

echo "Display settings test passed: $OUT (ink=$ink preview=$preview)"
