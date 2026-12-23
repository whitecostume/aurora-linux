#!/usr/bin/env bash
# MPRIS media card end to end.
#
#   bash scripts/test-mpris.sh
#
# One private session bus, a fake MPRIS player, and the real shell and lock
# clients:
#
#   1. empty    — no player: the quick-settings card keeps the design's empty
#                 state, and the lock card says no player.
#   2. quick    — a Playing player and a Stopped one: the Playing one wins, its
#                 title/artist/album and file:// cover are painted.
#   3. play     — clicking the card's play button reaches the player, and the
#                 re-poll flips the card to Paused.
#   4. next     — clicking next advances the player, and the card follows the
#                 new title.
#   5. lock     — the lock card shows the same track while the session is
#                 locked.
#   6. lock-play — a click on the lock card's play button reaches the player.
#
# What it cannot prove: that a real player (Spotify, VLC) implements MPRIS
# correctly. That is the player's contract; this test proves Aurora's side of
# it, including the metadata dictionary shape and the transport calls.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-lock -p aurora-mpris

if ! command -v dbus-daemon >/dev/null 2>&1; then
    echo "MPRIS test needs dbus-daemon" >&2
    exit 1
fi
if ! command -v convert >/dev/null 2>&1; then
    echo "MPRIS test needs ImageMagick convert" >&2
    exit 1
fi

EMPTY="${1:-out/frame-mpris-empty.png}"
QUICK="${2:-out/frame-mpris-quick.png}"
QUICK_SMALL="${QUICK%.png}-small.png"
PLAY="${3:-out/frame-mpris-play.png}"
NEXT="${4:-out/frame-mpris-next.png}"
LOCK_EMPTY="${5:-out/frame-mpris-lock-empty.png}"
LOCK="${6:-out/frame-mpris-lock.png}"
LOCK_PLAY="${7:-out/frame-mpris-lock-play.png}"
NOART="${8:-out/frame-mpris-noart.png}"
mkdir -p "$(dirname "$EMPTY")" "$(dirname "$QUICK")" "$(dirname "$PLAY")" \
    "$(dirname "$NEXT")" "$(dirname "$LOCK_EMPTY")" "$(dirname "$LOCK")" \
    "$(dirname "$LOCK_PLAY")" "$(dirname "$NOART")"
rm -f "$EMPTY" "$QUICK" "$QUICK_SMALL" "$PLAY" "$NEXT" "$LOCK_EMPTY" "$LOCK" "$LOCK_PLAY" "$NOART"

TMP="$(mktemp -d /tmp/aurora-mpris.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime"
mkdir -m 700 "$XDG_RUNTIME_DIR"
COMP_PID=""
SHELL_PID=""
MOCK_PIDS=()
DAEMON_PID=""

cleanup() {
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    for pid in "${MOCK_PIDS[@]:-}"; do
        [[ -n "$pid" ]] && kill "$pid" 2>/dev/null || true
    done
    [[ -n "$DAEMON_PID" ]] && kill "$DAEMON_PID" 2>/dev/null || true
    # A leaked lock client can keep the next scene waiting on its socket.
    pkill -f "$CARGO_TARGET_DIR/debug/aurora-lock" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "MPRIS test failed: $1" >&2
    echo "--- daemon ---" >&2
    tail -20 "$TMP/daemon.log" 2>/dev/null || true
    echo "--- mock player ---" >&2
    tail -30 "$TMP/mock.log" 2>/dev/null || true
    echo "--- compositor ---" >&2
    tail -n 30 "$TMP"/comp-*.log 2>/dev/null || true
    echo "--- shell/lock ---" >&2
    tail -n 40 "$TMP"/shell-*.log 2>/dev/null || true
    exit 1
}

# ---- private session bus --------------------------------------------------
cat >"$TMP/session.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$TMP/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_type="method_call"/>
    <allow send_type="signal"/>
    <allow send_type="method_return"/>
    <allow send_type="error"/>
    <allow receive_type="method_call"/>
    <allow receive_type="signal"/>
    <allow receive_type="method_return"/>
    <allow receive_type="error"/>
    <allow eavesdrop="true"/>
  </policy>
</busconfig>
EOF
dbus-daemon --config-file="$TMP/session.conf" --nofork >"$TMP/daemon.log" 2>&1 &
DAEMON_PID=$!
for _ in $(seq 1 50); do
    [[ -S "$TMP/bus" ]] && break
    sleep 0.1
done
[[ -S "$TMP/bus" ]] || fail "the private bus did not come up"
BUS="unix:path=$TMP/bus"

# The installed Aurora theme supplies the lock card's transport glyphs and the
# shell's Dock icons. Without it the card would be text-only for the wrong
# reason and the screenshot would not be representative.
DATA_ROOT="$TMP/assets"
bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1 ||
    fail "install-assets.sh could not build the icon theme"
export XDG_DATA_DIRS="$DATA_ROOT/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

# A magenta cover is not a colour the gradient placeholder contains, so a
# pixel check distinguishes "decoded the file" from "drew the fallback".
ART="$TMP/art.png"
convert -size 34x34 xc:'#FF00AA' "$ART"
ART_URL="file://$ART"
: >"$TMP/mock.log"

# ---- scenes ---------------------------------------------------------------
run_shell_scene() {
    local name="$1" out="$2" click="$3" log="$TMP/shell-$1.log"
    local socket="wayland-mpris-$$-$RANDOM"
    local home="$TMP/home-$name"
    mkdir -p "$home/.config" "$home/.local/state" "$home/.local/share"
    mkdir -p "$home/.config/aurora"
    printf '{"text_size":100}\n' >"$home/.config/aurora/settings.json"
    : >"$log"
    local args=(
        --backend headless
        --socket "$socket"
        --screenshot "$out"
        --screenshot-frame 140
        --exit-after-frames 190
        --no-xwayland
        --size "${4:-1440x900}"
    )
    [[ -n "$click" ]] && args+=(--test-click "$click")
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" "${args[@]}" \
        >"$TMP/comp-$name.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "the compositor never listened ($name)"
    # `AURORA_DRAWER_TAB` is the debug-only hook that opens the drawer before
    # the first frame. The compositor's `--test-click` presses at frame 55,
    # which is too early for a drawer opened by a frame-40 IPC event but well
    # after this one has settled.
    env HOME="$home" XDG_CONFIG_HOME="$home/.config" \
        XDG_STATE_HOME="$home/.local/state" XDG_DATA_HOME="$home/.local/share" \
        WAYLAND_DISPLAY="$socket" DBUS_SESSION_BUS_ADDRESS="$BUS" \
        AURORA_MPRIS_BUS="$BUS" AURORA_DRAWER_TAB=quick \
        RUST_LOG=aurora_shell=info \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >>"$log" 2>&1 &
    SHELL_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
}

run_lock_scene() {
    local name="$1" out="$2" click="$3" log="$TMP/shell-$1.log"
    local socket="wayland-mpris-lock-$$-$RANDOM"
    local home="$TMP/home-$name"
    mkdir -p "$home/.config" "$home/.local/state" "$home/.local/share"
    mkdir -p "$home/.config/aurora"
    printf '{"text_size":100}\n' >"$home/.config/aurora/settings.json"
    : >"$log"
    local args=(
        --backend headless
        --socket "$socket"
        --screenshot "$out"
        --screenshot-frame 90
        --exit-after-frames 170
        --no-xwayland
        --size 1440x900
        --test-lock
    )
    [[ -n "$click" ]] && args+=(--test-click "$click")
    env HOME="$home" XDG_CONFIG_HOME="$home/.config" \
        XDG_STATE_HOME="$home/.local/state" XDG_DATA_HOME="$home/.local/share" \
        DBUS_SESSION_BUS_ADDRESS="$BUS" AURORA_MPRIS_BUS="$BUS" AURORA_LOCK_DEV_PASSWORD=demo \
        RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" "${args[@]}" \
        >"$TMP/comp-$name.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "the compositor never listened ($name)"
    env HOME="$home" XDG_CONFIG_HOME="$home/.config" \
        XDG_STATE_HOME="$home/.local/state" XDG_DATA_HOME="$home/.local/share" \
        WAYLAND_DISPLAY="$socket" DBUS_SESSION_BUS_ADDRESS="$BUS" \
        AURORA_MPRIS_BUS="$BUS" AURORA_LOCK_DEV_PASSWORD=demo \
        RUST_LOG=aurora_shell=info \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >>"$log" 2>&1 &
    SHELL_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    pkill -f "$CARGO_TARGET_DIR/debug/aurora-lock" 2>/dev/null || true
    sleep 0.2
}

start_mock() {
    local name="$1" status="$2" title="$3" art="${4-$ART_URL}"
    env AURORA_MPRIS_MOCK_NAME="$name" \
        AURORA_MPRIS_MOCK_STATUS="$status" \
        AURORA_MPRIS_MOCK_TITLE="$title" \
        AURORA_MPRIS_MOCK_ARTIST="Aurora Sessions" \
        AURORA_MPRIS_MOCK_ALBUM="Aurora Sessions" \
        AURORA_MPRIS_MOCK_ART="$art" \
        "$CARGO_TARGET_DIR/debug/aurora-mpris-mock" "$BUS" >>"$TMP/mock.log" 2>&1 &
    MOCK_PIDS+=("$!")
}

pixel() {
    convert "$1" -crop "1x1+$2+$3" +repage \
        -format '%[fx:int(255*p{0,0}.r)],%[fx:int(255*p{0,0}.g)],%[fx:int(255*p{0,0}.b)]' info:
}

crop_diff() {
    local a="$1" b="$2" size="$3"
    local left right
    left="$(mktemp "$TMP/crop-a.XXXXXX")"
    right="$(mktemp "$TMP/crop-b.XXXXXX")"
    convert "$a" -crop "$size" +repage "$left"
    convert "$b" -crop "$size" +repage "$right"
    local diff
    diff="$(compare -metric AE "$left" "$right" null: 2>&1 || true)"
    diff="${diff%% *}"
    rm -f "$left" "$right"
    if [[ "$diff" =~ ^[0-9]+$ ]]; then
        printf '%s' "$diff"
    else
        printf '0'
    fi
}

# 1) No player at all: the empty card survives on both surfaces.
run_shell_scene empty "$EMPTY" ""
run_lock_scene lock-empty "$LOCK_EMPTY" ""
grep -q "media card: none" "$TMP/shell-empty.log" ||
    fail "the quick-settings card did not report the empty state"
grep -q "media card: none" "$TMP/comp-lock-empty.log" ||
    fail "the lock card did not report the empty state"

# 1b) A playing player with no cover: the `.album` gradient placeholder, with
# its inset highlight and radial sheen, must be what the card paints.
start_mock noart Playing "Glass Horizon" ""
for _ in $(seq 1 50); do
    grep -q "ready name=org.mpris.MediaPlayer2.noart " "$TMP/mock.log" && break
    sleep 0.1
done
run_shell_scene noart "$NOART" ""
grep -q 'media card: player=org.mpris.MediaPlayer2.noart status=Playing' \
    "$TMP/shell-noart.log" || fail "the no-cover scene did not show the player"
if grep -q "media art loaded" "$TMP/shell-noart.log"; then
    fail "the no-cover scene decoded an image"
fi
# The 54 px `.media-card` starts at y=315 in the 1440×900 quick-settings
# baseline. Sample the album and click the transport row at its centre.
media_center_y=342
noart_pixel="$(pixel "$NOART" 1081 "$media_center_y")"
IFS=, read -r nr ng nb <<<"$noart_pixel"
(( ng > 50 && nb > 100 )) ||
    fail "the album placeholder is not the designed gradient ($noart_pixel)"
NOART_PID="${MOCK_PIDS[-1]}"
kill "$NOART_PID" 2>/dev/null || true
wait "$NOART_PID" 2>/dev/null || true
sleep 0.2

# 2) A Playing player and a Stopped one. The Playing one must win.
start_mock mock2 Stopped "Stopped Track"
start_mock mock Playing "Glass Horizon"
for _ in $(seq 1 50); do
    grep -q "ready name=org.mpris.MediaPlayer2.mock " "$TMP/mock.log" &&
        grep -q "ready name=org.mpris.MediaPlayer2.mock2 " "$TMP/mock.log" && break
    sleep 0.1
done
grep -q "ready name=org.mpris.MediaPlayer2.mock " "$TMP/mock.log" ||
    fail "the Playing mock player did not start"
grep -q "ready name=org.mpris.MediaPlayer2.mock2 " "$TMP/mock.log" ||
    fail "the Stopped mock player did not start"

run_shell_scene quick "$QUICK" ""
grep -q 'media card: player=org.mpris.MediaPlayer2.mock status=Playing title="Glass Horizon"' \
    "$TMP/shell-quick.log" || fail "the quick card did not select the Playing player"
if grep -q "Stopped Track" "$TMP/shell-quick.log"; then
    fail "the quick card painted the Stopped player"
fi
grep -q "media art loaded: file://$ART" "$TMP/shell-quick.log" ||
    fail "the quick card did not decode the file:// cover"

run_shell_scene quick-small "$QUICK_SMALL" "" 1280x800
# The drawer is right-aligned, so the cover centre tracks the right edge.
for file in "$QUICK" "$QUICK_SMALL"; do
    [[ -s "$file" ]] || fail "missing screenshot: $file"
    width="$(identify -format %w "$file")"
    art_pixel="$(pixel "$file" "$((width - 359))" "$media_center_y")"
    IFS=, read -r ar ag ab <<<"$art_pixel"
    (( ar > 200 && ag < 70 && ab > 120 )) ||
        fail "expected the decoded magenta cover in $file ($art_pixel)"
done

card_diff="$(crop_diff "$EMPTY" "$QUICK" "369x52+1055+315")"
[[ -n "$card_diff" ]] && (( card_diff > 500 )) ||
    fail "the quick media card did not change once a player appeared (diff=$card_diff)"

# 3) The lock card shows the same player, and the click reaches it.
run_lock_scene lock "$LOCK" ""
grep -q 'media card: player=org.mpris.MediaPlayer2.mock status=Playing title="Glass Horizon"' \
    "$TMP/comp-lock.log" || fail "the lock card did not show the Playing player"
lock_diff="$(crop_diff "$LOCK_EMPTY" "$LOCK" "280x54+26+822")"
[[ -n "$lock_diff" ]] && (( lock_diff > 500 )) ||
    fail "the lock media card did not change once a player appeared (diff=$lock_diff)"

run_shell_scene play "$PLAY" "1378,$media_center_y"
grep -q "control play-pause status=Paused title=Glass Horizon" "$TMP/mock.log" ||
    fail "the quick card's play button did not reach the player"
grep -q 'status=Paused title="Glass Horizon"' "$TMP/shell-play.log" ||
    fail "the quick card did not re-poll after play/pause"

# The shell click left the player Paused; the lock click must toggle it back.
run_lock_scene lock-play "$LOCK_PLAY" "259,849"
grep -q "control play-pause status=Playing title=Glass Horizon" "$TMP/mock.log" ||
    fail "the lock card's play button did not reach the player"

# 4) Next advances the track, and the card follows on the next poll.
run_shell_scene next "$NEXT" "1403,$media_center_y"
grep -q "control next status=Playing title=Night Drive" "$TMP/mock.log" ||
    fail "the quick card's next button did not reach the player"
grep -q 'status=Playing title="Night Drive"' "$TMP/shell-next.log" ||
    fail "the quick card did not show the next track"

for file in "$EMPTY" "$QUICK" "$NOART" "$PLAY" "$NEXT" "$LOCK_EMPTY" "$LOCK" "$LOCK_PLAY"; do
    [[ -s "$file" ]] || fail "missing screenshot: $file"
done

echo "MPRIS test passed: $QUICK (playing), $NOART (gradient cover), $PLAY" \
    "(paused), $NEXT (next), $LOCK (lock card), $LOCK_PLAY (lock control)," \
    "$EMPTY (empty)"
