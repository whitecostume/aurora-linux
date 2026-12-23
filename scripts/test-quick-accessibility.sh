#!/usr/bin/env bash
# Verify quick settings on a real Wayland seat with fixture devices and player.
set -Eeuo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh
if [[ "${1:-}" != --private-bus ]]; then
    exec dbus-run-session -- bash "$0" --private-bus
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-portal -p aurora-calendar \
    -p aurora-mpris -p aurora-net -p aurora-bt -p aurora-power
bin="$CARGO_TARGET_DIR/debug"
out="$ROOT/out/quick-accessibility"
tmp="$(mktemp -d /tmp/aurora-quick-access.XXXXXX)"
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" AURORA_MPRIS_BUS="$DBUS_SESSION_BUS_ADDRESS"
export AURORA_LAYOUT_DUMP=1 LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
export AURORA_WPCTL="$tmp/fake-wpctl.sh" AURORA_FAKE_WPCTL_STATE="$tmp/wpctl.state"
export AURORA_BACKLIGHT_ROOT="$tmp/backlight" AURORA_POWER="$bin/aurora-power" AURORA_POWER_DRY_RUN=1
mkdir -p "$out" "$HOME" "$XDG_CONFIG_HOME/aurora" "$AURORA_BACKLIGHT_ROOT/intel_backlight"
mkdir -m 700 "$XDG_RUNTIME_DIR"
install -m 755 scripts/fixtures/fake-wpctl.sh "$AURORA_WPCTL"
printf '0.40 0\n' >"$AURORA_FAKE_WPCTL_STATE"
printf '620\n' >"$AURORA_BACKLIGHT_ROOT/intel_backlight/brightness"
printf '1000\n' >"$AURORA_BACKLIGHT_ROOT/intel_backlight/max_brightness"
bash scripts/install-assets.sh --destdir "$tmp/assets" >/dev/null
export XDG_DATA_DIRS="$tmp/assets/usr/share"

comp_pid= shell_pid= portal_pid= calendar_pid= media_pid= network_pid= bluetooth_pid=
stop() {
    for pid in "$@"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
}
stop_desktop() {
    stop "$calendar_pid" "$portal_pid" "$shell_pid" "$comp_pid"
    comp_pid= shell_pid= portal_pid= calendar_pid=
}
cleanup() {
    stop_desktop
    stop "$media_pid" "$network_pid" "$bluetooth_pid"
    rm -rf "$tmp"
}
trap cleanup EXIT
trap 'tail -n 22 "$tmp/shell.log" "$tmp/comp.log" "$tmp/portal.log" "$tmp/media.log" >&2 || true' ERR

"$bin/aurora-net-mock" "$DBUS_SYSTEM_BUS_ADDRESS" >"$tmp/network.log" 2>&1 &
network_pid=$!
"$bin/aurora-bt-mock" "$DBUS_SYSTEM_BUS_ADDRESS" >"$tmp/bluetooth.log" 2>&1 &
bluetooth_pid=$!
start_media() {
    AURORA_MPRIS_MOCK_TITLE="$1" AURORA_MPRIS_MOCK_ARTIST="$2" AURORA_MPRIS_MOCK_STATUS=Paused \
        "$bin/aurora-mpris-mock" "$DBUS_SESSION_BUS_ADDRESS" >"$tmp/media.log" 2>&1 &
    media_pid=$!
    wait_for_log "$tmp/media.log" 'ready name='
}
wait_for_log "$tmp/network.log" ready
wait_for_log "$tmp/bluetooth.log" ready
start_media 'Glass Horizon' 'Aurora Sessions'

object=/org/freedesktop/portal/desktop
session="$object/session/quick/access"
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora \
        --object-path "$object" --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
key_state() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
key() { key_state "$1" 1; key_state "$1" 0; sleep .12; }
modified() { key_state "$1" 1; key "$2"; key_state "$1" 0; }
tab() { for ((i=0; i<$1; i++)); do key 15; done; }
settings="$XDG_CONFIG_HOME/aurora/settings.json"
write_settings() {
    printf '{"language":"zh-CN","text_size":%s,%s}\n' "$1" "$2" >"$settings.next"
    mv "$settings.next" "$settings"
}
expect() { wait_for_log "$tmp/shell.log" "$1"; }
last_focus() { grep '^quick focus ' "$tmp/shell.log" | tail -1; }
focus() {
    for _ in $(seq 1 50); do
        if [[ $(last_focus) == "quick focus $1 scroll="* ]]; then
            return
        fi
        sleep .1
    done
    echo "Expected focus on $1" >&2
    return 1
}
desktop() {
    stop_desktop
    export WAYLAND_DISPLAY="wayland-quick-access-$2"
    export AURORA_SESSION_FILE="$tmp/session-$2.json"
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$1" \
        --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    comp_pid=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-shell" >"$tmp/shell.log" 2>&1 &
    shell_pid=$!
    expect 'ribbon created'
    AURORA_PORTAL_AUTO_APPROVE=1 "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
    portal_pid=$!
    wait_for_log "$tmp/portal.log" 'aurora-portal ready'
    [[ $(call CreateSession "$object/request/quick/create" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$object/request/quick/select" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$object/request/quick/start" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
}
capture() {
    sleep .3
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$1.png" <<'PY'
import json
import socket
import sys
with socket.socket(socket.AF_UNIX) as sock:
    sock.settimeout(8)
    sock.connect(sys.argv[1])
    sock.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(sock.makefile().readline())["ok"]
    sock.sendall(json.dumps({"kind":"screenshot","path":sys.argv[2]}).encode() + b"\n")
    assert json.loads(sock.makefile().readline())["ok"]
PY
}
geometry() {
    python3 - "$tmp/shell.log" "$@" <<'PY'
import re
import sys
from pathlib import Path

log = Path(sys.argv[1]).read_text()
size, height, player = map(int, sys.argv[2:])

def rect(name):
    pattern = rf"layout name=quick\.{re.escape(name)} x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)"
    return tuple(map(int, re.findall(pattern, log)[-1]))

def scaled(px):
    return (px * size + 50) // 100

viewport, footer = rect("viewport"), rect("footer")
tiles = [rect("tile." + name) for name in ("wifi", "bt", "dnd", "moon", "cast", "battery")]
assert viewport[0] == 17 and viewport[2] == 369
assert footer == (17, height - 14 - scaled(30), 369, scaled(30))
assert viewport[1] + viewport[3] == footer[1] - 10
assert [tile[1] for tile in tiles[:3]] == [viewport[1]] * 3
assert [tile[1] for tile in tiles[3:]] == [viewport[1] + scaled(66) + 6] * 3
assert all(tile[3] == scaled(66) for tile in tiles)
assert rect("slider.volume")[1] - rect("slider.brightness")[1] == scaled(34)
assert rect("slider.volume")[3] == 4
assert rect("media")[3] == scaled(54 if player else 52)
assert rect("connection.1")[1] - rect("connection.0")[1] == scaled(42)
assert rect("connection.1")[3] == scaled(42)
PY
}

write_settings 125 '"dark":true'
desktop 1440x900 reference
modified 125 30 # Super+A, the quick-settings entry point.
expect 'quick.tile.wifi x=17 y=116 w=119 h=83'
expect 'quick.media .* h=68'
tab 5
focus 'Switch(Wifi)'
geometry 125 900 1
capture dark-125
write_settings 150 '"dark":true'
expect 'quick.tile.wifi x=17 y=130 w=119 h=99'
focus 'Switch(Wifi)'
geometry 150 900 1
capture dark-150
key 108
focus Dark
key 103
focus 'Switch(Wifi)'
key 106
focus 'Switch(Bluetooth)'
key 57
"$bin/aurora-bt" status --json | grep -q '"powered": true'
key 102
focus Close
modified 42 15
focus Lock
key 15
focus Close
key 15
key 106
focus 'Tab(1)'
key 28 # Notifications, then use the shared tab strip to go back.
expect 'notifications focus Tab(1)'
key 106
expect 'notifications focus Tab(2)'
key 28
focus 'Tab(2)'
key 15
focus 'Switch(Wifi)'

for variant in light blue violet amber reduced-motion reduced-transparency; do
    case "$variant" in
        light) prefs='"dark":false' ;;
        blue) prefs='"dark":true,"accent":0' ;;
        violet) prefs='"dark":true,"accent":1' ;;
        amber) prefs='"dark":true,"accent":3' ;;
        reduced-motion) prefs='"dark":true,"reduce_motion":true' ;;
        reduced-transparency) prefs='"dark":true,"reduce_transparency":true' ;;
    esac
    if [[ "$variant" == light ]]; then
        write_settings 125 "$prefs"
        sleep .45
        capture light-125
    fi
    write_settings 150 "$prefs"
    sleep .45
    capture "$variant-150"
done

write_settings 150 '"dark":false,"high_contrast":true'
desktop 1280x800 small
modified 125 30
expect 'quick.tile.wifi x=17 y=130 w=119 h=99'
expect 'quick.media .* h=81'
tab 5
focus 'Switch(Wifi)'
geometry 150 800 1
capture small-150

desktop 800x600 compact
"$bin/aurora-calendar" >"$tmp/calendar.log" 2>&1 &
calendar_pid=$!
wait_for_log "$tmp/calendar.log" 'layout name=calendar.last_day'
modified 125 30
expect 'quick.tile.wifi x=17 y=130 w=119 h=99'
expect 'quick.media .* h=81'
tab 5
focus 'Switch(Wifi)'
geometry 150 600 1
capture compact-start-150
steps=0
while [[ $(last_focus) != *'Slider(Brightness)'* ]]; do
    key 15
    (( ++steps < 7 ))
done
key 106
expect 'brightness set to 63%'
key 15
focus 'Slider(Volume)'
key 107
[[ $(cat "$AURORA_FAKE_WPCTL_STATE") == '1.00 0' ]]
key 102
[[ $(cat "$AURORA_FAKE_WPCTL_STATE") == '0.00 0' ]]
# CanRaise makes the cover/title a separate action before transport controls.
key 15
focus MediaRaise
key 15
focus 'Media(Previous)'
key 15
focus 'Media(PlayPause)'
key 57
wait_for_log "$tmp/media.log" 'control play-pause status=Playing'
capture compact-media-150
python3 - "$tmp/shell.log" "$out/compact-start-150.png" "$out/compact-media-150.png" <<'PY'
import re
import subprocess
import sys
from pathlib import Path

log = Path(sys.argv[1]).read_text()

def sample(filename, x, y, width):
    data = subprocess.check_output(["convert", filename, "-crop", f"{width}x1+{x}+{y}", "-depth", "8", "rgb:-"])
    return [data[i:i+3] for i in range(0, len(data), 3)]

# The 62% thumb must have a dark edge over the white high-contrast panel.
x, y, w, h = map(int, re.findall(r"layout name=quick\.slider\.brightness x=(\d+) y=(\d+) w=(\d+) h=(\d+)", log)[-1])
thumb_x = 398 + x + round(w * .62)
thumb_y = y + h // 2
assert sum(max(rgb) < 120 for rgb in sample(sys.argv[2], thumb_x-3, thumb_y-7, 7)) >= 3
assert all(min(rgb) > 220 for rgb in sample(sys.argv[2], thumb_x-2, thumb_y-4, 5))
# Show the pale ring inside the dark circular transport button.
x, y, w = map(int, re.findall(r"layout name=quick.focus x=(\d+) y=(\d+) w=(\d+) h=\d+", log)[-1])
center_x = 398 + x + w // 2
assert sum(min(rgb) > 180 for rgb in sample(sys.argv[3], center_x-3, y+3, 7)) >= 3
PY
tab 3
focus 'QuickConnection(1)'
capture compact-connections-150
python3 - "$tmp/shell.log" "$out/compact-connections-150.png" <<'PY'
import re
import subprocess
import sys
from pathlib import Path

log = Path(sys.argv[1]).read_text()
assert re.findall(r"quick focus QuickConnection\(1\) scroll=(\d+)", log)[-1] != "0"
x, y, w, h = map(int, re.findall(r"layout name=quick.focus x=(\d+) y=(\d+) w=(\d+) h=(\d+)", log)[-1])
assert y >= 130 and y + h <= 531 and h == 63
# The inlaid high-contrast focus ring uses the foreground around the card.
data = subprocess.check_output(["convert", sys.argv[2], "-crop", f"100x2+{398+x+15}+{y}", "-depth", "8", "rgb:-"])
dark = sum(max(data[i:i+3]) < 80 for i in range(0, len(data), 3))
assert dark >= 100, dark
PY
modified 42 15
focus 'QuickConnection(0)'
tab 2
focus OpenSettings
key 15
focus Lock
# Wheel scrolling must affect only the clipped body, even after keyboard
# navigation revealed the last row. The geometry check expects the start.
call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
call NotifyPointerMotion "$session" '{}' 600.0 300.0 >/dev/null
call NotifyPointerAxis "$session" '{}' 0.0 -230.0 >/dev/null
sleep .3
geometry 150 600 1
key 1
expect 'smart centre closed'
key 15
wait_for_log "$tmp/calendar.log" 'layout name=calendar.focus.Previous'

stop "$media_pid"
start_media 'Aufzeichnungen aus der Aurora-Studiositzung – Sonderausgabe' 'Sessões de gravação e apresentações ao vivo'
write_settings 125 '"dark":false'
desktop 800x600 long
modified 125 30
expect 'quick.media .* h=68'
tab 5
focus 'Switch(Wifi)'
capture compact-long-125
stop "$media_pid"
media_pid=
mv "$AURORA_BACKLIGHT_ROOT/intel_backlight" "$tmp/offline-backlight"
write_settings 150 '"dark":true'
desktop 800x600 unavailable
modified 125 30
expect 'quick.tile.wifi x=17 y=130 w=119 h=99'
geometry 150 600 0
tab 5
focus 'Switch(Wifi)'
for _ in $(seq 1 6); do
    key 15
    [[ $(last_focus) == *'Slider(Volume)'* ]] && break
done
focus 'Slider(Volume)'
capture compact-unavailable-150
! grep -Eq '^quick focus (Miracast|Slider\(Brightness\)|Media\()' "$tmp/shell.log"

echo "Quick settings accessibility passed: $out"
