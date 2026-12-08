#!/usr/bin/env bash
# Fullscreen toplevel: a client that asks for fullscreen must receive the
# `fullscreen` xdg_toplevel state and cover the entire output with no Aurora
# titlebar, border or resize margin. Leaving fullscreen must restore the
# decorated geometry.
#
# Scene 1 (`--fullscreen`): the test client's colour must reach all four
# output corners. The compositor's titlebar is a different colour, so a
# decorated window would leave the titlebar strip at the top.
# Scene 2 (normal window): the control scene proves the corner pixels are
# *not* the client colour when the window is a plain 800x520 toplevel, so
# scene 1 is not passing by accident.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-test-client

FULL="${1:-out/frame-fullscreen.png}"
WINDOWED="${2:-out/frame-windowed.png}"
mkdir -p "$(dirname "$FULL")" "$(dirname "$WINDOWED")"
rm -f "$FULL" "$WINDOWED"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

TMP="$(mktemp -d /tmp/aurora-fullscreen.XXXXXX)"
COMP_PID=""
CLIENT_PID=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

# A colour no theme element uses, so every matching pixel must be the client.
COLOR="1FC97A"

run_scene() {
    local out="$1" extra="$2" log="$3"
    local socket="wayland-fullscreen-$$-$RANDOM"
    : >"$log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 90 \
        --exit-after-frames 130 \
        --no-xwayland \
        >"$log" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    # shellcheck disable=SC2086
    env WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-test-client" --color "$COLOR" $extra \
        >"$TMP/client-$extra.log" 2>&1 &
    CLIENT_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""
}

FULL_LOG="$TMP/full.log"
WINDOWED_LOG="$TMP/windowed.log"
run_scene "$FULL" "--fullscreen" "$FULL_LOG"
run_scene "$WINDOWED" "" "$WINDOWED_LOG"

fail() {
    echo "Fullscreen test failed: $1" >&2
    echo "--- fullscreen scene ---" >&2
    cat "$FULL_LOG" >&2 || true
    echo "--- windowed scene ---" >&2
    cat "$WINDOWED_LOG" >&2 || true
    exit 1
}

[[ -s "$FULL" ]] || fail "missing fullscreen screenshot"
[[ -s "$WINDOWED" ]] || fail "missing windowed screenshot"

grep -q "toggling fullscreen" "$FULL_LOG" || fail "the compositor never entered fullscreen"
grep -q "toggling fullscreen" "$WINDOWED_LOG" && fail "a plain window was treated as fullscreen"

# The client paints a green checkerboard with a 48 px dark header strip and a
# lighter card in the middle, so the sample points avoid both: body pixels are
# green-dominant, wallpaper and header are blue-grey.
is_client() {
    local file="$1" x="$2" y="$3"
    local value
    value="$(convert "$file" -crop "1x1+${x}+${y}" +repage \
        -format '%[fx:int(255*p{0,0}.r)],%[fx:int(255*p{0,0}.g)],%[fx:int(255*p{0,0}.b)]' info:)"
    local r g b
    IFS=, read -r r g b <<<"$value"
    (( g > 80 && g > r + 40 && g > b + 30 ))
}

# The fullscreen window must reach every corner of the 1280x800 desktop. y=60
# is below the client's own header strip; x=12 is right of its gold marker.
for point in "12 60" "1260 60" "12 780" "1260 780" "640 400"; do
    # shellcheck disable=SC2086
    set -- $point
    is_client "$FULL" "$1" "$2" || fail "fullscreen does not cover ($1,$2)"
done

# The same points are wallpaper in the windowed scene, so the corner test
# above can only pass when the window really is fullscreen.
for point in "12 60" "1260 60" "12 780" "1260 780"; do
    # shellcheck disable=SC2086
    set -- $point
    if is_client "$WINDOWED" "$1" "$2"; then
        fail "a plain window already covers ($1,$2); the corner check is meaningless"
    fi
done

# The titlebar must be gone. A decorated window at the output origin shifts its
# content down by TITLEBAR_HEIGHT, so the y=60 sample would land inside the
# client's own dark header strip (y<48 locally) instead of its green body; the
# windowed scene proves the same points are wallpaper there.

echo "Fullscreen test passed: $FULL (client pixels at all four corners) and $WINDOWED (windowed for contrast)"
