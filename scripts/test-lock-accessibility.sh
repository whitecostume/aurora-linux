#!/usr/bin/env bash
# Capture the actual ext-session-lock client, with keys delivered by the headless test seat.
set -Eeuo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
if [[ "${1:-}" != --private-bus ]]; then
    exec dbus-run-session -- bash "$0" --private-bus
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe AURORA_LAYOUT_DUMP=1
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-lock -p aurora-mpris -p aurora-power
bin="$CARGO_TARGET_DIR/debug"
out="$ROOT/out/lock-accessibility"
tmp="$(mktemp -d /tmp/aurora-lock-access.XXXXXX)"
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state" AURORA_LOCK_DEV_PASSWORD=demo
export AURORA_POWER_DRY_RUN=1 AURORA_MPRIS_BUS="$DBUS_SESSION_BUS_ADDRESS"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$HOME" "$XDG_CONFIG_HOME/aurora"
bash scripts/install-assets.sh --destdir "$tmp/assets" >/dev/null
export XDG_DATA_DIRS="$tmp/assets/usr/share"
fake_player=
cleanup() {
    if [[ -n "$fake_player" ]]; then
        kill "$fake_player" 2>/dev/null || true
        wait "$fake_player" 2>/dev/null || true
    fi
    rm -rf "$tmp"
}
trap cleanup EXIT
trap 'echo "Lock accessibility failed at line $LINENO. Logs are in $out." >&2' ERR
scene() {
    local name="$1" size="$2" prefs="$3"
    shift 3
    printf '{"language":"zh-CN",%s}\n' "$prefs" >"$XDG_CONFIG_HOME/aurora/settings.json"
    RUST_LOG=aurora_comp=info,smithay=error "$bin/aurora-comp" --backend headless --no-xwayland \
        --socket "wayland-lock-access-$name" --size "$size" --test-lock \
        --exit-after-ms 12000 --screenshot "$out/$name.png" "$@" >"$out/$name.log" 2>&1
    [[ $(identify -format '%wx%h' "$out/$name.png") == "$size" ]]
    grep -q 'new session lock surface' "$out/$name.log"
}
locked() {
    scene "$1" "$2" "$3" --screenshot-on-lock
}

locked dark-100 1440x900 '"text_size":100,"dark":true'
locked light-100 1440x900 '"text_size":100,"dark":false'
locked blue-100 1440x900 '"text_size":100,"accent":0'
locked violet-100 1440x900 '"text_size":100,"accent":1'
locked amber-100 1440x900 '"text_size":100,"accent":3'
locked reduced-motion-100 1440x900 '"text_size":100,"reduce_motion":true'
locked reduced-transparency-100 1440x900 '"text_size":100,"reduce_transparency":true'
locked dark-125 1440x900 '"text_size":125,"dark":true'
locked dark-150 1440x900 '"text_size":150,"dark":true'
locked light-125 1440x900 '"text_size":125,"dark":false'
locked light-150 1440x900 '"text_size":150,"dark":false'
locked blue-150 1440x900 '"text_size":150,"accent":0'
locked violet-150 1440x900 '"text_size":150,"accent":1'
locked amber-150 1440x900 '"text_size":150,"accent":3'
locked reduced-motion-150 1440x900 '"text_size":150,"reduce_motion":true'
locked reduced-transparency-150 1440x900 '"text_size":150,"reduce_transparency":true'
locked dark-high-contrast-150 1440x900 '"text_size":150,"high_contrast":true'
locked compact-dark-125 800x600 '"text_size":125,"dark":true'
# The installed wallpaper path is outside XDG_DATA_DIRS. Exercise the
# asynchronous repaint, including the actual pixels away from the card.
mkdir -p "$XDG_DATA_HOME/aurora"
ln -s "$tmp/assets/usr/share/backgrounds/aurora" "$XDG_DATA_HOME/aurora/backgrounds"
for variant in dark light; do
    dark=true
    if [[ $variant == light ]]; then dark=false; fi
    scene "wallpaper-$variant" 1440x900 "\"text_size\":100,\"dark\":$dark" \
        --screenshot-frame 145 --exit-after-frames 155
    convert "$out/wallpaper-$variant.png" -crop 1400x1+20+200 +repage \
        -format '%[fx:standard_deviation]' info: | awk '{exit !($1 > 0.005)} END {if (!NR) exit 1}'
done
unlink "$XDG_DATA_HOME/aurora/backgrounds"
scene compact-no-media-150 800x600 '"text_size":150' \
    --test-lock-keys +42,15,-42,15 --screenshot-frame 145 --exit-after-frames 155
grep -q 'media card: none' "$out/compact-no-media-150.log"
[[ $(grep '^lock focus ' "$out/compact-no-media-150.log" | paste -sd '|') == \
    'lock focus Power(2)|lock focus Password' ]]

# Caps Lock, a bad password and Return, with the settled error visible.
scene compact-wrong-150 800x600 '"text_size":150,"dark":false,"high_contrast":true,"reduce_motion":true' \
    --test-lock-keys 58,17,19,24,49,34,28 --screenshot-frame 175 --exit-after-frames 185
grep -q 'layout name=lock.caps ' "$out/compact-wrong-150.log"
if grep -q 'unlocked after' "$out/compact-wrong-150.log"; then
    echo 'Wrong password unexpectedly unlocked the test session' >&2
    exit 1
fi

# Tab past Submit and Sleep to Restart. During confirmation printable
# characters must stay away from the password field. Tab cycles inside it.
scene compact-power-150 800x600 '"text_size":150,"dark":false' \
    --test-lock-keys 15,15,15,28,15,30,+42,15,-42 --screenshot-frame 175 --exit-after-frames 185
grep -q 'layout name=lock.focus.confirm ' "$out/compact-power-150.log"
grep -q 'layout name=lock.focus.cancel ' "$out/compact-power-150.log"
test "$(grep -E 'layout name=lock.focus.(cancel|confirm) ' "$out/compact-power-150.log" | tail -1)" = \
    "$(grep 'layout name=lock.focus.cancel ' "$out/compact-power-150.log" | tail -1)"

scene compact-submit-150 800x600 '"text_size":150' \
    --test-lock-keys 15 --screenshot-frame 145 --exit-after-frames 155
grep -q 'lock focus Submit' "$out/compact-submit-150.log"

# Escape from confirmation returns to Restart, then the backward traversal
# reaches Password. The y typed on Restart must not contaminate the password.
scene keyboard-unlocked 800x600 '"text_size":150,"reduce_motion":true' \
    --test-lock-keys 15,15,15,28,1,21,+42,15,15,15,-42,32,18,50,24,15,57 --screenshot-on-unlock
grep -q 'unlocked after' "$out/keyboard-unlocked.log"
[[ $(grep '^lock focus ' "$out/keyboard-unlocked.log" | head -7 | paste -sd '|') == \
    'lock focus Submit|lock focus Power(0)|lock focus Power(1)|lock focus Power(0)|lock focus Submit|lock focus Password|lock focus Submit' ]]

AURORA_MPRIS_MOCK_TITLE='Glass Horizon' AURORA_MPRIS_MOCK_ARTIST='Aurora Sessions' \
    AURORA_MPRIS_MOCK_STATUS=Paused "$bin/aurora-mpris-mock" "$DBUS_SESSION_BUS_ADDRESS" >"$tmp/media.log" 2>&1 &
fake_player=$!
wait_for_log "$tmp/media.log" 'ready name='
scene compact-media-150 800x600 '"text_size":150' \
    --test-lock-keys +42,15,15,-42,57 --screenshot-frame 175 --exit-after-frames 185
grep -q 'lock focus Media(PlayPause)' "$out/compact-media-150.log"
wait_for_log "$tmp/media.log" 'control play-pause status=Playing'

python3 - "$out" <<'PY'
import re
import sys
from pathlib import Path

output = Path(sys.argv[1])
for case, width, height, card, field, clock, media in (
    *((case + "-100", 1440, 900, (540, 420, 360, 233), (557, 541, 326, 38), 112, (26, 822, 280, 54))
      for case in ("dark", "light", "blue", "violet", "amber", "reduced-motion", "reduced-transparency")),
    ("dark-125", 1440, 900, (530, 367, 380, 246), (550, 513, 340, 48), 140, (26, 808, 305, 68)),
    ("dark-150", 1440, 900, (520, 342, 400, 296), (544, 518, 352, 57), 168, (26, 795, 330, 81)),
    ("compact-dark-125", 800, 600, (210, 217, 380, 246), (230, 363, 340, 48), 100, (26, 508, 305, 68)),
    ("compact-wrong-150", 800, 600, (200, 187, 400, 296), (224, 363, 352, 57), 66, (26, 495, 330, 81)),
):
    log = (output / f"{case}.log").read_text()
    def rect(name):
        pattern = rf"layout name=lock\.{re.escape(name)} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)"
        return tuple(map(int, re.findall(pattern, log)[-1]))
    assert rect("card") == card, (case, rect("card"), card)
    assert rect("password") == field, (case, rect("password"), field)
    assert rect("clock")[3] == clock, (case, rect("clock"), clock)
    assert rect("media") == media, (case, rect("media"), media)
    assert card[1] + card[3] + 12 <= media[1]
    assert field[1] + field[3] < card[1] + card[3] < height
    assert 2 * card[0] + card[2] == width
PY
echo "Lock accessibility passed: $out"
