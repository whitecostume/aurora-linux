#!/usr/bin/env bash
# Check editor geometry, search and saving across live system text changes.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp -p aurora-editor -p aurora-portal
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d /tmp/aurora-editor-size.XXXXXX)
out="$PWD/out/editor-accessibility"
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

document="$tmp/notes.md"
printf '# Aurora Studio · 设计笔记\n\n## 01 · 动效原则\n\n- SNAPPY 420 / 30\n- GENTLE 220 / 26\n' >"$document"
for number in {1..60}; do printf 'Aurora document row %s\n' "$number" >>"$document"; done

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
    export WAYLAND_DISPLAY="aurora-editor-size-$1" AURORA_SESSION_FILE="$tmp/desktop-$1.json"
    if [[ "$1" == compact ]]; then
        printf '%s\n' '{"windows":[{"app_id":"org.aurora.Editor","workspace":0,"x":95,"y":43,"width":698,"height":520,"maximized":false}]}' >"$AURORA_SESSION_FILE"
    fi
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$2" --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
    "$bin/aurora-editor" "$document" >"$tmp/editor.log" 2>&1 & pids+=("$!")
    wait_for_log "$tmp/portal.log" 'aurora-portal ready'
    wait_for_log "$tmp/comp.log" 'mapped window'
    [[ $(call CreateSession "$object/request/terminal/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$object/request/terminal/two" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$object/request/terminal/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
}

expect_layout() {
    wait_for_log "$tmp/editor.log" "$1" 70
}

ctrl_key() {
    call NotifyKeyboardKeycode "$session" '{}' 29 1 >/dev/null
    key "$1"
    call NotifyKeyboardKeycode "$session" '{}' 29 0 >/dev/null
}

capture() {
    local target="$out/$1.png"
    rm -f -- "$target"
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$target" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as conn:
    conn.settimeout(20)
    conn.connect(sys.argv[1])
    conn.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(conn.makefile().readline())["ok"]
    conn.sendall(json.dumps({"kind": "screenshot", "path": sys.argv[2]}).encode() + b"\n")
    assert json.loads(conn.makefile().readline())["ok"]
PY
    wait_for_log "$tmp/comp.log" "portal screenshot written .*$1.png"
    test -s "$target"
}

printf '%s\n' '{"language":"zh-CN","dark":true,"accent":2}' >"$XDG_CONFIG_HOME/aurora/settings.json"
scene wide 1440x900
expect_layout 'width=800 height=520 text_size=125 rows=14 row_height=29 toolbar=45 gutter=55 status=31 find=false font_size=15'
capture dark-125
configure 125 false 2
sleep .25
capture light-125
configure 150 true 2
expect_layout 'width=800 height=520 text_size=150 rows=11 row_height=35 toolbar=54 gutter=66 status=38 find=false'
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
expect_layout 'width=800 height=520 text_size=100 rows=18 row_height=23 toolbar=36 gutter=44 status=25 find=false font_size=12'
capture dark-100
stop_scene

configure 125 false 2 true
scene compact 800x600
expect_layout 'width=698 height=520 text_size=125 rows=14 row_height=29 .*find=false'
capture compact-125
configure 150 false 2 true
expect_layout 'width=698 height=520 text_size=150 rows=11 row_height=35 .*find=false'
ctrl_key 33
expect_layout 'width=698 height=520 text_size=150 rows=9 row_height=35 .*find=true'
for code in 30 22 19 24 19 30; do key "$code"; done
capture compact-150
key 1
key 102
key 45
ctrl_key 31
for _ in {1..40}; do grep -q '^x# Aurora Studio' "$document" && break; sleep .1; done
grep -q '^x# Aurora Studio' "$document"
call NotifyKeyboardKeycode "$session" '{}' 29 1 >/dev/null
call NotifyKeyboardKeycode "$session" '{}' 42 1 >/dev/null
key 31
call NotifyKeyboardKeycode "$session" '{}' 42 0 >/dev/null
call NotifyKeyboardKeycode "$session" '{}' 29 0 >/dev/null
expect_layout 'editor-path-prompt field_height=51'
capture save-150
key 1
echo "Editor accessibility scenes passed: $out"
