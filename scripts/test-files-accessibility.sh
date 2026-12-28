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
    export WAYLAND_DISPLAY="aurora-files-size-$1" AURORA_SESSION_FILE="$tmp/desktop-$1-$2.json"
    if [[ "$2" == 1440x900 && ( "$1" == chooser || "$1" == empty ) ]]; then
        printf '%s\n' '{"windows":[{"app_id":"org.aurora.Files","workspace":0,"x":470,"y":280,"width":500,"height":340,"maximized":false}]}' >"$AURORA_SESSION_FILE"
    fi
    if [[ "$2" == 800x600 ]]; then
        printf '%s\n' '{"windows":[{"app_id":"org.aurora.Files","workspace":0,"x":95,"y":43,"width":698,"height":520,"maximized":false}]}' >"$AURORA_SESSION_FILE"
    fi
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$2" --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
    local args=("${3:-$directory}")
    if [[ "$1" == chooser ]]; then
        args=(--choose-app 'Design notes.txt' text/plain org.aurora.Editor org.aurora.Editor org.aurora.Files)
    elif [[ "$1" == empty ]]; then
        args=(--choose-app 'Design notes.unknown' application/x-unknown '')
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

assert_toolbar() {
    expect_layout "layout name=files.toolbar.new .* h=$(($2 * 3 / 5))$"
    python3 - "$tmp/files.log" "$@" <<'PY'
import re
import sys

log = open(sys.argv[1]).read()
window_w, toolbar_h, cell_w, cell_h, crumb_h = map(int, sys.argv[2:7])
def rect(name):
    # Filter repaint logs by the expected geometry after a settings change.
    return [tuple(map(int, m)) for m in re.findall(
        rf"^layout name=files\.toolbar\.{name} x=(\d+) y=(\d+) w=(\d+) h=(\d+)$",
        log, re.M)]

cells = []
for mode in ("list", "grid"):
    cx, cy, cw, ch = next(row for row in reversed(rect(mode))
                          if row[2:] == (cell_w, cell_h))
    ix, iy, iw, ih = next(row for row in reversed(rect(mode + r"\.icon"))
                         if row[1] == cy + (cell_h - 11) // 2)
    assert (iw, ih) == (11, 11), (mode, (iw, ih))
    assert ix == cx + (cw - iw) // 2 and iy == cy + (ch - ih) // 2, mode
    assert cy == (toolbar_h - ch) // 2, mode
    cells.append((cx, cw))

list_x, _ = cells[0]
grid_x, _ = cells[1]
assert grid_x == list_x + cell_w + 1, cells
button_h = toolbar_h * 3 // 5
new_x, new_y, new_w, _ = next(row for row in reversed(rect("new"))
                             if row[3] == button_h)
assert new_y == (toolbar_h - button_h) // 2
assert new_x == grid_x + cell_w + 2 + 7
assert new_x + new_w == window_w - 12
crumb_x, crumb_y, crumb_w, _ = next(row for row in reversed(rect("current"))
                                    if row[3] == crumb_h)
assert crumb_y == (toolbar_h - crumb_h) // 2 and crumb_w > 0
assert crumb_x + crumb_w <= list_x - 2 - 9
if len(sys.argv) > 7:
    # The long parent used to consume the breadcrumb lane, hiding this
    # short current directory from the toolbar altogether.
    assert crumb_w < 110, (crumb_x, crumb_w)
    parent_x, parent_y, parent_w, _ = next(
        row for row in reversed(rect("ancestor")) if row[3] == crumb_h)
    assert parent_y == crumb_y and parent_x + parent_w < crumb_x
    assert crumb_x + crumb_w == list_x - 2 - 9
PY
}

assert_row_alignment() {
    python3 - "$tmp/files.log" "$1" "$2" <<'PY'
import re
import sys

log = open(sys.argv[1]).read()
expected_row_h, expected_label_h = map(int, sys.argv[2:4])
def rect(name):
    return [tuple(map(int, m)) for m in re.findall(
        rf"^layout name=files\.row\.0{name} x=(\d+) y=(\d+) w=(\d+) h=(\d+)$",
        log, re.M)]

rx, ry, rw, rh = next(r for r in reversed(rect("")) if r[3] == expected_row_h)
ix, iy, iw, ih = next(r for r in reversed(rect(r"\.icon")) if ry <= r[1] < ry + rh)
lx, ly, lw, lh = next(r for r in reversed(rect(r"\.label"))
                      if ry <= r[1] < ry + rh and r[3] == expected_label_h)
icon_center = iy + ih / 2.0
label_center = ly + lh / 2.0
assert abs(icon_center - label_center) <= 0.5, (
    f"row=({ry},{rh}) icon=({iy},{ih},c={icon_center}) label=({ly},{lh},c={label_center})"
)
PY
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

configure 125 true 2
scene wide 1440x900
expect_layout 'width=800 height=520 text_size=125 sidebar=178 toolbar=50 header=36 row=46 status=30 compact=false view=list'
assert_toolbar 800 50 30 28 20
assert_row_alignment 46 20
capture dark-125
configure 125 false 2
sleep .25
capture light-125
configure 150 true 2
expect_layout 'width=800 height=520 text_size=150 sidebar=178 toolbar=60 header=44 row=56 status=36 compact=false view=list'
assert_toolbar 800 60 36 33 24
assert_row_alignment 56 24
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
assert_toolbar 800 40 24 21 16
assert_row_alignment 37 16
capture dark-100
stop_scene

configure 125 false 2 true
scene compact 800x600
key 102
expect_layout 'width=698 height=520 text_size=125 .* compact=true view=list selected=Some(0)'
assert_toolbar 698 50 30 28 20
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

long_name='设计系统交付与工程参考文档设计系统交付与工程参考文档设计系统交付与工程参考文档'
nested="$tmp/Project notes for visual accessibility and internationalization/$long_name/当前目录"
mkdir -p "$nested"
configure 125 true 2
scene path 800x600 "$nested"
assert_toolbar 698 50 30 28 20 long-parent
capture long-path-125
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

configure 150 true 2
scene chooser 800x600
expect_layout 'name=files.chooser.row.1 .* h=57$'
expect_layout 'name=files.chooser.open .* h=48$'
key 108
capture open-with-150
key 28
expect_layout '^org.aurora.Files$'
stop_scene
configure 100 true 0
scene chooser 1440x900
expect_layout 'name=files.chooser x=20 y=40 w=460 h=260$'
expect_layout 'name=files.chooser.row.1 .* h=38$'
expect_layout 'name=files.chooser.check .* h=14$'
capture chooser-dark
key 57
for style in light violet green amber motion transparency; do
    case "$style" in
        light) configure 100 false 0 ;;
        violet) configure 100 true 1 ;;
        green) configure 100 true 2 ;;
        amber) configure 100 true 3 ;;
        motion) configure 100 true 0 false true ;;
        transparency) configure 100 true 0 false false true ;;
    esac
    sleep .4
    capture "chooser-$style"
done
key 28
expect_layout $'^remember\torg.aurora.Editor$'
stop_scene
scene empty 1440x900
expect_layout 'name=files.no-handler .* h=130$'
expect_layout 'name=files.chooser.cancel .* h=32$'
if grep -qE 'name=files.chooser.(open|check|row)' "$tmp/files.log"; then exit 1; fi
capture chooser-empty
key 28
echo "Files accessibility scenes passed: $out"
