#!/usr/bin/env bash
# Build both image modes, then drive the launcher and log terminal at 1440x900.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bin="$CARGO_TARGET_DIR/debug"
export PATH="$bin:$PATH" AURORA_ASSET_DIR="$PWD/resources/assets"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe NO_COLOR=1
export AURORA_APPD_NO_CGROUP=1 AURORA_NETWORK_PROMPTS=0 AURORA_PORTAL_AUTO_APPROVE=1
export RUST_LOG=aurora_comp=info,smithay=error
tmp=$(mktemp -d /tmp/aurora-developer-launch.XXXXXX)
out="$PWD/out/developer-launch"
export XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data" XDG_DATA_DIRS="$tmp/share"
export XDG_STATE_HOME="$tmp/state" XDG_RUNTIME_DIR="$tmp/run" AURORA_SESSION_FILE="$tmp/session.json"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME/applications" "$out"
cat >"$XDG_DATA_HOME/applications/org.example.LogFixture.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Alpha Log Fixture
Exec=/bin/sh -c "echo LIVE-STDOUT; echo LIVE-STDERR >&2; sleep 7"
DESKTOP

pids=()
stop_scene() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    if (($? != 0)); then tail -n 30 "$tmp/"*.log >&2; fi
    stop_scene
    rm -rf "$tmp"
}
trap cleanup EXIT

object=/org/freedesktop/portal/desktop
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora \
        --object-path "$object" --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
move() {
    call NotifyPointerMotion "$session" '{}' "$(($1-px)).0" "$(($2-py)).0" >/dev/null
    px=$1 py=$2
}
button() { call NotifyPointerButton "$session" '{}' "${2:-272}" "$1" >/dev/null; }
click() { move "$1" "$2"; button 1 "${3:-272}"; button 0 "${3:-272}"; }
key() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
control() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$1" "${2:-}" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
    client.settimeout(6)
    client.connect(sys.argv[1])
    client.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(client.makefile().readline())["ok"]
    request = {"kind": sys.argv[2]}
    if sys.argv[3]:
        request["path"] = sys.argv[3]
    client.sendall(json.dumps(request).encode() + b"\n")
    reply = json.loads(client.makefile().readline())
    assert reply["ok"], reply
    print(reply.get("data") or "")
PY
}

scene() {
    local name="$1" settings="$2"
    export WAYLAND_DISPLAY="aurora-developer-$name"
    local session="$object/session/develop/$name" px=0 py=0
    printf '%s\n' "$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    "$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
        --socket "$WAYLAND_DISPLAY" --test-place 130,150 >"$tmp/comp.log" 2>&1 & pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-shell" >"$tmp/shell.log" 2>&1 & pids+=("$!")
    "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
    wait_for_log "$tmp/portal.log" 'aurora-portal ready'
    wait_for_log "$tmp/comp.log" 'shell connected'
    local app=org.aurora.TestClient request="$object/request/develop"
    [[ $(call CreateSession "$request/one" "$session" "$app" '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$request/two" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$request/three" "$session" "$app" '' '{}') == *'uint32 0'* ]]

    click 45 98
    wait_for_log "$tmp/shell.log" 'launcher open'
    sleep .35
    click 284 330 273
    wait_for_log "$tmp/comp.log" 'aurora-app-menu'
    control screenshot "$out/menu-$name.png" >/dev/null
    [[ $(identify -format '%wx%h' "$out/menu-$name.png") == 1440x900 ]]
    click 310 408
    if [[ "$name" == release ]]; then
        sleep .3
        ! grep -q 'launching desktop app' "$tmp/shell.log"
        [[ $(control snapshot) != *'Alpha Log Fixture'* ]]
    else
        wait_for_log "$tmp/shell.log" 'launching desktop app Alpha Log Fixture'
        wait_for_log "$tmp/comp.log" 'mapped window'
        local app_pid
        app_pid=$(sed -n 's/.*launching desktop app Alpha Log Fixture .*pid=//p' "$tmp/shell.log" | head -1)
        if [[ "$name" == dark ]]; then
            sleep .35
            kill -0 "$app_pid"
            control screenshot "$out/live.png" >/dev/null
            move 146 244
            button 1
            move 275 264
            button 0
            key 29 1; key 42 1; key 46 1; key 46 0; key 42 0; key 29 0
            timeout 6 "$bin/aurora-shell" --probe-data-control-read \
                --mime 'text/plain;charset=utf-8' >"$tmp/clipboard.log" 2>&1
            grep -Fq 'LIVE-STDOUT' "$tmp/clipboard.log"
            grep -Fq 'LIVE-STDERR' "$tmp/clipboard.log"
            for _ in {1..100}; do if ! kill -0 "$app_pid" 2>/dev/null; then break; fi; sleep .1; done
            ! kill -0 "$app_pid" 2>/dev/null
            [[ $(control snapshot) == *'Alpha Log Fixture'* ]]
            control screenshot "$out/after-exit.png" >/dev/null
            local x y width
            read -r x y width < <(python3 - "$AURORA_SESSION_FILE" <<'PY'
import json, sys
windows = json.load(open(sys.argv[1]))["windows"]
window = next(w for w in windows if w["app_id"] == "org.aurora.Terminal")
print(window["x"], window["y"], window["width"])
PY
)
            click "$((x + width - 25))" "$((y + 17))"
            for _ in {1..50}; do
                [[ $(control snapshot) != *'Alpha Log Fixture'* ]] && break
                sleep .05
            done
            [[ $(control snapshot) != *'Alpha Log Fixture'* ]]
        fi
    fi
    stop_scene
}

cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-appd -p aurora-shell -p aurora-term
scene release '{"reduce_motion":true,"reduce_transparency":true}'
cargo build --quiet -p aurora-shell -p aurora-term --features aurora-common/development-image
scene dark '{"reduce_motion":true,"reduce_transparency":true}'
scene light '{"dark":false,"reduce_motion":true}'

menu_pixel() { convert "$out/menu-$1.png" -format "%[hex:p{440,$2}]" info: | cut -c1-6; }
[[ $(menu_pixel release 375) == "$(menu_pixel dark 375)" ]]
[[ $(menu_pixel release 410) != "$(menu_pixel dark 410)" ]]
[[ $(menu_pixel dark 414) == "$(menu_pixel dark 375)" ]]
[[ $(menu_pixel dark 438) != "$(menu_pixel dark 375)" ]]
echo "Developer launch passed: release menu, live stdout/stderr, and terminal lifetime in $out"
