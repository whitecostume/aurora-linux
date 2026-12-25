#!/usr/bin/env bash
# UF24: use an isolated desktop, including a localized XDG path and real trash.
set -euo pipefail
trap 'echo "desktop scene failed on line $LINENO" >&2' ERR
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-portal -p aurora-test-client
tmp=$(mktemp -d /tmp/aurora-icons.XXXXXX)
out="$PWD/out/desktop-icons"
bin="$tmp/bin"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 24 -- "$tmp/"*.log >&2 || true; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    cp "$tmp/"*.log "$out/" || true
    rm -rf "$tmp"
}
trap cleanup EXIT
stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-portal aurora-test-client
scripts/install-assets.sh --destdir "$tmp" --only icons
scripts/install-assets.sh --destdir "$tmp" --only fonts
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_DIRS="$tmp/usr/share" XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export WAYLAND_DISPLAY=aurora-icons AURORA_SESSION_FILE="$tmp/session.json" AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_LAYOUT_DUMP=1 NO_COLOR=1
unset DISPLAY XDG_DESKTOP_DIR
mkdir -m 700 "$XDG_RUNTIME_DIR"
desk="$HOME/Test Desktop"
mkdir -p "$desk" "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME/aurora/backgrounds"
printf 'XDG_DESKTOP_DIR="$HOME/Test Desktop"\n' > "$XDG_CONFIG_HOME/user-dirs.dirs"
for theme in dark light; do
    ln -s "$PWD/resources/assets/wallpapers/studio-$theme-3840x2160.png" "$XDG_DATA_HOME/aurora/backgrounds/"
done
cat > "$bin/aurora-open" <<'EOF'
#!/bin/sh
printf '%s\n' "$@" >> "$HOME/opened"
EOF
chmod +x "$bin/aurora-open"
settings() {
    printf '{"language":"%s","text_size":%s,"dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s,"dock":{"position":"%s"}}\n' \
        "${locale:-zh-CN}" "$@" > "$tmp/new"
    mv "$tmp/new" "$XDG_CONFIG_HOME/aurora/settings.json"
}
settings 100 true 2 false false left
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 --test-place 1080,48 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
start_shell() {
    "$bin/aurora-shell" >"$tmp/$1.log" 2>&1 &
    shell=$!; pids+=("$shell")
    log="$tmp/$1.log"
    wait_for_log "$log" "desktop-layout"
}
start_shell shell
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
source scripts/lib-scene-input.sh
capture() { sleep .24; capture_headless "$out/$1.png"; }
capture empty
mkdir "$desk/Projects" "$desk/Travel"
touch "$desk/Notes.txt" "$desk/.hidden" "$desk/Very long document title with many words.txt"
wait_for_log "$log" 'files=4 visible=4 selected=0 rows=7'
wait_for_log "$log" 'i=0 x=1320 y=48 w=104 h=112'
wait_for_log "$log" 'i=3 x=1320 y=408 w=104 h=112'
capture icons
# The icon must change actual output pixels, not only the hit-test metadata.
region_hash() { convert "$out/$1.png" -crop 56x56+1344+56 +repage -format '%#' info:; }
[[ $(region_hash icons) != "$(region_hash empty)" ]]
idle=$(grep -c desktop-layout "$log")
sleep .35
[[ $(grep -c desktop-layout "$log") == "$idle" ]]
move 1278 282; button 1; move 1418 512
wait_for_log "$log" 'files=4 visible=4 selected=2'
capture box
button 0
key 1 1; key 1 0
click 1372 324
key 28 1; key 28 0
wait_for_log "$HOME/opened" 'Notes.txt'
layout="$XDG_DATA_HOME/aurora/desktop-layout.json"
move 1372 324; button 1; move 1140 324
capture drag
key 1 1; key 1 0; button 0
[[ ! -f "$layout" ]]
move 1372 324; button 1; move 1140 324; button 0
wait_for_log "$log" 'i=2 x=1088 y=288'
wait_for_log "$layout" '4e6f7465732e747874'
mv "$desk/Notes.txt" "$desk/Readme.txt"
wait_for_log "$layout" '526561646d652e747874'
kill "$shell"; wait "$shell" || true
start_shell restored
wait_for_log "$log" 'i=2 x=1088 y=288'
click 1140 324
key 111 1; key 111 0
wait_for_log "$log" 'files=3 visible=3'
[[ -f "$XDG_DATA_HOME/Trash/files/Readme.txt" ]]
[[ -f "$XDG_DATA_HOME/Trash/info/Readme.txt.trashinfo" ]]
[[ ! -e "$desk/Readme.txt" && -f "$desk/.hidden" ]]
click 1372 84
key 29 1; key 30 1; key 30 0; key 29 0
wait_for_log "$log" 'files=3 visible=3 selected=3'
capture selected
context_menu() { move "$1" "$2"; button 1 273; button 0 273; sleep .28; }
tap() { key "$1" 1; key "$1" 0; }
context_menu 1372 84
wait_for_log "$log" 'desktop-popup .*Trash'
capture multi
if grep -q 'desktop-popup .*Rename' "$log"; then echo "multi rename enabled"; exit 1; fi
tap 1
sleep .2
click 1372 84
context_menu 1372 84
wait_for_log "$log" 'desktop-popup .*Rename'
capture menu
tap 1
sleep .2
# Focus returns to the on-demand layer after the exclusive menu closes.
tap 60
wait_for_log "$log" 'desktop-popup .*Apply'
capture rename
tap 45; tap 28
sleep .3
[[ -d "$desk/x" && ! -e "$desk/Projects" ]]
context_menu 400 200
wait_for_log "$log" 'desktop-popup .*Tidy'
capture tidy
click 450 312
wait_for_log "$log" 'desktop-popup .*Order'
capture sort
click 676 365
sleep .3
grep -q '"sort": "type"' "$layout"
context_menu 400 200
click 450 389
wait_for_log "$log" 'i=0 x=104 y=48'
context_menu 400 200
click 450 389
sleep .2
context_menu 400 200
click 450 354
sleep .2
move 1372 84; button 1; move 1135 119; button 0
wait_for_log "$log" 'i=0 x=1083 y=83'
capture free
context_menu 400 200
click 450 291
sleep .25
grep -q '"offsets": {}' "$layout"
context_menu 400 200
click 450 354
sleep .2
grep -q '"free": false' "$layout"
context_menu 400 200
click 450 220
sleep .25
tap 44; tap 28
sleep .35
[[ -d "$desk/z" ]]
click 1372 324
permanent() { key 42 1; tap 111; key 42 0; sleep .25; }
permanent
wait_for_log "$log" 'desktop-popup .*Cancel.*Delete'
capture confirm
tap 28
sleep .25
[[ -d "$desk/z" ]]
permanent
tap 15; tap 28
sleep .35
[[ ! -e "$desk/z" && ! -e "$XDG_DATA_HOME/Trash/files/z" ]]
convert -size 150x100 xc:red "$desk/image.png"
wait_for_log "$log" 'files=4 visible=4'
sleep .6
capture photo
[[ $(convert "$out/photo.png" -format '%[hex:p{1362,324}]' info:) == FF0000* ]]
context_menu 1372 324
# The image-only wallpaper action shifts the final trash row down by 32px.
wait_for_log "$log" 'desktop-popup .*SetWallpaper.*Trash, Rect { left: 1153, top: 541, right: 1365, bottom: 571 }'
click 1200 556
sleep .35
[[ -e "$XDG_DATA_HOME/Trash/files/image.png" ]]
# Two disposable entries, added to the selection via Ctrl and Shift.
touch "$desk/a.bin" "$desk/b.bin"
wait_for_log "$log" 'files=5 visible=5'
click 1372 324
key 29 1; click 1372 444; key 29 0
key 42 1; click 1372 564; click 1372 564; key 42 0
move 1372 324; button 1; move 1024 324; button 0
wait_for_log "$log" 'i=2 x=972 y=288'
wait_for_log "$log" 'i=3 x=972 y=408'
context_menu 1024 324
click 1100 523
sleep .4
[[ -f "$XDG_DATA_HOME/Trash/files/a.bin" && -f "$XDG_DATA_HOME/Trash/files/b.bin" ]]
[[ -f "$desk/Very long document title with many words.txt" ]]
click 1372 84
click 1372 84
wait_for_log "$HOME/opened" 'Travel'
click 1372 84
key 29 1; tap 30; key 29 0
settings 100 false 0 false false right
wait_for_log "$log" 'i=0 x=1232 y=48 w=104 h=112'
capture light-blue
settings 125 true 1 true false bottom
wait_for_log "$log" 'i=0 x=1294 y=48 w=130 h=120'
capture violet-motion
settings 150 true 3 false true left
wait_for_log "$log" 'i=0 x=1268 y=48 w=156 h=128'
capture amber-opaque
for locale in zh-CN en ja it de fr es ru pt-BR; do
    settings 150 true 3 true true left
    sleep .22
    context_menu 1290 860
    wait_for_log "$log" "lang=$locale .*New.*Wallpaper"
    capture "menu-$locale"
    tap 1; sleep .15
done
unset locale
settings 100 true 2 true false left
sleep .3
"$bin/aurora-test-client" --color 3B82F6 > "$tmp/window.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/comp.log" 'test hook: placed window'
capture covered
click 1372 84
click 1372 84
sleep .2
[[ $(wc -l < "$HOME/opened") == 2 ]]
[[ $(region_hash covered) != "$(region_hash icons)" ]]
kill "${pids[-1]}"; wait "${pids[-1]}" || true
display() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$1" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as sock:
    sock.settimeout(10)
    sock.connect(sys.argv[1])
    stream = sock.makefile()
    for msg in [dict(kind="hello", min_version=2, max_version=2),
                dict(output="Aurora-0", **json.loads(sys.argv[2]))]:
        sock.sendall(json.dumps(msg).encode() + b"\n")
        reply = json.loads(stream.readline())
        assert reply["ok"], reply
PY
}
for factor in 1 1.25 1.5 2; do
    case "$factor" in
        1) scale=120; dims=1440x900 ;;
        1.25) scale=150; dims=1800x1125 ;;
        1.5) scale=180; dims=2160x1350 ;;
        2) scale=240; dims=2880x1800 ;;
    esac
    display "{\"kind\":\"display.scale\",\"scale\":$factor}"
    wait_for_log "$log" "size=1440x900 scale=$scale .*rows=7"
    sleep .35
    context_menu 400 200
    wait_for_log "$log" "desktop-popup lang=zh-CN scale=$scale .*New, Rect { left: 407, top: 207, right: 619, bottom: 237 }.*Wallpaper, Rect { left: 407, top: 41[67], right: 619, bottom: 44[67] }"
    move 920 612
    capture "scale-$factor"
    tap 1; sleep .18
    [[ $(identify -format '%wx%h' "$out/scale-$factor.png") == "$dims" ]]
done
display '{"kind":"display.scale","scale":1}'
display '{"kind":"display.mode","width":1280,"height":800}'
wait_for_log "$log" 'size=1280x800 scale=120 .*rows=6'
wait_for_log "$log" 'i=0 x=1160 y=48 w=104 h=112'
capture compact
if grep -q 'backend=GpuEgl' "$log"; then
    if grep -q 'backend=CpuShm' "$log"; then echo "menu lost the desktop GPU context"; exit 1; fi
fi
echo 'desktop files: live updates, layout, selection, menu, sorting, rename, trash, confirmation and stacking passed'
