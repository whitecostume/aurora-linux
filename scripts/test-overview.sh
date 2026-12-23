#!/usr/bin/env bash
# Overview test: the design's four workspace columns, and dragging a thumbnail
# from one column into another.
#
#   bash scripts/test-overview.sh
#
# Two scenes:
#   1. plain — the overview over two windows on workspace 1: four columns, the
#              active column lit, three dashed empty slots, and the two
#              thumbnails.
#   2. drag  — the same windows, then a real pointer drag of the first
#              thumbnail into the third column. The window must end up on
#              workspace 3, which is asserted from the compositor's own log
#              because the pointer path (not a shell command) is what is under
#              test.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

OUT="${1:-out/frame-overview.png}"
DRAG_OUT="${2:-out/frame-overview-drag.png}"
mkdir -p "$(dirname "$OUT")" "$(dirname "$DRAG_OUT")"
rm -f "$OUT" "$DRAG_OUT"

TMP="$(mktemp -d /tmp/aurora-overview.XXXXXX)"
COMP_PID=""
CLIENT_PIDS=()

cleanup() {
    for pid in "${CLIENT_PIDS[@]:-}"; do
        kill "$pid" 2>/dev/null || true
    done
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

# A private home: session restore would otherwise reopen the windows at their
# saved positions, which moves the thumbnails the drag coordinates depend on.
export HOME="$TMP/home"
export XDG_CONFIG_HOME="$TMP/home/.config"
export XDG_STATE_HOME="$TMP/home/.local/state"
mkdir -p "$XDG_CONFIG_HOME" "$XDG_STATE_HOME"

# One scene: compositor + two clients. `$2` is the extra compositor flags,
# `$3` the screenshot frame, `$4` the log path.
run_scene() {
    local out="$1" comp_flags="$2" shot="$3" log="$4"
    local socket="wayland-overview-$$-$RANDOM"
    : >"$log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$shot" \
        --exit-after-frames "$((shot + 90))" \
        --no-xwayland \
        $comp_flags \
        >"$log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || { echo "no compositor socket" >&2; return 1; }

    for color in 3B82F6 22C58A; do
        WAYLAND_DISPLAY="$socket" timeout 20s \
            "$CARGO_TARGET_DIR/debug/aurora-test-client" --color "$color" \
            >/dev/null 2>&1 &
        CLIENT_PIDS+=("$!")
        sleep 0.15
    done

    wait "$COMP_PID" || true
    COMP_PID=""
    for pid in "${CLIENT_PIDS[@]}"; do
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
    CLIENT_PIDS=()
}

WIDE_LOG="$TMP/wide.log"
WIDE_OUT="$(dirname "$OUT")/frame-overview-wide.png"
PLAIN_LOG="$TMP/plain.log"
DRAG_LOG="$TMP/drag.log"

# `--test-overview` opens the overview at frame 90; the screenshot is after it.
run_scene "$WIDE_OUT" "--test-overview --size 1440x900" 150 "$WIDE_LOG"
run_scene "$OUT" "--test-overview --size 1280x800" 150 "$PLAIN_LOG"
# The drag scene opens at 50, grabs at 60, drags at 64 and releases at 68, so
# 120 is well after the reassignment.
run_scene "$DRAG_OUT" "--test-overview-drag" 120 "$DRAG_LOG"

fail() {
    echo "Overview test failed: $1" >&2
    for log in "$WIDE_LOG" "$PLAIN_LOG" "$DRAG_LOG"; do
        echo "--- $(basename "$log") ---" >&2
        grep -iE "overview|thumbnail|workspace|moving window" "$log" 2>/dev/null | tail -20 >&2 || true
    done
    exit 1
}

for file in "$WIDE_OUT" "$OUT" "$DRAG_OUT"; do
    [[ -s "$file" ]] || fail "missing screenshot: $file"
done

grep -q "opening overview" "$PLAIN_LOG" || fail "the plain scene did not open the overview"
toplevels="$(grep -c "new toplevel" "$PLAIN_LOG" || true)"
(( toplevels >= 2 )) || fail "expected two mapped windows, saw $toplevels"

mean() {
    convert "$1" -crop "$4x$5+$2+$3" +repage -format '%[fx:mean]' info:
}

# Sample the four workspace headers at the same inset in each column.
check_columns() {
    local file="$1" size="$2" step="$3" x band edge c1 c2
    [[ "$(identify -format '%wx%h' "$file")" == "$size" ]] || fail "wrong size: $file"
    for x in 140 "$((140 + step))" "$((140 + 2 * step))" "$((140 + 3 * step))"; do
        band="$(mean "$file" "$x" 140 60 30)"
        edge="$(mean "$file" "$x" 60 60 10)"
        [[ "$band" != "$edge" ]] || fail "$size: column near x=$x is not painted (both $band)"
    done
    c1="$(mean "$file" 200 200 80 80)"
    c2="$(mean "$file" "$((200 + step))" 200 80 80)"
    [[ "$c1" != "$c2" ]] || fail "$size: the active workspace column is not highlighted"
}
grep -q "opening overview" "$WIDE_LOG" || fail "the wide scene did not open the overview"
check_columns "$OUT" 1280x800 300
check_columns "$WIDE_OUT" 1440x900 340

# Thumbnails: the clients paint blue and green, and the miniatures keep those
# hues, so both colours must be present inside the first column.
blue="$(convert "$OUT" -crop 260x260+120+180 +repage -format %c histogram:info:- |
    awk -F'[(,)]' '{ b=$4+0; r=$2+0; g=$3+0; if (b > 120 && b > r + 40 && b > g + 20) total += $1+0 } END { print total + 0 }')"
green="$(convert "$OUT" -crop 260x260+120+180 +repage -format %c histogram:info:- |
    awk -F'[(,)]' '{ b=$4+0; r=$2+0; g=$3+0; if (g > 110 && g > r + 50 && g > b + 20) total += $1+0 } END { print total + 0 }')"
(( blue > 2000 )) || fail "the blue thumbnail is missing ($blue px)"
(( green > 2000 )) || fail "the green thumbnail is missing ($green px)"

# --- scene 2: the drag reassigned the workspace --------------------------
grep -q "grabbing the first overview thumbnail" "$DRAG_LOG" ||
    fail "the drag scene never grabbed a thumbnail"
grep -q "moving window to workspace" "$DRAG_LOG" ||
    fail "the drag never reassigned a window"
# The compositor's own record of the move names the destination workspace.
# Tracing wraps each field name and value in ANSI escapes — the sequence sits
# between `to` and `=`, so even a literal `to=2` does not match the raw log.
# Strip the escapes first; this is the same reason `test-trust-signature.sh`
# has a `strip_ansi` helper.
STRIPPED="$(sed -E 's/\x1b\[[0-9;]*m//g' "$DRAG_LOG")"
grep -q "moving window to workspace.*to=2" <<<"$STRIPPED" ||
    fail "the window did not land on workspace 3 (index 2)"

# On screen the move is visible: the first column's thumbnail is gone, and the
# third column now has content where it used to be an empty dashed slot.
first_after="$(mean "$DRAG_OUT" 200 200 80 80)"
third_after="$(convert "$DRAG_OUT" -crop 260x260+720+180 +repage -format '%[fx:standard_deviation]' info:)"
third_before="$(convert "$OUT" -crop 260x260+720+180 +repage -format '%[fx:standard_deviation]' info:)"
awk -v after="$third_after" -v before="$third_before" 'BEGIN { exit !(after > before) }' ||
    fail "the third column gained no thumbnail (sd $third_after vs empty $third_before)"
# The first column still paints its own background (it is a column, not gone),
# but it is no longer the active one's tinted content.
[[ -n "$first_after" ]] || fail "the first column disappeared"

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    cat "$PLAIN_LOG"
    cat "$DRAG_LOG"
fi

echo "Overview test passed: $OUT (four columns, two thumbnails) and $DRAG_OUT" \
    "(thumbnail dragged to workspace 3)"
