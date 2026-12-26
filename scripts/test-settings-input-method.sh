#!/usr/bin/env bash
# Drive the real Settings client with Wayland and an isolated Fcitx controller.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ ${1:-} != --inside ]]; then
    exec env -u XDG_RUNTIME_DIR dbus-run-session -- bash "$0" --inside
fi
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-settings -p aurora-appd
tmp=$(mktemp -d /tmp/aurora-input-ui.XXXXXX)
bin="$tmp/bin"
stage_scene_binaries "$bin" aurora-comp aurora-portal aurora-settings
out="$PWD/out/settings-input-method"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_ASSET_DIR="$PWD/resources/assets"
export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
export RUST_LOG=aurora_comp=info,smithay=error
export AURORA_SESSION_FILE="$tmp/session.json"
export WAYLAND_DISPLAY=wayland-input-method
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$out"
settings="$XDG_CONFIG_HOME/aurora/settings.json"
app_log="$tmp/settings.log"
comp_log="$tmp/comp.log"
portal_log="$tmp/portal.log"
ime_log="$tmp/ime.log"
pids=()
scene_pids=()
cleanup() {
    local status=$?
    if ((status != 0)); then
        tail -n 40 -- "$app_log" "$comp_log" "$portal_log" "$ime_log" >&2 || true
    fi
    stop_scene
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT

stop_scene() {
    for pid in "${scene_pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${scene_pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    scene_pids=()
}

configure() {
    local dark="$1" accent="$2" motion="$3" transparency="$4" size="$5"
    printf '{"language":"zh-CN","dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s,"text_size":%s}\n' \
        "$dark" "$accent" "$motion" "$transparency" "$size" >"$settings.stage"
    mv "$settings.stage" "$settings"
}
configure true 2 false false 100

start_scene() {
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$1" \
        --socket "$WAYLAND_DISPLAY" --test-place 95,43 >"$comp_log" 2>&1 &
    scene_pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-settings" --input-method >"$app_log" 2>&1 &
    scene_pids+=("$!")
    "$bin/aurora-portal" >"$portal_log" 2>&1 &
    scene_pids+=("$!")
    wait_for_log "$portal_log" 'aurora-portal ready'
    wait_for_log "$comp_log" 'mapped window'
}

capture() {
    local name="$1"
    # Layout is logged before the frame reaches the compositor. Wait across
    # the settings reload and frame dispatch before sampling the new state.
    sleep .35
    rm -f -- "$out/$name.png"
    /usr/bin/python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$name.png" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as conn:
    conn.settimeout(20)
    conn.connect(sys.argv[1])
    conn.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(conn.makefile().readline())["ok"]
    conn.sendall(json.dumps(dict(kind="screenshot", path=sys.argv[2])).encode() + b"\n")
    reply = json.loads(conn.makefile().readline())
    assert reply["ok"], reply
PY
    wait_for_log "$comp_log" "portal screenshot written .*$name.png"
    test -s "$out/$name.png"
}

expect() {
    wait_for_log "$app_log" "$1"
}

bash scripts/install-assets.sh --destdir "$tmp" --only fonts
export AURORA_TEST_FONT_DIR="$tmp/usr/share/fonts/aurora"
start_scene 1440x900
expect 'settings-hardware page=InputMethod rows=0 busy=false'
capture error
stop_scene

if ! command -v fcitx5 >/dev/null || { [[ ! -f /usr/lib64/fcitx5/libpinyin.so ]] &&
    ! compgen -G '/usr/lib/*/fcitx5/libpinyin.so' >/dev/null; }; then
    echo "note: missing Fcitx or Pinyin, skipping live settings" >&2
    exit 0
fi
export AURORA_APPD_NO_CGROUP=1
(unset WAYLAND_DISPLAY DISPLAY; exec "$CARGO_TARGET_DIR/debug/aurora-appd" ime) >"$ime_log" 2>&1 &
pids+=("$!")
wait_for_socket aurora-ime.bus
controller() {
    gdbus call --address "unix:path=$XDG_RUNTIME_DIR/aurora-ime.bus" \
        --dest org.fcitx.Fcitx5 --object-path /controller \
        --method org.fcitx.Fcitx.Controller1.CurrentInputMethodGroup
}
for _ in {1..50}; do controller >/dev/null 2>&1 && break; sleep .1; done
controller
export WAYLAND_DISPLAY=wayland-input-method-ready
start_scene 1440x900
expect 'settings-hardware page=InputMethod rows=2 busy=false form=false'
expect 'settings-reflow page=InputMethod width=1118 height=684 nav=224 scale=1 '
capture list-dark
# Confirmed ime-v2.html 5-card Input Method page at 1120x720:
#   1. Engine order (rows=2), 2. Preferences + Sogou habits (rows=11),
#   3. Offline LM + Personal dictionary (rows=2), 4. Optional Cloud Pinyin (rows=1),
#   5. Third-party engines (rows=1).
expect 'settings-hardware-card x=28 y=93 width=838 height=182 rows=2'
expect 'settings-hardware-card x=28 y=291 width=838 height=[0-9][0-9]* rows=11'
expect 'settings-hardware-card x=28 y=[0-9][0-9]* width=838 height=[0-9][0-9]* rows=2'
expect 'settings-hardware-card x=28 y=[0-9][0-9]* width=838 height=[0-9][0-9]* rows=1'
service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/settings/inputmethod"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
[[ $(call CreateSession "$object/request/settings/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/settings/two" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/settings/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]

key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" 1 >/dev/null
    call NotifyKeyboardKeycode "$session" '{}' "$1" 0 >/dev/null
}

for presentation in 'false 2 false false list-light' 'true 0 false false list-blue' \
    'true 1 false false list-violet' 'true 3 false false list-amber' \
    'true 2 true false list-reduced-motion' 'true 2 false true list-opaque'; do
    read -r dark accent motion opaque label <<<"$presentation"
    configure "$dark" "$accent" "$motion" "$opaque" 100
    sleep .3
    capture "$label"
done
configure true 2 false false 100
sleep .3

call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
call NotifyPointerMotion "$session" '{}' 700.0 450.0 >/dev/null
call NotifyPointerAxis "$session" '{}' 0.0 2000.0 >/dev/null
sleep .4
capture bottom
for import in true false; do
    scroll=$(grep '^settings-reflow' "$app_log" | tail -1 | sed -E 's/.* scroll=([0-9]+).*/\1/')
    read -r _ _ x y w h < <(grep "^settings-dictionary import=$import " "$app_log" | tail -1)
    call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
    call NotifyPointerMotion "$session" '{}' \
        "$((95 + 1 + 224 + x + w / 2)).0" \
        "$((43 + 35 + y + h / 2 - scroll)).0" >/dev/null
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    capture "import-$import"
    grep '^settings-hardware page=' "$app_log" | tail -1 | grep 'form=true'
    key 1
    sleep .4
    grep '^settings-hardware page=' "$app_log" | tail -1 | grep 'form=false'
done
for size in 125 150; do
    configure true 2 true true "$size"
    expect "settings-reflow page=InputMethod width=1118 height=684 nav=224 scale=1.$((size==125 ? 25 : 5)) "
    capture "large-$size"
done
stop_scene
export WAYLAND_DISPLAY=wayland-input-method-small AURORA_SESSION_FILE="$tmp/compact-session.json"
start_scene 800x600
expect 'settings-hardware page=InputMethod rows=2 busy=false form=false'
expect 'settings-reflow page=InputMethod width=698 height=520 nav=176 scale=1.5 '
capture compact
stop_scene
AURORA_IME_TEST=isolated cargo test -q -p aurora-settings live_controller -- --ignored --nocapture
