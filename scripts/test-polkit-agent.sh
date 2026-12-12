#!/usr/bin/env bash
# Exercise the authentication dialog at the Studio desktop size. The agent's
# unit tests cover the D-Bus lifetime and the helper exchange separately.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/lib-wait.sh
if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then
    exec env -u XDG_RUNTIME_DIR dbus-run-session -- ./scripts/test-polkit-agent.sh "$@"
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bin="$CARGO_TARGET_DIR/debug"
cargo build --quiet -p aurora-comp -p aurora-polkit-agent -p aurora-portal

out="$(realpath -m "${1:-out}")"
mkdir -p "$out"
tmp="$(mktemp -d /tmp/aurora-polkit-agent.XXXXXX)"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export AURORA_ASSET_DIR="$PWD/resources/assets"
export AURORA_LAYOUT_DUMP=1 AURORA_PORTAL_AUTO_APPROVE=1
export RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora"

pids=()
stop_scene() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    local code=$?
    if ((code != 0)); then tail -n 35 "$tmp"/*.log >&2 || true; fi
    stop_scene
    rm -rf "$tmp"
}
trap cleanup EXIT

capture() {
    local shot="$out/frame-polkit-agent$1.png"
    rm -f -- "$shot"
    capture_headless "$shot"
    wait_for_log "$tmp/comp.log" "portal screenshot written .*frame-polkit-agent$1.png"
    [[ "$(identify -format '%wx%h' "$shot")" == 1440x900 ]]
}

scene() {
    local name="$1" settings="$2" expected_size="$3" field_height="$4" button_height="$5"
    export WAYLAND_DISPLAY="wayland-polkit-$name" AURORA_SESSION_FILE="$tmp/$name.json"
    printf '%s\n' "$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    "$bin/aurora-comp" --backend headless --size 1440x900 --no-xwayland \
        --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-polkit-agent" --preview >"$tmp/agent.log" 2>&1 &
    pids+=("$!")
    wait_for_log "$tmp/comp.log" 'mapped window'
    wait_for_log "$tmp/agent.log" \
        "size=$expected_size inset=24 field=[0-9]*+$field_height actions=[0-9]*+$button_height focus=Cancel enabled=false"
    sleep .35
    capture "${name#dark}"
}

scene dark '{"dark":true,"accent":2,"text_size":100,"language":"zh-CN"}' 460x286 38 34
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/portal.log" 'aurora-portal ready'
object=/org/freedesktop/portal/desktop
session="$object/session/polkit/preview"
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" 1 >/dev/null
    call NotifyKeyboardKeycode "$session" '{}' "$1" 0 >/dev/null
}
[[ $(call CreateSession "$object/request/polkit/one" "$session" org.aurora.PolkitAgent '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/polkit/two" "$session" org.aurora.PolkitAgent "{'types': <uint32 1>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/polkit/three" "$session" org.aurora.PolkitAgent '' '{}') == *'uint32 0'* ]]
key 15
wait_for_log "$tmp/agent.log" 'focus=Password enabled=false'
key 30
wait_for_log "$tmp/agent.log" 'focus=Password enabled=true'
capture -input
key 15
key 15
wait_for_log "$tmp/agent.log" 'focus=Authenticate enabled=true'
key 1
wait_for_log "$tmp/agent.log" 'org.aurora.update.apply: cancelled'
stop_scene

scene -light '{"dark":false,"accent":2,"text_size":100,"language":"en"}' 460x286 38 34
stop_scene
scene -blue '{"dark":true,"accent":0,"text_size":100,"language":"zh-CN"}' 460x286 38 34
stop_scene
scene -amber '{"dark":true,"accent":3,"text_size":100,"language":"zh-CN"}' 460x286 38 34
stop_scene
scene -violet '{"dark":true,"accent":1,"text_size":100,"language":"zh-CN"}' 460x286 38 34
stop_scene
scene -reduced '{"dark":false,"accent":1,"text_size":150,"language":"de","reduce_motion":true,"reduce_transparency":true}' 560x400 57 51

echo "Polkit agent test passed: $out/frame-polkit-agent*.png"
