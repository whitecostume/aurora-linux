#!/usr/bin/env bash
# Fullscreen hides the shell's chrome: the 32 px ribbon and the 62 px Dock fade
# out, a capsule appears at the top right, and the chrome's input regions go
# empty so the fullscreen app receives the pointer.
#
#   bash scripts/test-fullscreen-chrome.sh
#
# Three scenes:
#   1. windowed   — the ribbon and Dock are painted.
#   2. fullscreen — after the fade, the top band is the client's own header and
#                   the left band is the client's body: no chrome, no Dock.
#   3. exiting    — Escape leaves fullscreen and the chrome comes back, which is
#                   the half of the state machine that is easy to get wrong.
#
# The shell is a real process here, so the fade is driven by the same
# FullscreenChanged event the design's control chip depends on.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client

WINDOWED="${1:-out/frame-chrome-windowed.png}"
FULL="${2:-out/frame-chrome-fullscreen.png}"
WIDE="${FULL%.png}-wide.png"
EXITING="${3:-out/frame-chrome-exiting.png}"
LATE="${4:-out/frame-chrome-capsule-hidden.png}"
mkdir -p "$(dirname "$WINDOWED")" "$(dirname "$FULL")" "$(dirname "$EXITING")" \
    "$(dirname "$LATE")"
rm -f "$WINDOWED" "$FULL" "$WIDE" "$EXITING" "$LATE"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

# The Dock resolves its icons through the installed theme; without it every
# cell is an initial tile and the visual assertions below would not be
# representative of the image.
DATA_ROOT="$(mktemp -d /tmp/aurora-chrome-data.XXXXXX)"
bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1 || true
export XDG_DATA_DIRS="$DATA_ROOT/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

TMP="$(mktemp -d /tmp/aurora-chrome.XXXXXX)"
COMP_PID=""
SHELL_PID=""
CLIENT_PID=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP" "$DATA_ROOT"
    return 0
}
trap cleanup EXIT

# A colour no theme element uses, so a matching pixel can only be the client.
COLOR="1FC97A"

# Run one scene: compositor + shell + client, capture at the given frame.
#   $1 screenshot  $2 client flags  $3 extra compositor flags  $4 log
#   $5 screenshot frame (default 150) and $6 exit-after frame (default 200)
#
# `AURORA_CHIP_HOLD` is read from the environment, but `VAR=1 run_scene` does
# not export it into a shell *function* in bash — only into an external command.
# So it is a parameter that the function exports for the shell process it
# spawns, which is the process that actually reads it.
run_scene() {
    local out="$1" client_flags="$2" comp_flags="$3" log="$4"
    local shot="${5:-150}" exit_after="${6:-200}" hold="${7:-}"
    local socket="wayland-chrome-$$-$RANDOM"
    : >"$log"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$shot" \
        --exit-after-frames "$exit_after" \
        --no-xwayland \
        $comp_flags \
        >"$log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || { echo "no compositor socket" >&2; return 1; }

    # shellcheck disable=SC2086
    env WAYLAND_DISPLAY="$socket" ${hold:+AURORA_CHIP_HOLD=1} \
        "$CARGO_TARGET_DIR/debug/aurora-shell" \
        >"$TMP/shell-$(basename "$log")" 2>&1 &
    SHELL_PID=$!
    wait_for_log "$log" "new layer surface" || true

    # shellcheck disable=SC2086
    env WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-test-client" --color "$COLOR" $client_flags \
        >"$TMP/client-$(basename "$log")" 2>&1 &
    CLIENT_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""
}

WINDOWED_LOG="$TMP/windowed.log"
FULL_LOG="$TMP/fullscreen.log"
EXITING_LOG="$TMP/exiting.log"
LATE_LOG="$TMP/late.log"

run_scene "$WINDOWED" "" "" "$WINDOWED_LOG"
# The capsule's own idle timer would hide it before frame 150, so this scene
# pins it open to capture its layout. The hide timer is covered by the late
# scene below, which is the one that must *not* hold.
run_scene "$FULL" "--fullscreen" "" "$FULL_LOG" 150 200 hold
run_scene "$WIDE" "--fullscreen" "--size 1440x900" "$TMP/wide.log" 150 200 hold
# `--test-escape` injects Escape into whatever has keyboard focus. Coming out
# of fullscreen must not depend on the shell: F11/Escape are compositor
# shortcuts, so this exercises the real path.
run_scene "$EXITING" "--fullscreen" "--test-escape" "$EXITING_LOG"
# The capsule hides itself 3 s after the pointer last moved. At 60 Hz that is
# frame 180 after it opens; the capsule opens around frame 60, so capturing at
# 300 (5 s) is safely past it.
run_scene "$LATE" "--fullscreen" "" "$LATE_LOG" 300 360

fail() {
    echo "Fullscreen chrome test failed: $1" >&2
    for log in "$WINDOWED_LOG" "$FULL_LOG" "$TMP/wide.log" "$EXITING_LOG" "$LATE_LOG"; do
        echo "--- $(basename "$log") ---" >&2
        tail -25 "$log" >&2 || true
    done
    for shell_log in "$TMP"/shell-*; do
        [[ -f "$shell_log" ]] || continue
        echo "--- $(basename "$shell_log") ---" >&2
        tail -25 "$shell_log" >&2 || true
    done
    exit 1
}

for file in "$WINDOWED" "$FULL" "$WIDE" "$EXITING" "$LATE"; do
    [[ -s "$file" ]] || fail "missing screenshot: $file"
done

grep -q "fullscreen chip opened" "$TMP/shell-fullscreen.log" ||
    fail "the shell never created the fullscreen capsule"
grep -q "chrome input disabled" "$TMP/shell-fullscreen.log" ||
    fail "the shell left its input regions enabled while fullscreen"
grep -q "chrome input enabled" "$TMP/shell-exiting.log" ||
    fail "the shell did not restore its input regions on exit"

pixel() {
    convert "$1" -crop "1x1+$2+$3" +repage \
        -format '%[fx:int(255*p{0,0}.r)],%[fx:int(255*p{0,0}.g)],%[fx:int(255*p{0,0}.b)]' info:
}

is_client() {
    local value r g b
    value="$(pixel "$1" "$2" "$3")"
    IFS=, read -r r g b <<<"$value"
    (( g > 80 && g > r + 40 && g > b + 30 ))
}

# 1) Windowed: the ribbon band is dark chrome, not the client. The test client
#    paints its own dark 48 px header strip, so "is it dark" alone proves
#    nothing — compare against the fullscreen frame at the same point instead.
if is_client "$WINDOWED" 300 10; then
    fail "the windowed scene already covers the ribbon; the test is meaningless"
fi

# 2) Fullscreen: the client's own header now occupies y < 48, so the ribbon is
#    gone when the top band changed colour AND the Dock band belongs to the
#    client. Comparing the two frames is the only honest test: the client's
#    header is dark in both, but the ribbon is a different dark.
windowed_top="$(pixel "$WINDOWED" 300 10)"
full_top="$(pixel "$FULL" 300 10)"
[[ "$windowed_top" != "$full_top" ]] ||
    fail "the top band is identical to the windowed scene at (300,10);" \
        "the ribbon did not fade out"
# The fullscreen top band must be the client's header, i.e. a dark neutral with
# no accent and no glass tint.
IFS=, read -r r g b <<<"$full_top"
(( r < 60 && g < 60 && b < 70 )) ||
    fail "the fullscreen top band is not the client's header: $full_top"

# The Dock band is unambiguous: the client's green body, not a glass pill.
for point in "40 200" "40 320" "40 500"; do
    # shellcheck disable=SC2086
    set -- $point
    is_client "$FULL" "$1" "$2" ||
        fail "fullscreen still shows the Dock at ($1,$2)"
done

# The capsule is at the top right: a light chip over the client's dark header.
# Its title text makes the chip brighter than the header beside it.
for file in "$FULL" "$WIDE"; do
    width="$(identify -format %w "$file")"
    chip_centre="$(pixel "$file" "$((width - 130))" 16)"
    header_plain="$(pixel "$file" 700 16)"
    [[ "$chip_centre" != "$header_plain" ]] ||
        fail "the fullscreen capsule is missing at the top right in $file"
    is_client "$file" 40 200 || fail "fullscreen still shows the Dock in $file"
done

# And it must disappear on its own: the design hides it three seconds after the
# pointer last moves, so a scene captured at 5 s must no longer show it. The
# message comes from the *shell*, not the compositor, so it is read from the
# shell's own log — `$LATE_LOG` is the compositor's.
grep -q "fullscreen chip hidden" "$TMP/shell-late.log" ||
    fail "the capsule never hid (no 'fullscreen chip hidden' in the late scene)"
late_chip="$(pixel "$LATE" 1150 16)"
late_header="$(pixel "$LATE" 700 16)"
[[ "$late_chip" == "$late_header" ]] ||
    fail "the capsule is still painted at 5 s ($late_chip vs header $late_header)"

# 3) Exiting: the ribbon and Dock are back. Same points as the windowed scene.
if is_client "$EXITING" 300 10; then
    fail "the ribbon did not come back after Escape"
fi
if is_client "$EXITING" 40 200; then
    fail "the Dock did not come back after Escape"
fi
grep -q "toggling fullscreen" "$EXITING_LOG" ||
    fail "Escape never reached the fullscreen toggle"

echo "Fullscreen chrome test passed: $FULL (chrome hidden, capsule shown)," \
    "$EXITING (chrome restored) and $LATE (capsule auto-hidden) against $WINDOWED"
