#!/usr/bin/env bash
# Run with dbus-run-session so mock providers never replace the host daemons.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
if [[ "${1:-}" != --private-bus ]]; then
    exec dbus-run-session -- bash "$0" --private-bus
fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-net -p aurora-bt
source scripts/lib-wait.sh

TMP="$(mktemp -d /tmp/aurora-quick-switches.XXXXXX)"
PIDS=()
cleanup() {
    if ((${#PIDS[@]})); then kill "${PIDS[@]}" 2>/dev/null || true; fi
    rm -rf "$TMP"
}
trap cleanup EXIT
trap 'tail -n 25 -- "$TMP"/*.log >&2 || true' ERR
export HOME="$TMP/home" XDG_RUNTIME_DIR="$TMP/runtime" XDG_CONFIG_HOME="$TMP/config"
export XDG_STATE_HOME="$TMP/state" AURORA_SESSION_FILE="$TMP/session.json"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/aurora"
bash scripts/install-assets.sh --only icons --destdir "$TMP/assets" >/dev/null
export XDG_DATA_DIRS="$TMP/assets/usr/share:${XDG_DATA_DIRS:-/usr/share}"

BIN="$CARGO_TARGET_DIR/debug"
"$BIN/aurora-net-mock" "$DBUS_SYSTEM_BUS_ADDRESS" >"$TMP/network.log" 2>&1 &
PIDS+=("$!")
"$BIN/aurora-bt-mock" "$DBUS_SYSTEM_BUS_ADDRESS" >"$TMP/bluetooth.log" 2>&1 &
PIDS+=("$!")
/usr/bin/python3 -u - >"$TMP/power.log" 2>&1 <<'PY' &
import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

interface = 'org.freedesktop.UPower.PowerProfiles'
DBusGMainLoop(set_as_default=True)
name = dbus.service.BusName(interface, dbus.SessionBus())

class Profiles(dbus.service.Object):
    active = 'performance'

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature='ss', out_signature='v')
    def Get(self, iface, prop):
        assert (iface, prop) == (interface, 'ActiveProfile')
        return dbus.String(self.active, variant_level=1)

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature='s', out_signature='a{sv}')
    def GetAll(self, iface):
        assert iface == interface
        return {'ActiveProfile': dbus.String(self.active, variant_level=1)}

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature='ssv')
    def Set(self, iface, prop, value):
        assert (iface, prop) == (interface, 'ActiveProfile')
        self.active = str(value)
        print(self.active)

profiles = Profiles(name, '/org/freedesktop/UPower/PowerProfiles')
print('ready')
GLib.MainLoop().run()
PY
PIDS+=("$!")
for service in network bluetooth power; do wait_for_log "$TMP/$service.log" ready; done

run_scene() {
    local variant="$1" settings="$2"
    shift 2
    jq '.text_size = 100' <<<"$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    local socket="wayland-quick-$variant" shot="$ROOT/out/quick-switches-$variant.png"
    local comp shell
    rm -f "$shot"
    "$BIN/aurora-comp" --backend headless --size 1440x900 --no-xwayland --socket "$socket" \
        --test-smart-centre quick --screenshot "$shot" --screenshot-frame 252 \
        --exit-after-frames 275 --test-click-frame 120 "$@" >"$TMP/comp.log" 2>&1 &
    comp=$!
    PIDS+=("$comp")
    wait_for_socket "$socket"
    WAYLAND_DISPLAY="$socket" AURORA_LAYOUT_DUMP=1 "$BIN/aurora-shell" >"$TMP/shell.log" 2>&1 &
    shell=$!
    PIDS+=("$shell")
    wait "$comp"
    kill "$shell" 2>/dev/null || true
    wait "$shell" 2>/dev/null || true
    grep -q 'smart centre open tab=Quick' "$TMP/shell.log"
    test "$(identify -format '%wx%h' "$shot")" = 1440x900
    test "$(awk '/^layout name=quick.tile./ {print $2, $4, $6}' "$TMP/shell.log" | sort -u | wc -l)" = 6
    test "$(awk '/^layout name=quick.tile./ && $6 == "h=66" {print $4}' "$TMP/shell.log" | sort -u | wc -l)" = 2
    grep -q 'name=quick.tile.wifi x=17 y=101 w=119 h=66' "$TMP/shell.log"
    grep -q 'name=quick.slider.brightness x=41 y=254 w=308 h=4' "$TMP/shell.log"
    grep -q 'name=quick.slider.volume x=41 y=288 w=308 h=4' "$TMP/shell.log"
}

mkdir -p out
run_scene dark '{"accent":2}' --test-click 1110,130 --test-click 1240,130 --test-click 1365,204 --test-click 1240,204 --test-click 1365,204
"$BIN/aurora-net" status --json | grep -q '"wireless_enabled": false'
"$BIN/aurora-bt" status --json | grep -q '"powered": true'
grep -qx power-saver "$TMP/power.log"
test "$(tail -n 1 "$TMP/power.log")" = performance
! grep -q 'smart centre closing' "$TMP/shell.log"
! grep -q '"reduce_transparency": true' "$XDG_CONFIG_HOME/aurora/settings.json"

run_scene light '{"dark":false,"accent":2}' --test-click 1365,204
for accent in 0 1 3; do
    run_scene "accent-$accent" "{\"accent\":$accent}"
done
run_scene reduced-motion '{"reduce_motion":true}'
run_scene reduced-transparency '{"reduce_transparency":true}'
echo 'Quick settings passed: provider switches, unavailable Cast, six 66 px tiles and design variants'
