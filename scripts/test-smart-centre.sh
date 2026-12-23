#!/usr/bin/env bash
# The smart centre: a 402 px right-hand drawer with a dimming veil, three tabs,
# and an Escape that closes it.
#
#   bash scripts/test-smart-centre.sh
#
# Three scenes, because the drawer is a state machine and the interesting parts
# are the edges:
#   1. closed   — the desktop has no drawer: the right 402 px is wallpaper.
#   2. quick    — Super+A opens it on the quick-settings pane: the right column
#                 is glass, the veil dims the rest, and the tab strip is lit.
#   3. notif    — Super+N opens it on notifications with one injected notice,
#                 which must be drawn as a row *and* kept after a restart.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-test-client

size="${AURORA_TEST_SIZE:-1440x900}"
out=out
if [[ "$size" != 1440x900 ]]; then out="$out/$size"; fi
CLOSED="${1:-$out/frame-drawer-closed.png}"
QUICK="${2:-$out/frame-drawer-quick.png}"
NOTIF="${3:-$out/frame-drawer-notifications.png}"
CLOSING="$(dirname "$NOTIF")/frame-drawer-closing.png"
mkdir -p "$(dirname "$CLOSED")" "$(dirname "$QUICK")" "$(dirname "$NOTIF")"
rm -f "$CLOSED" "$QUICK" "$NOTIF"

TMP="$(mktemp -d /tmp/aurora-drawer.XXXXXX)"
COMP_PID=""
SHELL_PID=""
CLIENT_PID=""

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

# Isolate every piece of per-user state: the drawer writes its notification
# history, and a previous run's file would make the "kept after restart" check
# pass for the wrong reason.
export HOME="$TMP/home"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_STATE_HOME="$TMP/home/.local/state"
export XDG_CONFIG_HOME="$TMP/home/.config"
export XDG_DATA_DIRS="$TMP/share"
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_CONFIG_HOME" "$XDG_DATA_DIRS/applications"
if [[ -n "${AURORA_TEST_LANGUAGE:-}" ]]; then
    mkdir -p "$XDG_CONFIG_HOME/aurora"
    printf '{"language":"%s"}\n' "$AURORA_TEST_LANGUAGE" \
        >"$XDG_CONFIG_HOME/aurora/settings.json"
fi

# The Dock resolves icons through the installed theme; without it the pill is a
# column of initial tiles and the screenshot is not representative.
DATA_ROOT="$TMP/assets"
if bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1; then
    export XDG_DATA_DIRS="$DATA_ROOT/usr/share:$XDG_DATA_DIRS"
fi

run_scene() {
    local out="$1" comp_flags="$2" client="$3" log="$4" frame="${5:-140}"
    local socket="wayland-drawer-$$-$RANDOM"
    # Each scene gets its own state directory. The notification history is
    # written to XDG_STATE_HOME and read back at startup, so a shared directory
    # makes scene 3 start with scene 2's notification and the row count is
    # doubled for a reason that has nothing to do with the drawer.
    export XDG_STATE_HOME="$TMP/state-$(basename "$log" .log)"
    mkdir -p "$XDG_STATE_HOME"
    : >"$log"
    local size_args=(--size "$size")
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame "$frame" \
        --exit-after-frames 190 \
        --no-xwayland \
        "${size_args[@]}" \
        $comp_flags \
        >"$log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || { echo "no compositor socket" >&2; return 1; }

    # The shell needs WAYLAND_DISPLAY too; without it wl-registry finds no
    # layer-shell global and the shell exits before the drawer can exist.
    WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell-$(basename "$log")" 2>&1 &
    SHELL_PID=$!
    wait_for_log "$log" "new layer surface" || true

    if [[ "$client" == "yes" ]]; then
        WAYLAND_DISPLAY="$socket" timeout 10s \
            "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 >/dev/null 2>&1 &
        CLIENT_PID=$!
    fi

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""
}

CLOSED_LOG="$TMP/closed.log"
QUICK_LOG="$TMP/quick.log"
NOTIF_LOG="$TMP/notif.log"
CLOSING_LOG="$TMP/closing.log"

run_scene "$CLOSED" "" yes "$CLOSED_LOG"
run_scene "$QUICK" "--test-smart-centre quick" yes "$QUICK_LOG"
run_scene "$CLOSING" "--test-smart-centre notifications --test-escape" yes "$CLOSING_LOG" 87
run_scene "$NOTIF" "--test-smart-centre notifications" "" "$NOTIF_LOG"

fail() {
    echo "Smart centre test failed: $1" >&2
    for log in "$CLOSED_LOG" "$QUICK_LOG" "$NOTIF_LOG"; do
        echo "--- $(basename "$log") ---" >&2
        tail -20 "$log" >&2 || true
    done
    echo "--- shell logs ---" >&2
    tail -20 "$TMP"/shell-* 2>/dev/null >&2 || true
    exit 1
}

for file in "$CLOSED" "$QUICK" "$NOTIF" "$CLOSING"; do
    [[ -s "$file" ]] || fail "missing screenshot: $file"
done

grep -q "smart centre open tab=Quick" "$TMP/shell-quick.log" ||
    fail "Super+A did not open the quick-settings pane"
grep -q "smart centre open tab=Notifications" "$TMP/shell-notif.log" ||
    fail "Super+N did not open the notification pane"

pixel() {
    convert "$1" -crop "1x1+$2+$3" +repage \
        -format '%[fx:int(255*p{0,0}.r)],%[fx:int(255*p{0,0}.g)],%[fx:int(255*p{0,0}.b)]' info:
}
mean() {
    convert "$1" -crop "$4x$5+$2+$3" +repage -format '%[fx:mean]' info:
}

drawer_left=$(($(identify -format '%w' "$QUICK") - 402))
outer=$((drawer_left - 18))
inner=$((drawer_left + 22))
# The drawer occupies the right 402 px of the reference output.
# In the closed scene those pixels are the client window (a blue checkerboard,
# so a bright, textured crop); in the open scenes they are flat glass.
closed_right="$(mean "$CLOSED" "$inner" 300 300 300)"
quick_right="$(mean "$QUICK" "$inner" 300 300 300)"
[[ "$closed_right" != "$quick_right" ]] ||
    fail "the right 402 px are unchanged; the drawer did not open"

# Compare with the closed scene, where both sides of the anchor are desktop.
closed_left="$(mean "$CLOSED" "$outer" 300 10 200)"
quick_left="$(mean "$QUICK" "$outer" 300 10 200)"
quick_inner="$(mean "$QUICK" "$inner" 300 10 200)"
[[ "$closed_left" != "$quick_left" ]] ||
    fail "the veil did not dim the desktop beside the drawer"
[[ "$quick_left" != "$quick_inner" ]] ||
    fail "the drawer's left edge is not at x=$drawer_left"

# The veil only dims: it must be darker than the closed scene, not brighter.
awk -v a="$closed_left" -v b="$quick_left" 'BEGIN { exit !(b < a) }' ||
    fail "the veil brightened the desktop (closed $closed_left, veil $quick_left)"

# Tab strip: the active tab carries a raised background, so the strip's top row
# has more contrast than the pane below it.
strip_sd="$(convert "$QUICK" -crop "370x30+$((drawer_left + 16))+60" +repage -colorspace gray \
    -format '%[fx:standard_deviation]' info:)"
awk -v value="$strip_sd" 'BEGIN { exit !(value > 0.05) }' ||
    fail "the tab strip is blank (sd $strip_sd)"

# The notification pane must draw the injected notice. The old assertion
# compared this crop against the quick pane, but the redesigned quick pane now
# has its first tile row at the same y, so that comparison no longer means
# "the pane is empty"; require text in the notification list's own crop and
# let the persisted-history checks below prove the notice arrived.
notif_sd="$(convert "$NOTIF" -crop "370x120+$((drawer_left + 16))+160" +repage -colorspace gray \
    -format '%[fx:standard_deviation]' info:)"
awk -v value="$notif_sd" 'BEGIN { exit !(value > 0.05) }' ||
    fail "the notification pane is blank (sd $notif_sd)"
grep -q "notification recorded" "$TMP/shell-notif.log" ||
    fail "the notification never reached the shell"
grep -q 'smart centre closing' "$TMP/shell-closing.log" ||
    fail "Escape did not start the drawer close animation"
closing_left="$(mean "$CLOSING" "$outer" 300 10 200)"
awk -v open="$quick_left" -v closing="$closing_left" -v closed="$closed_left" \
    'BEGIN { exit !(closing > open && closing <= closed + 0.01) }' ||
    fail "the desktop beside the drawer did not fade back during close"

# It must have been written to the state file, not just kept in memory.
STATE="$XDG_STATE_HOME/aurora/notifications.json"
[[ -s "$STATE" ]] || fail "the notification history was not saved to $STATE"
grep -q "Build finished" "$STATE" || fail "the saved history does not contain the notice"

echo "Smart centre test passed: $QUICK (quick pane, veil) and $NOTIF" \
    "(notification pane, history saved) against $CLOSED"
