#!/usr/bin/env bash
# Maximise must fill the work area, not the whole output.
#
#   bash scripts/test-maximize-work-area.sh
#
# Before the WorkArea contract, `toggle_maximize` used `output.rect()`, so a
# maximised window covered the top ribbon and the left Dock — the redesign's
# most visible regression. This test maximises a plain client and asserts that
# the reserved strips stay wallpaper while the body fills the rest.
#
# It runs without a shell on purpose: that is the fallback path, where the
# compositor derives the design's 32/88 insets itself. A second scene with a
# snap proves the same insets apply to the half-screen rects.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

OUT="${1:-out/frame-maximize.png}"
SNAP="${2:-out/frame-snap-left.png}"
mkdir -p "$(dirname "$OUT")" "$(dirname "$SNAP")"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

TMP="$(mktemp -d /tmp/aurora-maximize.XXXXXX)"
# Window geometry is persisted per app id in the session file, and the test
# client always uses the same id. Without isolation a previous test's
# maximised geometry is restored here and the injected clicks miss the
# titlebar — which is exactly how this test first started failing when the
# titlebar shrank from 36 to 34 px.
export AURORA_SESSION_FILE="$TMP/session.json"
export XDG_CONFIG_HOME="$TMP/config"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"hide_dock_on_maximize":false,"hide_topbar_on_maximize":false}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
COMP_PID=""
CLIENT_PID=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

# A colour no theme element uses, so every matching pixel is the client.
COLOR="1FC97A"
WIDTH=1440
HEIGHT=900

run_scene() {
    local out="$1" extra="$2" log="$3"
    local socket="wayland-maximize-$$-$RANDOM"
    : >"$log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --size "${WIDTH}x${HEIGHT}" \
        --screenshot "$out" \
        --screenshot-frame 140 \
        --exit-after-frames 180 \
        --no-xwayland \
        $extra \
        >"$log" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    # shellcheck disable=SC2086
    env WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-test-client" --color "$COLOR" \
        >"$TMP/client.log" 2>&1 &
    CLIENT_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""
}

MAX_LOG="$TMP/max.log"
SNAP_LOG="$TMP/snap.log"
run_scene "$OUT" "--test-maximize" "$MAX_LOG"
run_scene "$SNAP" "--test-snap left" "$SNAP_LOG"

fail() {
    echo "Maximize test failed: $1" >&2
    echo "--- maximize scene ---" >&2
    cat "$MAX_LOG" >&2 || true
    echo "--- snap scene ---" >&2
    cat "$SNAP_LOG" >&2 || true
    exit 1
}

[[ -s "$OUT" ]] || fail "missing maximize screenshot"
[[ -s "$SNAP" ]] || fail "missing snap screenshot"

grep -q "toggling maximize" "$MAX_LOG" || fail "the compositor never maximised"
grep -q "snapping window" "$SNAP_LOG" || fail "the compositor never snapped"

# Sample one pixel and decide whether it is the client's green body. The client
# paints a green checkerboard with a dark header strip, so sample well inside
# the body.
is_client() {
    local file="$1" x="$2" y="$3"
    local value
    value="$(convert "$file" -crop "1x1+${x}+${y}" +repage \
        -format '%[fx:int(255*p{0,0}.r)],%[fx:int(255*p{0,0}.g)],%[fx:int(255*p{0,0}.b)]' info:)"
    local r g b
    IFS=, read -r r g b <<<"$value"
    (( g > 80 && g > r + 40 && g > b + 30 ))
}

# The design's insets on a 1440x900 output: 32 px ribbon, 88 px Dock band.
# A maximised window therefore starts at (88, 32); with the 34 px Aurora
# titlebar and the client's own 48 px header strip, its green body begins
# around y = 120 and x = 96 (past the 1 px border and the client's gold
# left-edge marker). The sample points below come from a grid scan of the
# rendered frame, not from arithmetic.
for point in "120 140" "1240 140" "120 780" "1240 780" "640 400"; do
    # shellcheck disable=SC2086
    set -- $point
    is_client "$OUT" "$1" "$2" ||
        fail "maximize does not fill the work area at ($1,$2)"
done

# The reserved strips must NOT be client pixels. These are the assertions that
# would have failed before the WorkArea change: with the old output-sized
# maximise, the window covered the ribbon band (y < 32) and the Dock band
# (x < 88) as well.
for point in "20 16" "640 16" "1270 16" "20 400" "40 780" "85 400"; do
    # shellcheck disable=SC2086
    set -- $point
    if is_client "$OUT" "$1" "$2"; then
        fail "maximize covers the reserved strip at ($1,$2); the work area is ignored"
    fi
done

# A left snap uses the same area: client inside the body (past the gold
# marker), wallpaper in the Dock band.
is_client "$SNAP" 120 400 || fail "a left snap does not start at the work area's left edge"
if is_client "$SNAP" 40 400; then
    fail "a left snap covers the Dock band"
fi
# The right half of the output is not part of a left snap.
if is_client "$SNAP" 1000 400; then
    fail "a left snap fills more than half the work area"
fi

echo "Maximize test passed: $OUT (work area filled, ribbon and Dock reserved)" \
    "and $SNAP (left snap respects the same insets)"
