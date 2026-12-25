#!/usr/bin/env bash
# UF25: select a real image through the picker, then drive the Studio gallery.
set -euo pipefail
trap 'echo "wallpaper scene failed on line $LINENO" >&2' ERR
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-portal -p aurora-files -p aurora-settings -p aurora-picker -p aurora-lock
tmp=$(mktemp -d /tmp/aurora-paper.XXXXXX)
out="$PWD/out/wallpaper"
bin="$tmp/bin"
pids=()
stop_clients() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    if (($? != 0)); then tail -n 24 -- "$tmp/"*.log >&2 || true; fi
    stop_clients
    cp "$tmp/"*.log "$out/" || true
    rm -rf "$tmp"
}
trap cleanup EXIT
stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-portal aurora-files aurora-settings aurora-picker aurora-lock
scripts/install-assets.sh --destdir "$tmp" --only icons
scripts/install-assets.sh --destdir "$tmp" --only fonts
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_DIRS="$tmp/usr/share" XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export WAYLAND_DISPLAY=aurora-paper AURORA_SESSION_FILE="$tmp/session.json" AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_LAYOUT_DUMP=1 NO_COLOR=1
unset DISPLAY XDG_DESKTOP_DIR
mkdir -m 700 "$XDG_RUNTIME_DIR"
data="$XDG_DATA_HOME/aurora"
prefs="$XDG_CONFIG_HOME/aurora/settings.json"
mkdir -p "$out" "$HOME/Pictures" "$HOME/Desktop" "$XDG_CONFIG_HOME/aurora" "$data"
ln -s "$PWD/resources/assets/wallpapers" "$data/backgrounds"
printf '{"language":"zh-CN","text_size":100,"dark":true,"accent":2,"reduce_motion":true}\n' > "$prefs"
convert -size 240x120 xc:'#ff4020' "$HOME/Pictures/Summer.png"
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 --test-place 160,90 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
"$bin/aurora-settings" --wallpaper >"$tmp/settings.log" 2>&1 & pids+=("$!")
source scripts/lib-scene-input.sh
log="$tmp/settings.log"
wait_for_log "$log" 'settings-reflow page=Wallpaper'
wait_for_log "$tmp/comp.log" 'test hook: placed window'
capture() {
    sleep .35
    capture_headless "$out/$1-full.png"
    convert "$out/$1-full.png" -crop 1120x720+160+90 +repage "$out/$1.png"
}
tap() { key "$1" 1; key "$1" 0; }
press() {
    local x y
    read -r x y < <(awk -v n="$1" '$1=="paper" && $2=="name="n {gsub(/[a-z]=/,"");x=$3+int($5/2);y=$4+int($6/2)} END{if(x)print x+161,y+125}' "$log")
    click "$x" "$y"
    sleep .18
}
wait_for_log "$log" 'paper ready thumbnails=3'
capture blank
wait_for_log "$log" 'name=preview x=269 y=102 w=256 h=160'
wait_for_log "$log" 'name=current x=252 y=89 w=828 h=186'
wait_for_log "$log" 'name=pick-0 x=269 y=324 w=257 h=119'
press add
sleep .8
tap 28
wait_for_log "$prefs" 'Summer.png' 100
cmp "$HOME/Pictures/Summer.png" "$data/wallpapers/Summer.png"
wait_for_log "$log" 'name=pick-3'
capture gallery
pixel() { convert "$out/$1-full.png" -format "%[hex:p{$2,$3}]" info: | cut -c1-6; }
[[ $(pixel gallery 50 20) == FF4020 ]]
# A new image must stay active with different palettes and locales.
for variant in 'en false 0 false false' 'ja true 1 false false' 'it true 2 true false' 'de true 3 false true' 'fr false 2 false false' 'es true 2 false false' 'ru true 2 false false' 'pt-BR true 2 false false' 'zh-CN true 2 true false'; do
    read -r lang dark accent motion opaque <<< "$variant"
    printf '{"custom_wallpaper":"Summer.png","language":"%s","text_size":100,"dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s}\n' \
        "$lang" "$dark" "$accent" "$motion" "$opaque" > "$tmp/new"
    mv "$tmp/new" "$prefs"
    capture "gallery-$lang"
done
press mode-Fit
wait_for_log "$prefs" '"fit"'
capture fit
[[ $(pixel fit 50 20) == 04070A && $(pixel fit 50 450) == FF4020 ]]
press mode-Stretch
capture stretch
[[ $(pixel stretch 50 20) == FF4020 ]]
press mode-Center
capture center
[[ $(pixel center 50 450) == 04070A ]]
press mode-Fill
wait_for_log "$prefs" '"fill"'
press sync
wait_for_log "$prefs" 'lock_wallpaper_sync.*false'
press remove-3
wait_for_log "$log" 'paper confirm x=373 y=251 w=372 h=148'
capture remove
tap 28
[[ -f "$data/wallpapers/Summer.png" ]]
press remove-3
tap 15; tap 28
sleep .4
[[ ! -f "$data/wallpapers/Summer.png" && -f "$HOME/Pictures/Summer.png" ]]
capture removed
# Verify both image menus without test-only commands.
kill "${pids[-1]}"; wait "${pids[-1]}" || true
"$bin/aurora-shell" > "$tmp/shell.log" 2>&1 & pids+=("$!")
convert -size 420x360 xc:'#2277dd' -define webp:lossless=true "$HOME/Desktop/Blue.webp"
wait_for_log "$tmp/shell.log" 'files=1 visible=1'
move 1372 84; button 1 273; button 0 273; sleep .3
wait_for_log "$tmp/shell.log" 'desktop-popup .*SetWallpaper'
capture_headless "$out/desktop-menu.png"
click 1250 169
wait_for_log "$prefs" 'Blue.webp'
rm "$HOME/Desktop/Blue.webp"
capture blue
[[ $(pixel blue 750 440) == 2277DD ]]
printf 'broken' > "$data/wallpapers/Blue.webp"
sleep .5
capture broken
[[ $(pixel broken 750 440) != 2277DD ]]
"$bin/aurora-files" "$HOME/Pictures" > "$tmp/files.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/files.log" 'files-layout .*row=37'
sleep .4
move 490 208; button 1 273; button 0 273; sleep .35
capture_headless "$out/files-menu.png"
click 548 294
wait_for_log "$prefs" 'Summer.png'
capture restored
[[ $(pixel restored 1250 450) == FF4020 ]]
# As in test-acrylic.sh, sample the tinted Dock away from its icons.
# The backdrop must switch from blue to red, not retain the old texture.
blue=$(pixel blue 20 300)
red=$(pixel restored 20 300)
(( 16#${blue:4:2} > 16#${blue:0:2} + 10 ))
(( 16#${red:0:2} > 16#${red:4:2} + 8 ))
! grep -qi 'acrylic backdrop failed\|could not compile acrylic shader' "$tmp/comp.log" || exit 1
# Use the compositor's test-only lock capture. Toggle sync after mapping.
stop_clients
for sync in false true; do
    export XDG_RUNTIME_DIR="$tmp/run-$sync"
    mkdir -m 700 "$XDG_RUNTIME_DIR"
    socket="wallpaper-lock-$sync"
    printf '{"dark":true,"lock_wallpaper_sync":false,"custom_wallpaper":"Summer.png"}\n' > "$prefs"
    "$bin/aurora-comp" --backend headless --no-xwayland --size 1280x800 --socket "$socket" \
        --screenshot "$out/lock-$sync-full.png" --screenshot-frame 150 --exit-after-ms 16000 >"$tmp/comp-$sync.log" 2>&1 &
    comp=$!; pids+=("$comp")
    wait_for_socket "$socket"
    WAYLAND_DISPLAY="$socket" "$bin/aurora-lock" --boot > "$tmp/lock-$sync.log" 2>&1 & pids+=("$!")
    wait_for_log "$tmp/comp-$sync.log" 'session lock confirmed'
    if [[ $sync == true ]]; then
        sleep .45
        printf '{"dark":true,"lock_wallpaper_sync":true,"custom_wallpaper":"Summer.png"}\n' > "$tmp/new"
        mv "$tmp/new" "$prefs"
    fi
    wait "$comp"
    wait "${pids[-1]}" || true
    pids=()
    grep -q 'headless lock screenshot written' "$tmp/comp-$sync.log"
    color=$(pixel "lock-$sync" 60 100)
    if [[ $sync == true ]]; then
        (( 16#${color:0:2} > 150 && 16#${color:4:2} < 60 ))
    else
        (( 16#${color:0:2} < 100 ))
    fi
done
echo 'Wallpaper scene passed'
