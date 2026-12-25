#!/usr/bin/env bash
# Check editor geometry, search and saving across live system text changes.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-editor -p aurora-portal -p aurora-picker
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d /tmp/aurora-editor-size.XXXXXX)
out="$PWD/out/editor-accessibility"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 AURORA_PORTAL_AUTO_APPROVE=1 AURORA_ASSET_DIR="$PWD/resources/assets"
export NO_COLOR=1 RUST_LOG=aurora_comp=info,smithay=error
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
        printf '%s\n' '{"windows":[{"app_id":"org.aurora.Editor","workspace":0,"x":95,"y":43,"width":694,"height":508,"maximized":false}]}' >"$AURORA_SESSION_FILE"
    fi
    local -a place=()
    if [[ $1 == wide ]]; then place=(--test-place 172,90); fi
    "$bin/aurora-comp" "${place[@]}" --backend headless --no-xwayland --size "$2" --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
    local started
    started=$(date +%s%3N)
    "$bin/aurora-editor" "$document" >"$tmp/editor.log" 2>&1 & pids+=("$!")
    if [[ $1 == large ]]; then
        wait_for_log "$tmp/editor.log" 'lines=851969 ' 100
        wait_for_log "$tmp/comp.log" 'mapped window' 100
        echo "52 MiB UTF-8 launch to mapped window $(( $(date +%s%3N) - started )) ms"
    fi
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
expect_layout 'width=1182 height=716 text_size=125 toolbar=49 rail=224 status=37 path=39 find=0 rows=19 source=958x591+224+88 gutter=63'
capture dark-125
configure 125 false 2
sleep .25
capture light-125
configure 150 true 2
expect_layout 'width=1182 height=716 text_size=150 toolbar=59 rail=224 status=45 path=46 find=0 rows=15 source=958x566+224+105 gutter=75'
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
expect_layout 'width=1182 height=716 text_size=100 toolbar=46 rail=224 status=36 path=36 find=0 rows=24 source=958x598+224+82 gutter=50'
capture dark-100
# Click the actual hit target with the SSD content origin at (173,125).
click_control() {
    local x y
    read -r x y < <(awk -v name="name=editor.$1" '$2==name{for(i=3;i<=6;i++){split($i,p,"=");v[i]=p[2]}}
        END{if(v[5]>0) print int(173+v[3]+v[5]/2),int(125+v[4]+v[6]/2)}' "$tmp/editor.log")
    call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
    call NotifyPointerMotion "$session" '{}' "$x.0" "$y.0" >/dev/null
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    sleep .35
}
click_control preview
expect_layout 'source=479x598+224+82'
expect_layout 'split=true'
capture split-100
click_control status.encoding
expect_layout 'menu=Some(Encoding)'
capture encoding-100
click_control status.encoding
click_control preview
ctrl_key 35
expect_layout 'find=102 rows=20'
capture replace-100
key 1
ctrl_key 25
expect_layout 'layout name=editor.browse '
sleep .3
capture quick-100
key 1
ctrl_key 17
expect_layout 'home=true'
expect_layout 'name=editor.home.0.0 x=251 y=386 w=275 h=40'
sleep .6
capture welcome-100
stop_scene

configure 125 false 2 true
scene compact 800x600
expect_layout 'width=694 height=508 text_size=125 toolbar=49 rail=0 status=37 path=39 find=0 rows=12'
capture compact-125
configure 150 false 2 true
expect_layout 'width=694 height=508 text_size=150 toolbar=59 rail=0 status=45 path=46 find=0 rows=9'
ctrl_key 33
expect_layout 'width=694 height=508 text_size=150 toolbar=59 rail=0 status=45 path=47 find=66 rows=7'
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
wait_for_log "$tmp/comp.log" 'mapped window id=2'
sleep .35
capture save-150
key 1
stop_scene

# A real 52 MiB file, 64 bytes per line. Jump straight to the end and edit.
document="$tmp/large.log"
python3 - "$document" <<'PY'
import sys
with open(sys.argv[1], "wb") as stream:
    block = (b"X" * 63 + b"\n") * 16384
    for _ in range(52):
        stream.write(block)
PY
configure 100 true 2
scene large 1440x900
ctrl_key 107
key 45
expect_layout 'caret=851968:1 modified=true lines=851969'
capture large-end
printf 'external\n' > "$document"
ctrl_key 31
expect_layout 'name=editor.notice.1'
grep -qx external "$document"
capture external
ctrl_key 17
expect_layout 'modal=true'
sleep .3
capture unsaved
key 1
echo "Editor accessibility scenes passed: $out"
