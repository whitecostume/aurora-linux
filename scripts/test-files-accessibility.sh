#!/usr/bin/env bash
# Check file manager list, grid and keyboard scroll at system text sizes.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp -p aurora-files -p aurora-portal
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d /tmp/aurora-files-size.XXXXXX)
out="$PWD/out/files-accessibility"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 AURORA_PORTAL_AUTO_APPROVE=1 AURORA_ASSET_DIR="$PWD/resources/assets"
export RUST_LOG=aurora_comp=info,smithay=error
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$out"
pids=()
stop_scene() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    if (($? != 0)); then tail -n 20 -- "$tmp/"*.log >&2; fi
    stop_scene
    rm -rf "$tmp"
}
trap cleanup EXIT

directory="$tmp/files"
mkdir -p "$directory/00 Studio" "$directory/01 Projects" "$directory/02 Reference"
for number in {03..09}; do printf 'Aurora\n' >"$directory/$number Design notes and planning.txt"; done

configure() {
    local path="$XDG_CONFIG_HOME/aurora/settings.json"
    printf '{"language":"zh-CN","text_size":%s,"dark":%s,"accent":%s,"high_contrast":%s,"reduce_motion":%s,"reduce_transparency":%s}\n' \
        "$1" "$2" "$3" "${4:-false}" "${5:-false}" "${6:-false}" >"$path.tmp"
    mv "$path.tmp" "$path"
}

object=/org/freedesktop/portal/desktop
session="$object/session/terminal/textsize"
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" 1 >/dev/null
    call NotifyKeyboardKeycode "$session" '{}' "$1" 0 >/dev/null
}
scene() {
    export WAYLAND_DISPLAY="aurora-files-size-$1" AURORA_SESSION_FILE="$tmp/desktop-$1.json"
    if [[ "$2" == 800x600 ]]; then
        printf '%s\n' '{"windows":[{"app_id":"org.aurora.Files","workspace":0,"x":95,"y":43,"width":698,"height":520,"maximized":false}]}' >"$AURORA_SESSION_FILE"
    fi
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$2" --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
    local args=("$directory")
    if [[ "$1" == chooser ]]; then
        args=(--choose-app 'Design notes.txt' text/plain org.aurora.Editor org.aurora.Editor org.aurora.Files)
    fi
    "$bin/aurora-files" "${args[@]}" >"$tmp/files.log" 2>&1 & pids+=("$!")
    wait_for_log "$tmp/portal.log" 'aurora-portal ready'
    wait_for_log "$tmp/comp.log" 'mapped window'
    [[ $(call CreateSession "$object/request/terminal/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$object/request/terminal/two" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$object/request/terminal/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
}

expect_layout() {
    wait_for_log "$tmp/files.log" "$1" 70
}

capture() {
    local target="$out/$1.png"
    rm -f -- "$target"
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$target" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as conn:
    conn.settimeout(20)
    conn.connect(sys.argv[1])
    conn.sendall(json.dumps({"kind": "screenshot", "path": sys.argv[2]}).encode() + b"\n")
    assert json.loads(conn.makefile().readline())["ok"]
PY
    wait_for_log "$tmp/comp.log" "portal screenshot written .*$1.png"
    test -s "$target"
}

configure 125 true 2
scene wide 1440x900
expect_layout 'width=800 height=520 text_size=125 sidebar=178 toolbar=50 header=36 row=46 status=30 compact=false view=list'
capture dark-125
configure 125 false 2
sleep .25
capture light-125
configure 150 true 2
expect_layout 'width=800 height=520 text_size=150 sidebar=178 toolbar=60 header=44 row=56 status=36 compact=false view=list'
capture dark-150
for variant in light blue violet amber reduced-motion reduced-transparency; do
    case "$variant" in
        light) configure 150 false 2 ;;
        blue) configure 150 true 0 ;;
        violet) configure 150 true 1 ;;
        amber) configure 150 true 3 ;;
        reduced-motion) configure 150 true 2 false true ;;
        reduced-transparency) configure 150 true 2 false false true ;;
    esac
    sleep .25
    capture "$variant-150"
done
configure 100 true 2
expect_layout 'width=800 height=520 text_size=100 sidebar=178 toolbar=40 header=29 row=37 status=24 compact=false view=list'
stop_scene

configure 125 false 2 true
scene compact 800x600
key 102
expect_layout 'width=698 height=520 text_size=125 .* compact=true view=list selected=Some(0)'
capture compact-125
configure 150 false 2 true
expect_layout 'width=698 height=520 text_size=150 .* compact=true view=list'
key 107
expect_layout 'text_size=150 .* compact=true view=list selected=Some(9)'
capture compact-150
key 60
expect_layout 'files-prompt field_height=51'
capture rename-150
key 1
stop_scene

export AURORA_FILES_GRID=1
configure 150 false 2 true
scene grid 800x600
expect_layout 'width=698 height=520 text_size=150 .* compact=true view=grid'
key 107
expect_layout 'view=grid selected=Some(9)'
capture grid-150
key 105
expect_layout 'view=grid selected=Some(8)'
key 103
expect_layout 'view=grid selected=Some(6)'
stop_scene
unset AURORA_FILES_GRID

scene chooser 800x600
expect_layout 'files-picker row_height=57 button_height=48 candidates=2'
key 108
capture open-with-150
key 28
expect_layout '^org.aurora.Files$'
echo "Files accessibility scenes passed: $out"
