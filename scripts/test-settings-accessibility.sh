#!/usr/bin/env bash
# Reference sizes and Wayland keyboard navigation for the enlarged settings pages.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
bin="$CARGO_TARGET_DIR/debug"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-settings -p aurora-net -p aurora-bt

tmp=$(mktemp -d /tmp/aurora-settings-a11y.XXXXXX)
out="$PWD/out/settings-accessibility"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export HOME="$tmp/home"
export AURORA_LAYOUT_DUMP=1 AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_ASSET_DIR="$PWD/resources/assets"
export RUST_LOG=aurora_comp=info,smithay=error
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/aurora" "$out"
settings="$XDG_CONFIG_HOME/aurora/settings.json"
pids=()
daemon_pids=()
stop_scene() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    if (($? != 0)); then tail -n 25 -- "$app_log" "$comp_log" "$portal_log" >&2 || true; fi
    stop_scene
    for pid in "${daemon_pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${daemon_pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT

configure() {
    python3 - "$settings" "$1" <<'PY'
import json, pathlib, sys
path = pathlib.Path(sys.argv[1])
stage = path.with_suffix(".tmp")
stage.write_text(json.dumps(dict(dark=True, accent=2, language="zh-CN") | json.loads(sys.argv[2])))
stage.replace(path)
PY
}

control() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$1" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as conn:
    conn.settimeout(20)
    conn.connect(sys.argv[1])
    conn.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(conn.makefile().readline())["ok"]
    conn.sendall(sys.argv[2].encode() + b"\n")
    reply = json.loads(conn.makefile().readline())
    assert reply["ok"], reply
    if reply.get("data"):
        print(reply["data"])
PY
}

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/settings/a11y"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" 1 >/dev/null
    call NotifyKeyboardKeycode "$session" '{}' "$1" 0 >/dev/null
}
backtab() {
    call NotifyKeyboardKeycode "$session" '{}' 42 1 >/dev/null
    for ((i=0; i<$1; i++)); do key 15; done
    call NotifyKeyboardKeycode "$session" '{}' 42 0 >/dev/null
}

scene() {
    local page="$1" size="$2" label="$3"
    shift 3
    export WAYLAND_DISPLAY="aurora-settings-$label"
    export AURORA_SESSION_FILE="$tmp/$label-session.json"
    app_log="$tmp/$label.log"
    comp_log="$tmp/$label-comp.log"
    portal_log="$tmp/$label-portal.log"
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$size" \
        --socket "$WAYLAND_DISPLAY" "$@" >"$comp_log" 2>&1 &
    pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-settings" "--$page" >"$app_log" 2>&1 &
    pids+=("$!")
    "$bin/aurora-portal" >"$portal_log" 2>&1 &
    pids+=("$!")
    wait_for_log "$portal_log" 'aurora-portal ready'
    wait_for_log "$app_log" 'settings-.* page='
    wait_for_log "$comp_log" 'mapped window'
    wait_for_log "$app_log" 'settings-keyboard entered'
    [[ $(call CreateSession "$object/request/settings/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$object/request/settings/two" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$object/request/settings/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]
}

capture() {
    sleep .15
    rm -f -- "$out/$1.png"
    control "{\"kind\":\"screenshot\",\"path\":\"$out/$1.png\"}"
    wait_for_log "$comp_log" "portal screenshot written .*$1.png"
    test -s "$out/$1.png"
}

expect_layout() {
    local previous="$1" pattern="$2"
    for ((attempt=0; attempt<60; attempt++)); do
        if tail -n "+$((previous + 1))" "$app_log" | grep -E "$pattern" >/dev/null; then
            return
        fi
        sleep .1
    done
    echo "Missing layout after line $previous: $pattern" >&2
    return 1
}

# Click real sidebar rows in one window. Appearance always reflows for the Dock controls.
# Check the same geometry on return, even across a legacy 100% page.
click_nav() {
    local y="$1"
    call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
    call NotifyPointerMotion "$session" '{}' 125.0 "$((43 + 35 + y)).0" >/dev/null
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
}

switch_pages() {
    local mode="$1" geometry="$2" label="$3" appearance_y="$4" sound_y="$5" accessibility_y="$6"
    expect_layout 0 "settings-${7:-$mode} page=Appearance ${8:-$geometry}"
    capture "$label-appearance"
    local before
    before=$(wc -l <"$app_log")
    click_nav "$accessibility_y"
    expect_layout "$before" "settings-$mode page=Accessibility $geometry"
    expect_layout "$before" 'name=accessibility.transparency'
    capture "$label-accessibility"
    before=$(wc -l <"$app_log")
    click_nav "$sound_y"
    expect_layout "$before" "settings-$mode page=Sound $geometry"
    capture "$label-sound"
    before=$(wc -l <"$app_log")
    click_nav "$appearance_y"
    expect_layout "$before" "settings-${7:-$mode} page=Appearance ${8:-$geometry}"
}

configure '{"reduce_motion":true}'
scene appearance 1440x900 switching-wide --test-place 95,43
wait_for_log "$comp_log" 'test hook: placed window'
switch_pages reflow 'width=1118 height=684 nav=224 scale=1.25' wide-125 108 402 593
jq -e 'has("text_size") | not' "$settings" >/dev/null
stop_scene

configure '{"reduce_motion":true}'
scene appearance 800x600 switching-compact-125 --test-place 95,43
wait_for_log "$comp_log" 'test hook: placed window'
call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
call NotifyPointerMotion "$session" '{}' 125.0 180.0 >/dev/null
call NotifyPointerAxis "$session" '{}' 0.0 80.0 >/dev/null
switch_pages reflow 'width=698 height=520 nav=176 scale=1.25' compact-125 28 322 509
stop_scene

configure '{"text_size":100,"reduce_motion":true}'
scene appearance 800x600 switching-compact --test-place 95,43
wait_for_log "$comp_log" 'test hook: placed window'
switch_pages standard 'width=698 height=520 nav=240 zoom=0.623' compact-100 94 251 478 reflow 'width=698 height=520 nav=176 scale=1'
stop_scene

configure '{"text_size":125}'
scene language 1440x900 language-wide
expect_layout 0 'page=Language width=1118 height=684 nav=224 scale=1.25 .*rows=9 row_height=53'
backtab 1
key 102
expect_layout 0 'focus=language-zh-Hans'
capture language-dark-125
before=$(wc -l <"$app_log")
configure '{"text_size":125,"dark":false}'
expect_layout "$before" 'scale=1.25 .*focus=language-zh-Hans'
capture language-light-125
for variant in dark light blue violet amber reduced-motion reduced-transparency; do
    before=$(wc -l <"$app_log")
    case "$variant" in
        dark) extras='' ;;
        light) extras=',"dark":false' ;;
        blue) extras=',"accent":0' ;;
        violet) extras=',"accent":1' ;;
        amber) extras=',"accent":3' ;;
        reduced-motion) extras=',"reduce_motion":true' ;;
        reduced-transparency) extras=',"reduce_transparency":true' ;;
    esac
    configure "{\"text_size\":150$extras}"
    expect_layout "$before" 'scale=1.5 .*rows=9 row_height=63 .*focus=language-zh-Hans'
    capture "language-$variant-150"
done
stop_scene

configure '{"text_size":125,"dark":false}'
scene language 800x600 language-compact
expect_layout 0 'page=Language width=698 height=520 nav=176 scale=1.25 .*rows=9 row_height=53'
backtab 1
key 102
expect_layout 0 'focus=language-zh-Hans'
capture language-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'page=Language width=698 height=520 nav=176 scale=1.5 .*rows=9 row_height=63'
before=$(wc -l <"$app_log")
key 107
expect_layout "$before" 'scroll=[1-9][0-9]* .*visible=true focus=language-pt-BR'
capture language-compact-150
before=$(wc -l <"$app_log")
call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
call NotifyPointerMotion "$session" '{}' 500.0 290.0 >/dev/null
call NotifyPointerAxis "$session" '{}' 0.0 -2000.0 >/dev/null
expect_layout "$before" 'scroll=0 .*visible=false focus=language-pt-BR'
key 28
python3 - "$settings" <<'PY'
import json, sys, time
for attempt in range(50):
    data = json.load(open(sys.argv[1]))
    if data["language"] == "pt-BR":
        break
    time.sleep(.1)
else:
    raise AssertionError(data)
PY
before=$(wc -l <"$app_log")
backtab 1
expect_layout "$before" 'focus=language-ru'
stop_scene

# settings.html .row .sw, 1120x720 including SSD. The fourth row
# precedes the HDR badge, below the three selector rows.
configure '{"text_size":100}'
scene display 1440x900 display-standard --test-place 160,90
expect_layout 0 'settings-standard page=Display width=1118 height=684'
expect_layout 0 'settings-vrr rows=5 row_height=44 x=1047 y=447 width=28 height=16 on=false'
capture display-vrr-off
for variant in dark light blue violet amber reduced-motion reduced-transparency; do
    before=$(wc -l <"$app_log")
    case "$variant" in
        dark) extras='' ;;
        light) extras=',"dark":false' ;;
        blue) extras=',"accent":0' ;;
        violet) extras=',"accent":1' ;;
        amber) extras=',"accent":3' ;;
        reduced-motion) extras=',"reduce_motion":true' ;;
        reduced-transparency) extras=',"reduce_transparency":true' ;;
    esac
    configure "{\"text_size\":100,\"fullscreen_vrr\":true$extras}"
    expect_layout "$before" 'settings-vrr rows=5 .*on=true'
    capture "display-vrr-$variant"
done
stop_scene

configure '{"text_size":125}'
scene display 1440x900 display-wide
expect_layout 0 'page=Display width=1118 height=684 nav=224 scale=1.25 .*display_rows=5 trigger_height=33'
backtab 7
expect_layout 0 'focus=resolution$'
key 28
expect_layout 0 'popup_height=208 visible=true focus=resolution-[0-9]+'
capture display-dark-125
before=$(wc -l <"$app_log")
configure '{"text_size":125,"dark":false}'
expect_layout "$before" 'scale=1.25 .*popup_height=208 .*focus=resolution-[0-9]+'
capture display-light-125
for variant in dark light blue violet amber reduced-motion reduced-transparency; do
    before=$(wc -l <"$app_log")
    case "$variant" in
        dark) extras='' ;;
        light) extras=',"dark":false' ;;
        blue) extras=',"accent":0' ;;
        violet) extras=',"accent":1' ;;
        amber) extras=',"accent":3' ;;
        reduced-motion) extras=',"reduce_motion":true' ;;
        reduced-transparency) extras=',"reduce_transparency":true' ;;
    esac
    configure "{\"text_size\":150$extras}"
    expect_layout "$before" 'scale=1.5 .*display_rows=5 .*focus=resolution-[0-9]+'
    capture "display-$variant-150"
done
key 1
key 15
key 15
key 15
key 28
key 15
key 15
key 15
key 28
for _ in {1..30}; do
    scale=$(control '{"kind":"display.list"}' | jq -r '.[0].scale')
    [[ "$scale" == 1.25 ]] && break
    sleep .1
done
[[ "$scale" == 1.25 ]]
stop_scene

configure '{"text_size":125,"dark":false}'
scene display 800x600 display-compact
expect_layout 0 'page=Display width=698 height=520 nav=176 scale=1.25 .*display_rows=5 trigger_height=33'
backtab 7
key 108
expect_layout 0 'popup_height=208 visible=true focus=resolution-5'
capture display-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'page=Display width=698 height=520 nav=176 scale=1.5 .*display_rows=5 trigger_height=39'
key 107
expect_layout 0 'scroll=[1-9][0-9]* .*popup_height=249 visible=true focus=resolution-5'
capture display-compact-150
before=$(wc -l <"$app_log")
key 1
expect_layout "$before" 'focus=resolution$'
key 15
expect_layout "$before" 'visible=true focus=fullscreen-vrr$'
key 28
for _ in {1..30}; do
    if jq -e '.fullscreen_vrr == true' "$settings" >/dev/null; then break; fi
    sleep .1
done
jq -e '.fullscreen_vrr == true' "$settings" >/dev/null
capture display-compact-vrr-on
key 15
expect_layout "$before" 'focus=scale-1$'
for _ in 1 2 3 4; do key 15; done
expect_layout "$before" 'scroll=[1-9][0-9]* .*visible=true focus=apply$'
capture display-compact-scale-150
backtab 6
key 28
key 102
expect_layout "$before" 'focus=resolution-0'
key 28
for _ in {1..30}; do
    mode=$(control '{"kind":"display.list"}' | jq -r '.[0].mode_width')
    [[ "$mode" == 1920 ]] && break
    sleep .1
done
[[ "$mode" == 1920 ]]
stop_scene

# A native output size absent from the six standard modes adds a seventh
# entry. End must scroll it into the menu before Enter applies it.
configure '{"text_size":150}'
scene display 1120x720 display-scroll
backtab 7
key 28
key 107
expect_layout 0 'popup_height=249 visible=true focus=resolution-6'
capture display-menu-last-150
key 28
for _ in {1..30}; do
    mode=$(control '{"kind":"display.list"}' | jq -r '.[0].mode_width')
    [[ "$mode" == 800 ]] && break
    sleep .1
done
[[ "$mode" == 800 ]]
stop_scene

# Keep one Settings window open across a display hotplug and a mode change.
configure '{"text_size":125}'
scene display 1440x900 display-hotplug
expect_layout 0 'settings-display outputs=1 primary=Some\(\("Aurora-0", Some\(\(1440, 900,'
before=$(wc -l <"$app_log")
control '{"kind":"display.attach","spec":"800x600+-800+0"}'
expect_layout "$before" 'settings-display outputs=2 primary=Some\(\("Aurora-virtual-1", Some\(\(800, 600,'
capture display-hotplug-attached-125
before=$(wc -l <"$app_log")
control '{"kind":"display.detach","output":"Aurora-virtual-1"}'
expect_layout "$before" 'settings-display outputs=1 primary=Some\(\("Aurora-0", Some\(\(1440, 900,'
before=$(wc -l <"$app_log")
control '{"kind":"display.mode","output":"Aurora-0","width":1280,"height":720}'
expect_layout "$before" 'settings-display outputs=1 primary=Some\(\("Aurora-0", Some\(\(1280, 720,'
capture display-hotplug-mode-125
stop_scene

expect_settings() {
    local predicate="$1"
    for _ in {1..40}; do
        if jq -e "$predicate" "$settings" >/dev/null; then return; fi
        sleep .1
    done
    echo "Settings predicate failed: $predicate" >&2
    return 1
}

device_reference() {
    local page="$1" tabs="$2" pattern="$3"
    configure '{"text_size":125}'
    scene "$page" 1440x900 "$page-wide"
    backtab "$tabs"
    expect_layout 0 "width=1118 height=684 nav=224 scale=1.25 .*$pattern"
    if [[ $page == wallpaper ]]; then wait_for_log "$app_log" 'paper ready thumbnails=3'; fi
    capture "$page-dark-125"
    device_variants "$page"
}

device_variants() {
    local page="$1" before variant extra expected
    for variant in light-125 dark-150 light-150 blue-150 violet-150 amber-150 reduced-motion-150 reduced-transparency-150; do
        before=$(wc -l <"$app_log")
        case "$variant" in
            light-*) extra=',"dark":false' ;;
            blue-*) extra=',"accent":0' ;;
            violet-*) extra=',"accent":1' ;;
            amber-*) extra=',"accent":3' ;;
            reduced-motion-*) extra=',"reduce_motion":true' ;;
            reduced-transparency-*) extra=',"reduce_transparency":true' ;;
            *) extra='' ;;
        esac
        configure "{\"text_size\":${variant##*-}$extra}"
        if [[ "$page" == updates-speed ]]; then
            # A speed poll can redraw the previous theme before the new
            # settings arrive. Wait for the requested theme itself.
            expected=$(jq -r '"dark=\(.dark) accent=\(.accent) reduce_motion=\(.reduce_motion // false) reduce_transparency=\(.reduce_transparency // false)"' "$settings")
            expect_layout "$before" "settings-updates phase=downloading .* $expected$"
        fi
        expect_layout "$before" 'visible=true focus='
        capture "$page-$variant"
    done
}

# settings.html, relative to the client area inside the 1px border and 34px SSD.
configure '{"text_size":100}'
scene pointer 1440x900 pointer-normal --test-place 160,90
expect_layout 0 'settings-input name=mouse x=268 y=93 w=822 h=233$'
expect_layout 0 'settings-input name=touchpad x=268 y=342 w=822 h=190$'
expect_layout 0 'settings-input name=test x=268 y=548 w=822 h=108$'
expect_layout 0 'settings-input name=wheel x=285 y=193 w=752 h=26$'
expect_layout 0 'settings-input name=wheel-fill x=285 y=204 w=150 h=4$'
expect_layout 0 'settings-input name=wheel-rail x=435 y=204 w=602 h=4$'
capture pointer-normal
stop_scene

scene keyboard 1440x900 keyboard-normal --test-place 160,90
expect_layout 0 'settings-input name=repeat x=268 y=93 w=822 h=144$'
expect_layout 0 'settings-input name=typing x=268 y=253 w=822 h=206$'
expect_layout 0 'settings-input name=delay x=285 y=146 w=716 h=26$'
expect_layout 0 'settings-input name=rate x=285 y=196 w=716 h=26$'
expect_layout 0 'settings-input name=key-test x=285 y=292 w=788 h=132$'
expect_layout 0 'settings-input name=rate-fill x=285 y=207 w=286 h=4$'
expect_layout 0 'settings-input name=rate-rail x=571 y=207 w=430 h=4$'
capture keyboard-normal
stop_scene

# A correctly placed thumb alone does not prove the two track segments were painted.
python3 - "$out" <<'PY'
import sys
from PIL import Image

for page, y, thumb in [("pointer", 331, 596), ("keyboard", 334, 732)]:
    with Image.open(f"{sys.argv[1]}/{page}-normal.png") as shot:
        pixels = shot.convert("RGB")
    for x, minimum in [(500, 60), (900, 12), (thumb, 140)]:
        bar = pixels.getpixel((x, y))
        card = pixels.getpixel((x, y + 9))
        assert max(abs(a - b) for a, b in zip(bar, card)) >= minimum, (page, x, y, bar, card)
PY

device_reference pointer 7 'body_stops=7 stop_height=35 .*visible=true focus=speed$'
key 102
expect_settings '.pointer.speed == -1'
key 107
expect_settings '.pointer.speed == 1'
stop_scene

configure '{"text_size":125,"dark":false}'
scene pointer 800x600 pointer-compact
backtab 7
expect_layout 0 'width=698 height=520 nav=176 scale=1.25 .*body_stops=7 stop_height=35 .*visible=true focus=speed$'
capture pointer-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'scale=1.5 .*body_stops=7 stop_height=42 .*visible=true focus=speed$'
capture pointer-compact-150
key 106
expect_settings '((.pointer.speed // 0) - 0.1 | fabs) < 0.00001'
key 15
expect_layout "$before" 'body_stops=7 stop_height=42 .*visible=true focus=wheel$'
key 106
expect_settings '.pointer.scroll_speed == 1.1'
key 15
expect_layout "$before" 'body_stops=7 stop_height=39 .*visible=true focus=adaptive$'
key 28
key 15
expect_layout "$before" 'visible=true focus=flat$'
key 57
expect_settings '.pointer.acceleration == false'
key 28
backtab 1
expect_layout "$before" 'visible=true focus=adaptive$'
expect_settings '.pointer.acceleration == false and (((.pointer.speed // 0) - 0.1 | fabs) < 0.00001)'
key 15
key 15
key 57
expect_settings '.pointer.mouse_natural_scroll == true and .pointer.natural_scroll == true'
key 15
key 57
expect_settings '.pointer.mouse_natural_scroll == true and .pointer.natural_scroll == false'
backtab 2
capture pointer-compact-changed-150
before=$(wc -l <"$app_log")
key 109
expect_layout "$before" 'scroll=[1-9][0-9]* .*focus=flat$'
expect_layout 0 'settings-input name=pointer-status '
capture pointer-compact-feedback-150
before=$(wc -l <"$app_log")
# The extra wheel and direction rows now span more than one viewport.
key 104
key 104
expect_layout "$before" 'scroll=0 .*visible=true focus=flat$'
stop_scene

device_reference keyboard 3 'body_stops=3 stop_height=35 .*visible=true focus=delay$'
key 106
expect_settings '.keyboard.repeat_delay == 550'
key 15
key 106
expect_settings '.keyboard.repeat_rate == 35 and .keyboard.repeat_delay == 550'
key 15
expect_layout 0 'visible=true focus=key-test$'
snapshot=$(cat "$settings")
key 30
key 48
key 105
key 14
expect_layout 0 'settings-typing chars=1 presses=4$'
capture keyboard-test-150
[[ $(cat "$settings") == "$snapshot" ]]
stop_scene

device_reference power 5 'body_stops=8 stop_height=34 .*visible=true focus=blank-down$'
stop_scene

configure '{"text_size":125,"dark":false}'
scene power 800x600 power-compact
backtab 5
expect_layout 0 'width=698 height=520 nav=176 scale=1.25 .*body_stops=8 stop_height=34 .*visible=true focus=blank-down$'
capture power-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'scale=1.5 .*body_stops=8 stop_height=39 .*visible=true focus=blank-down$'
for _ in {1..4}; do key 15; done
expect_layout "$before" 'scroll=[1-9][0-9]* .*body_stops=8 stop_height=39 .*visible=true focus=inhibit$'
capture power-compact-150
backtab 4
key 106
expect_settings '.power.blank_minutes == 20'
key 106
key 15
key 28
key 15
key 28
key 28
expect_settings '.power.blank_minutes == 20 and .power.suspend_minutes == 10'
key 15
key 15
key 57
expect_settings '.power.inhibit == true'
key 109
capture power-compact-changed-150
key 28
expect_settings '.power.inhibit == false'
# Another Settings window may change a power value while this one is open.
# Adopt the new value before the next edit from the open window.
before=$(wc -l <"$app_log")
python3 - "$settings" <<'PY'
import json, pathlib, sys
path = pathlib.Path(sys.argv[1])
data = json.loads(path.read_text())
data["power"]["blank_minutes"] = 5
stage = path.with_suffix(".other-window")
stage.write_text(json.dumps(data))
stage.replace(path)
PY
expect_layout "$before" 'page=Power .*focus=inhibit$'
key 28
expect_settings '.power.blank_minutes == 5 and .power.inhibit == true'
stop_scene

configure '{"text_size":125}'
scene appearance 1440x900 appearance-wide
backtab 13
expect_layout 0 'page=Appearance width=1118 height=684 nav=224 scale=1.25 .*body_stops=14 .*visible=true focus=theme-dark$'
capture appearance-dark-125
backtab 1
key 28
expect_settings '.dark == false'
capture appearance-light-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false}'
expect_layout "$before" 'scale=1.5 .*body_stops=14 .*visible=true focus=theme-light$'
capture appearance-light-150
key 15
key 57
expect_settings '.dark == true'
capture appearance-dark-150
key 15
expect_layout "$before" 'stop_height=36 .*visible=true focus=accent-2$'
for variant in blue violet amber; do
    case "$variant" in
        blue) index=0 ;;
        violet) index=1 ;;
        amber) index=3 ;;
    esac
    key 15
    expect_layout "$before" "stop_height=36 .*visible=true focus=accent-$index$"
    key 28
    expect_settings ".accent == $index"
    capture "appearance-$variant-150"
done
before=$(wc -l <"$app_log")
configure '{"text_size":150}'
expect_layout "$before" 'visible=true focus=accent-3$'
key 15
key 15
key 28
expect_settings '.dock.position == "bottom"'
key 15
key 28
expect_settings '.dock.position == "right"'
key 15
key 107
expect_settings '.dock.size == 120'
key 102
expect_settings '.dock.size == 80'
key 15
key 15
key 57
expect_settings '.reduce_motion == true'
expect_layout "$before" 'stop_height=39 .*visible=true focus=motion$'
capture appearance-reduced-motion-150
key 57
key 15
key 28
expect_settings '.reduce_transparency == true and .reduce_motion == false'
expect_layout "$before" 'stop_height=39 .*visible=true focus=transparency$'
capture appearance-reduced-transparency-150
stop_scene

configure '{"text_size":125,"dark":false,"high_contrast":true}'
scene appearance 800x600 appearance-compact
backtab 4
expect_layout 0 'page=Appearance width=698 height=520 nav=176 scale=1.25 scroll=[1-9][0-9]* .*body_stops=14 stop_height=34 .*visible=true focus=dock$'
capture appearance-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true,"hide_dock_on_maximize":true,"dock":{"future":42}}'
expect_layout "$before" 'scale=1.5 scroll=[1-9][0-9]* .*stop_height=39 .*visible=true focus=dock$'
capture appearance-compact-150
key 57
expect_settings '.dock.hide_on_maximize == false and .dock.future == 42 and (has("hide_dock_on_maximize") | not)'
before=$(wc -l <"$app_log")
key 104
expect_layout "$before" 'scroll=0 .*visible=false focus=dock$'
key 109
expect_layout "$before" 'scroll=[1-9][0-9]* .*visible=true focus=dock$'
key 28
expect_settings '.dock.hide_on_maximize == true and .dock.future == 42 and (has("hide_dock_on_maximize") | not)'
key 15
key 57
expect_settings '.hide_topbar_on_maximize == false'
key 28
expect_settings '.hide_topbar_on_maximize == true'
stop_scene

# Keep the registry and MIME defaults independent of the builder's desktop.
export XDG_DATA_DIRS="$tmp/system-data"
export AURORA_MIMEAPPS="$XDG_CONFIG_HOME/mimeapps.list"
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_DATA_DIRS"
desktop_fixture() {
    local id="$1" name="$2" types="$3"
    cat >"$XDG_DATA_HOME/applications/org.aurora.Test$id.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=$name
Exec=/usr/bin/true %f
MimeType=$types
EOF
}
desktop_fixture Browser Chromium 'text/html;'
desktop_fixture Firefox Firefox 'text/html;'
desktop_fixture Editor 'Aurora Editor' 'text/plain;application/json;application/x-shellscript;'
desktop_fixture Viewer 'Example Viewer' 'text/plain;application/octet-stream;'
desktop_fixture Studio 'Studio Text Editor' 'text/plain;'
desktop_fixture Pdf 'Document Viewer' 'application/pdf;'
desktop_fixture Photos 'Photos (Loupe)' 'image/png;image/jpeg;'
desktop_fixture Audio 'Audio Player' 'audio/mpeg;'
desktop_fixture Video 'Video Player' 'video/mp4;'
desktop_fixture Files 'Aurora Files' 'inode/directory;'
cat >"$AURORA_MIMEAPPS" <<'EOF'
[Default Applications]
text/plain=org.aurora.TestEditor.desktop;
inode/directory=org.aurora.TestFiles.desktop;
EOF

device_reference defaults 4 'body_stops=4 stop_height=34 .*defaults_rows=4 .*visible=true focus=default-0$'
before=$(wc -l <"$app_log")
configure '{"text_size":150}'
expect_layout "$before" 'stop_height=39 .*defaults_rows=4 .*visible=true focus=default-0$'
key 28
expect_layout "$before" 'body_stops=7 .*focus=default-0$'
for _ in {1..3}; do key 15; done
expect_layout "$before" 'visible=true focus=default-0-candidate-2$'
capture defaults-expanded-150
key 1
expect_layout "$before" 'body_stops=4 .*focus=default-0$'
key 28
key 15
key 15
key 57
for _ in {1..40}; do
    grep -Fxq 'text/plain=org.aurora.TestViewer.desktop;' "$AURORA_MIMEAPPS" && break
    sleep .1
done
grep -Fxq 'text/plain=org.aurora.TestViewer.desktop;' "$AURORA_MIMEAPPS"
stop_scene

for index in {01..36}; do desktop_fixture "Candidate$index" "ZZ Candidate $index" 'text/plain;'; done
configure '{"text_size":125,"dark":false,"high_contrast":true}'
scene defaults 800x600 defaults-compact
backtab 1
expect_layout 0 'page=Defaults width=698 height=520 nav=176 scale=1.25 scroll=0 .*body_stops=4 stop_height=34 .*defaults_rows=4 .*visible=true focus=defaults-restore$'
capture defaults-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'scale=1.5 .*stop_height=39 .*visible=true focus=defaults-restore$'
capture defaults-compact-150
backtab 3
key 28
expect_layout "$before" 'body_stops=43 .*focus=default-0$'
for _ in {1..39}; do key 15; done
expect_layout "$before" 'scroll=[1-9][0-9]{3} .*visible=true focus=default-0-candidate-38$'
capture defaults-compact-long-150
before=$(wc -l <"$app_log")
key 28
expect_layout "$before" 'body_stops=4 .*visible=true focus=default-0$'
grep -Fxq 'text/plain=org.aurora.TestCandidate36.desktop;' "$AURORA_MIMEAPPS"
stop_scene

export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
configure '{"text_size":150}'
scene network 1440x900 network-unavailable
expect_layout 0 'page=Network width=1118 height=684 nav=224 scale=1.5 .*body_stops=0 .*access_points=0'
capture network-unavailable-150
stop_scene

"$bin/aurora-net-mock" "$DBUS_SYSTEM_BUS_ADDRESS" >"$tmp/network-mock.log" 2>&1 &
daemon_pids+=("$!")
wait_for_log "$tmp/network-mock.log" ready
device_reference network 2 'body_stops=2 stop_height=34 .*access_points=0 .*visible=true focus=wifi$'
before=$(wc -l <"$app_log")
key 57
expect_layout "$before" 'body_stops=1 .*focus=wifi$'
capture network-off-150
before=$(wc -l <"$app_log")
key 57
expect_layout "$before" 'body_stops=2 .*focus=wifi$'
stop_scene

configure '{"text_size":125,"dark":false,"high_contrast":true}'
scene network 800x600 network-compact
backtab 1
key 28
expect_layout 0 'page=Network width=698 height=520 nav=176 scale=1.25 .*body_stops=5 .*access_points=3 .*visible=true focus=scan$'
key 15
key 15
key 15
expect_layout 0 'scroll=[1-9][0-9]* .*access_points=3 .*visible=true focus=connect-OfficeWPA3$'
capture network-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'scale=1.5 .*stop_height=39 .*access_points=3 .*visible=true focus=connect-OfficeWPA3$'
capture network-compact-150
backtab 2
before=$(wc -l <"$app_log")
key 28
expect_layout "$before" 'focus=password$'
capture network-compact-prompt-150
before=$(wc -l <"$app_log")
key 15
expect_layout "$before" 'focus=submit$'
before=$(wc -l <"$app_log")
key 1
expect_layout "$before" 'visible=true focus=connect-HomeWPA2$'
key 28
for code in 35 22 49 20 18 19 3 3; do key "$code"; done
before=$(wc -l <"$app_log")
key 28
expect_layout "$before" 'body_stops=6 .*visible=true focus=scan$'
busctl --address="$DBUS_SYSTEM_BUS_ADDRESS" get-property org.freedesktop.NetworkManager \
    /org/freedesktop/NetworkManager/Devices/2 org.freedesktop.NetworkManager.Device.Wireless ActiveAccessPoint |
    grep -q 'AccessPoint/2'
stop_scene

export AURORA_BT_BUS="$DBUS_SESSION_BUS_ADDRESS"
configure '{"text_size":150}'
scene bluetooth 1440x900 bluetooth-unavailable
expect_layout 0 'page=Bluetooth width=1118 height=684 nav=224 scale=1.5 .*body_stops=0'
capture bluetooth-unavailable-150
stop_scene

"$bin/aurora-bt-mock" "$AURORA_BT_BUS" >"$tmp/bluetooth-mock.log" 2>&1 &
daemon_pids+=("$!")
wait_for_log "$tmp/bluetooth-mock.log" ready
configure '{"text_size":150}'
scene bluetooth 1440x900 bluetooth-off
backtab 1
expect_layout 0 'body_stops=1 stop_height=39 .*visible=true focus=bluetooth$'
capture bluetooth-off-150
before=$(wc -l <"$app_log")
key 57
expect_layout "$before" 'body_stops=4 .*focus=bluetooth$'
stop_scene

device_reference bluetooth 4 'body_stops=4 stop_height=34 .*visible=true focus=bluetooth$'
stop_scene

configure '{"text_size":125,"dark":false,"high_contrast":true}'
scene bluetooth 800x600 bluetooth-compact
backtab 1
expect_layout 0 'page=Bluetooth width=698 height=520 nav=176 scale=1.25 .*body_stops=4 stop_height=34 .*visible=true focus=pair-Aurora Keyboard$'
capture bluetooth-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'scale=1.5 .*stop_height=39 .*visible=true focus=pair-Aurora Keyboard$'
capture bluetooth-compact-150
backtab 2
expect_layout "$before" 'visible=true focus=bluetooth-scan$'
key 28
key 15
before=$(wc -l <"$app_log")
key 28
expect_layout "$before" 'visible=true focus=bt-disconnect-Aurora Buds$'
key 57
expect_layout "$before" 'visible=true focus=bt-connect-Aurora Buds$'
capture bluetooth-paired-150
before=$(wc -l <"$app_log")
key 28
expect_layout "$before" 'visible=true focus=bt-disconnect-Aurora Buds$'
"$bin/aurora-bt" status --json |
    jq -e '.devices[] | select(.name == "Aurora Buds") | .paired and .connected' >/dev/null
stop_scene

mkdir -p "$XDG_DATA_HOME/aurora/backgrounds"
for wallpaper in dark light; do
    ln -s "$AURORA_ASSET_DIR/wallpapers/studio-$wallpaper-3840x2160.png" "$XDG_DATA_HOME/aurora/backgrounds/"
done
device_reference wallpaper 2 'body_stops=9 stop_height=123 .*visible=true focus=paper-Builtin\(Dark\)$'
stop_scene

configure '{"text_size":125,"dark":false,"high_contrast":true}'
scene wallpaper 800x600 wallpaper-compact
backtab 1
expect_layout 0 'page=Wallpaper width=698 height=520 nav=176 scale=1.25 .*body_stops=9 stop_height=123 .*visible=true focus=paper-Builtin\(Light\)$'
wait_for_log "$app_log" 'paper ready thumbnails=3'
capture wallpaper-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'scale=1.5 .*stop_height=127 .*visible=true focus=paper-Builtin\(Light\)$'
capture wallpaper-compact-150
key 28
expect_settings '.wallpaper == "light"'
backtab 2
key 57
expect_settings '.wallpaper == "auto"'
key 15
key 57
expect_settings '.wallpaper == "dark"'
stop_scene

device_reference lock 4 'body_stops=4 stop_height=34 .*visible=true focus=lock-media$'
stop_scene

configure '{"text_size":125,"dark":false,"high_contrast":true}'
scene lock 800x600 lock-settings-compact
backtab 1
expect_layout 0 'page=Lock width=698 height=520 nav=176 scale=1.25 scroll=[1-9][0-9]* .*body_stops=4 stop_height=34 .*visible=true focus=lock-power$'
capture lock-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'scale=1.5 .*stop_height=39 .*visible=true focus=lock-power$'
capture lock-compact-150
backtab 3
key 57
expect_settings '.lock.media == false'
key 15
key 28
expect_settings '.lock.notifications == false'
key 15
key 57
expect_settings '.lock.users == false'
key 15
key 28
expect_layout "$before" 'page=Power width=698 height=520 nav=176 scale=1.5'
stop_scene

test_path=$PATH
mkdir -p "$tmp/commands"
cat >"$tmp/commands/wpctl" <<'EOF'
#!/usr/bin/env sh
[ -s "$AURORA_TEST_AUDIO_STATE" ] || exit 1
case "$1" in
    inspect) printf ' * node.description = "%s"\n' "$(head -n 1 "$AURORA_TEST_AUDIO_STATE")" ;;
    get-volume) printf 'Volume: %s\n' "$(tail -n 1 "$AURORA_TEST_AUDIO_STATE")" ;;
    *) exit 1 ;;
esac
EOF
chmod +x "$tmp/commands/wpctl"
export PATH="$tmp/commands:$PATH"
export AURORA_TEST_AUDIO_STATE="$tmp/audio-state"
set_audio_state() {
    printf '%s\n' "$@" >"$AURORA_TEST_AUDIO_STATE.tmp"
    mv "$AURORA_TEST_AUDIO_STATE.tmp" "$AURORA_TEST_AUDIO_STATE"
}
set_audio_state 'Studio Audio · Speakers and Headphones' '0.62'

for page in sound about; do
    stops=0
    # About has actions for licenses and privacy.
    if [[ "$page" == about ]]; then stops=2; fi
    configure '{"text_size":125}'
    scene "$page" 1440x900 "$page-wide"
    if [[ "$page" == sound ]]; then
        expect_layout 0 'settings-sound .*sink_volume=Some\(62\)'
    else
        expect_layout 0 'settings-about facts=10 columns=2'
    fi
    expect_layout 0 "width=1118 height=684 nav=224 scale=1.25 .*body_stops=$stops"
    capture "$page-dark-125"
    for variant in light-125 dark-150 light-150 blue-150 violet-150 amber-150 reduced-motion-150 reduced-transparency-150; do
        before=$(wc -l <"$app_log")
        case "$variant" in
            light-*) extra=',"dark":false' ;;
            blue-*) extra=',"accent":0' ;;
            violet-*) extra=',"accent":1' ;;
            amber-*) extra=',"accent":3' ;;
            reduced-motion-*) extra=',"reduce_motion":true' ;;
            reduced-transparency-*) extra=',"reduce_transparency":true' ;;
            *) extra='' ;;
        esac
        configure "{\"text_size\":${variant##*-}$extra}"
        expect_layout "$before" "body_stops=$stops"
        capture "$page-$variant"
    done
    stop_scene

    configure '{"text_size":125,"dark":false,"high_contrast":true}'
    scene "$page" 800x600 "$page-compact"
    expect_layout 0 "width=698 height=520 nav=176 scale=1.25 .*body_stops=$stops"
    if [[ "$page" == about ]]; then
        expect_layout 0 'settings-about facts=10 columns=1'
    fi
    key 109
    capture "$page-compact-125"
    before=$(wc -l <"$app_log")
    configure '{"text_size":150,"dark":false,"high_contrast":true}'
    expect_layout "$before" "scale=1.5 .*body_stops=$stops"
    key 109
    expect_layout "$before" "scroll=[1-9][0-9]* .*body_stops=$stops"
    capture "$page-compact-150"
    before=$(wc -l <"$app_log")
    key 104
    expect_layout "$before" "scroll=0 .*body_stops=$stops"
    stop_scene
done

# Simulate external volume changes, a sink switch, disappearance and reconnect.
# No pointer input or configuration write should be needed to refresh.
configure '{"text_size":150}'
scene sound 1440x900 sound-live
expect_layout 0 'settings-sound .*sink_volume=Some\(62\)'
before=$(wc -l <"$app_log")
set_audio_state 'USB Headphones' '0.37 [MUTED]'
expect_layout "$before" 'settings-sound .*sink_volume=Some\(37\) sink_muted=Some\(true\) sink_name=Some\("USB Headphones"\)'
capture sound-live-muted-150
before=$(wc -l <"$app_log")
set_audio_state
expect_layout "$before" 'settings-sound .*sink_volume=None'
capture sound-unavailable-150
before=$(wc -l <"$app_log")
set_audio_state 'Studio Audio · Speakers and Headphones' '0.62'
expect_layout "$before" 'settings-sound .*sink_volume=Some\(62\) sink_muted=Some\(false\)'
stop_scene
unset AURORA_TEST_AUDIO_STATE
export PATH=$test_path

configure '{"text_size":100,"reduce_motion":true}'
scene drivers 1440x900 hardware-drivers
expect_layout 0 'settings-hardware page=Drivers rows=[0-9]+ busy=false form=false controls=1'
capture hardware-drivers
stop_scene

configure '{"text_size":100,"reduce_motion":true}'
scene storage 1440x900 hardware-storage
expect_layout 0 'settings-hardware page=Storage rows=[1-9][0-9]* busy=false form=false controls=1'
capture hardware-storage
stop_scene

configure '{"text_size":150,"dark":false,"high_contrast":true}'
export XDG_CONFIG_DIRS="$tmp/config-dirs"
mkdir -p "$XDG_CONFIG_DIRS"
mkdir -p "$XDG_DATA_HOME/applications"
cat >"$XDG_DATA_HOME/applications/org.aurora.StartupFixture.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Startup Fixture
Exec=/usr/bin/true
DESKTOP
scene startup 800x600 hardware-startup
expect_layout 0 'settings-hardware page=Startup rows=0 busy=false form=false controls=2'
backtab 1
key 28
expect_layout 0 'settings-hardware page=Startup rows=[1-9][0-9]* busy=false form=false controls=([2-9]|[1-9][0-9]+)'
capture hardware-startup-add
stop_scene
unset XDG_CONFIG_DIRS

# Use an isolated CLI only for the headless printer form. Queue creation and
# delivery are exercised separately against local CUPS and an IPP endpoint.
export PATH="$tmp/commands:$PATH"
cat >"$tmp/commands/lpstat" <<'LPSTAT'
#!/bin/sh
printf 'no system default destination\n'
LPSTAT
chmod +x "$tmp/commands/lpstat"
configure '{"text_size":100,"reduce_motion":true}'
scene printers 1440x900 hardware-printers
expect_layout 0 'settings-hardware page=Printers rows=0 busy=false form=false controls=2'
backtab 1
key 28
expect_layout 0 'settings-hardware page=Printers rows=0 busy=false form=true controls=4'
key 24
key 15
key 23
capture hardware-printers-add
before=$(wc -l <"$app_log")
key 1
expect_layout "$before" 'settings-hardware page=Printers rows=0 busy=false form=false controls=2'
stop_scene
export PATH=$test_path

configure '{"text_size":150}'
scene permissions 1440x900 permissions-empty
expect_layout 0 'settings-permissions spaces=0 launches=0'
expect_layout 0 'page=Permissions .*body_stops=3 '
capture permissions-empty-150
stop_scene

for id in Files Store VeryLongApplicationSpaceName; do
    mkdir -p "$XDG_DATA_HOME/aurora/apps/org.aurora.$id/home"
done
mkdir -p "$XDG_CONFIG_HOME/aurora/policies" "$XDG_STATE_HOME/aurora/audit"
printf '{"network":true}\n' >"$XDG_CONFIG_HOME/aurora/policies/org.aurora.Store.json"
device_reference permissions 3 'body_stops=6 stop_height=70 .*visible=true focus=permission-open-org.aurora.Files$'
stop_scene

configure '{"text_size":125,"dark":false,"high_contrast":true}'
scene permissions 800x600 permissions-compact
backtab 1
expect_layout 0 'page=Permissions width=698 height=520 nav=176 scale=1.25 .*body_stops=6 stop_height=70 .*visible=true focus=permission-open-org.aurora.VeryLongApplicationSpaceName$'
capture permissions-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'scale=1.5 .*stop_height=84 .*visible=true focus=permission-open-org.aurora.VeryLongApplicationSpaceName$'
capture permissions-compact-150
key 28
expect_layout 0 'page=Permissions .*body_stops=5 .*visible=true focus=app-network-2$'
capture permissions-detail-150
[[ ! -e "$XDG_CONFIG_HOME/aurora/policies/org.aurora.VeryLongApplicationSpaceName.json" ]]
key 57
policy="$XDG_CONFIG_HOME/aurora/policies/org.aurora.VeryLongApplicationSpaceName.json"
audit="$XDG_STATE_HOME/aurora/audit/apps.log"
for _ in {1..40}; do
    if jq -e '.network == true' "$policy" >/dev/null 2>&1 && grep -q '"event":"policy"' "$audit"; then break; fi
    sleep .1
done
jq -e '.network == true' "$policy" >/dev/null
[[ $(stat -c %a "$policy") == 600 ]]
grep -q '"event":"policy"' "$audit"
stop_scene

permissions_home="$tmp/permissions-home"
mkdir -p "$permissions_home/.var/app/org.chromium.Chromium" "$permissions_home/.var/app/com.example.App00"
for index in {1..8}; do
    mkdir -p "$XDG_DATA_HOME/aurora/apps/com.example.App0$index"
done
chromium_policy="$XDG_CONFIG_HOME/aurora/policies/org.chromium.Chromium.json"
policy_only="$XDG_CONFIG_HOME/aurora/policies/org.example.PolicyOnly.json"
printf '{"network":true}\n' >"$chromium_policy"
printf '{"network":false}\n' >"$policy_only"
configure '{"text_size":100,"reduce_motion":true}'
HOME="$permissions_home" scene permissions 1440x900 permissions-flatpak
expect_layout 0 'page=Permissions width=1118 height=684 .*scroll=0 .*body_stops=17 '
expect_layout 0 'settings-permissions spaces=14 '
capture permissions-flatpak-top
before=$(wc -l <"$app_log")
key 109
expect_layout "$before" 'page=Permissions .*scroll=[1-9][0-9]* .*body_stops=17 '
capture permissions-flatpak-scrolled
backtab 2
expect_layout 0 'visible=true focus=permission-open-org.chromium.Chromium$'
key 28
expect_layout 0 'page=Permissions .*scroll=0 .*visible=true focus=app-network-12$'
jq -e '.network == true' "$chromium_policy" >/dev/null
capture permissions-flatpak-detail
key 57
for _ in {1..40}; do
    if jq -e '.network == false' "$chromium_policy" >/dev/null; then break; fi
    sleep .1
done
before=$(wc -l <"$app_log")
key 1
expect_layout "$before" 'page=Permissions .*scroll=[1-9][0-9]* .*visible=true focus=permission-open-org.chromium.Chromium$'
capture permissions-flatpak-return
jq -e '.network == false' "$chromium_policy" >/dev/null
jq -e '.network == false' "$policy_only" >/dev/null
grep -q '"id":"org.chromium.Chromium".*"network":false' "$audit"
stop_scene
rm -f -- "$chromium_policy" "$policy_only"
for index in {1..8}; do
    rmdir "$XDG_DATA_HOME/aurora/apps/com.example.App0$index"
done

# Exercise UI transitions against a controlled status fixture. The normal
# settings-updates scene independently exercises the real D-Bus service.
export AURORA_TEST_UPDATES="$tmp/update-fixture.json"
cat >"$tmp/commands/dbus-send" <<'EOF'
#!/usr/bin/env sh
set -eu
method=
reboot=
for arg do
    case "$arg" in
        org.aurora.Update1.*) method=$arg ;;
        boolean:true) reboot=$arg ;;
    esac
done
case "$method" in
    org.aurora.Update1.GetStatus) cat "$AURORA_TEST_UPDATES" ;;
    org.aurora.Update1.CheckSystem)
        printf '{"phase":"idle","update_available":true,"current":"ghcr.io/whitecostume/aurora:latest"}\n' >"$AURORA_TEST_UPDATES" ;;
    org.aurora.Update1.Download)
        printf '{"phase":"downloading","progress":0.62,"download_bytes_per_second":12500000,"current":"ghcr.io/whitecostume/aurora:latest"}\n' >"$AURORA_TEST_UPDATES" ;;
    org.aurora.Update1.Apply)
        [ "$reboot" = boolean:true ]
        printf '{"phase":"rebooting","current":"ghcr.io/whitecostume/aurora:latest"}\n' >"$AURORA_TEST_UPDATES" ;;
    *) exit 1 ;;
esac
EOF
chmod +x "$tmp/commands/dbus-send"
export PATH="$tmp/commands:$PATH"
printf '{"phase":"idle","update_available":true,"current":"ghcr.io/whitecostume/aurora:latest","message":"Signed image available"}\n' >"$AURORA_TEST_UPDATES"
device_reference updates 3 'body_stops=3 stop_height=34 .*visible=true focus=update-check$'
# At the reference window size, activate Download and change only the
# service's rate. The same row and meter must survive each 500 ms poll.
key 15
before=$(wc -l <"$app_log")
key 28
expect_layout "$before" 'settings-download row=66 detail_height=18 meter_height=6 rate=12.5 MB/s$'
expect_layout "$before" 'page=Updates width=1118 height=684 nav=224 scale=1.5 .*body_stops=2 .*visible=true focus=update-check$'
device_variants updates-speed
for sample in '512000 512.0 KB/s' '0 0 B/s'; do
    before=$(wc -l <"$app_log")
    jq ".download_bytes_per_second = ${sample%% *}" "$AURORA_TEST_UPDATES" >"$tmp/next.json"
    mv "$tmp/next.json" "$AURORA_TEST_UPDATES"
    expect_layout "$before" "settings-download row=66 detail_height=18 meter_height=6 rate=${sample#* }$"
done
stop_scene

printf '{"phase":"idle","update_available":true,"current":"ghcr.io/whitecostume/aurora:latest"}\n' >"$AURORA_TEST_UPDATES"
configure '{"text_size":125,"dark":false,"high_contrast":true}'
scene updates 800x600 updates-compact
backtab 1
expect_layout 0 'page=Updates width=698 height=520 nav=176 scale=1.25 .*body_stops=3 stop_height=34 .*visible=true focus=update-rollback$'
capture updates-compact-125
before=$(wc -l <"$app_log")
configure '{"text_size":150,"dark":false,"high_contrast":true}'
expect_layout "$before" 'scale=1.5 scroll=[1-9][0-9]* .*stop_height=39 .*visible=true focus=update-rollback$'
capture updates-compact-150
backtab 2
expect_layout "$before" 'focus=update-check$'
before=$(wc -l <"$app_log")
key 28
expect_layout "$before" 'settings-updates phase=checking'
expect_layout "$before" 'settings-updates phase=idle .*available=true'
jq -e '.phase == "idle" and .update_available' "$AURORA_TEST_UPDATES" >/dev/null
before=$(wc -l <"$app_log")
key 15
expect_layout "$before" 'focus=update-download$'
before=$(wc -l <"$app_log")
key 28
expect_layout "$before" 'settings-updates phase=downloading progress=0.62'
expect_layout "$before" 'settings-download row=66 detail_height=18 meter_height=6 rate=12.5 MB/s$'
expect_layout "$before" 'body_stops=2 .*visible=true focus=update-check$'
capture updates-downloading-150
before=$(wc -l <"$app_log")
printf '{"phase":"staged","staged":"aurora:latest@sha256:3b9a6b2621c8b762f4dc48225a297715"}\n' >"$AURORA_TEST_UPDATES"
expect_layout "$before" 'settings-updates phase=staged'
key 15
expect_layout "$before" 'body_stops=3 .*visible=true focus=update-install$'
capture updates-staged-150
before=$(wc -l <"$app_log")
key 57
expect_layout "$before" 'settings-updates phase=rebooting'
stop_scene

configure '{"text_size":150}'
printf 'Update service unavailable\n' >"$AURORA_TEST_UPDATES"
scene updates 1440x900 updates-unavailable
expect_layout 0 'settings-updates phase=unknown'
capture updates-unavailable-150
stop_scene
export PATH=$test_path
echo "Settings accessibility scenes passed: $out"
