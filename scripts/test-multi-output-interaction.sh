#!/usr/bin/env bash
# Two Studio-sized outputs with independent chrome. Real pointer events go
# through RemoteDesktop so these assertions use the same path as desktop input.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-portal -p aurora-test-client
tmp=$(mktemp -d /tmp/aurora-multi-interaction.XXXXXX)
out="$tmp/captures"
scale="${1:-1}"
case "$scale" in
    1) size=2880x1028; report=multi-output ;;
    1.5) size=4320x1542; report=multi-output-150 ;;
    2) size=5760x2056; report=multi-output-200 ;;
    *) exit 2 ;;
esac
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_SESSION_FILE="$tmp/session.json" WAYLAND_DISPLAY=aurora-multi-interaction
export AURORA_PORTAL_AUTO_APPROVE=1 AURORA_ASSET_DIR="$PWD/resources/assets"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora"
pids=()
cleanup() {
    local status=$?
    if ((status != 0)); then tail -n 30 -- "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    # Preserve screenshots after timing-sensitive checks on the native FS.
    mkdir -p "$PWD/out/$report"
    cp -R "$out/." "$PWD/out/$report/"
    rm -rf "$tmp"
    return "$status"
}
trap cleanup EXIT
bin="$tmp/bin"
stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-portal aurora-test-client
settings() {
    printf '{"dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s,"dock_pins":%s}\n' \
        "$1" "$2" "$3" "$4" "${5:-null}" \
        > "$XDG_CONFIG_HOME/aurora/settings.json"
}
settings true 2 true false
RUST_LOG=aurora_comp=info "$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" --test-place 130,150 >"$tmp/comp.log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-shell" >"$tmp/shell.log" 2>&1 & shell=$!; pids+=("$shell")
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/comp.log" "shell connected"
"$bin/aurora-test-client" --app-id org.aurora.SceneMoved --color 1FC97A >"$tmp/moved.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/comp.log" "test hook: placed window"

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/scene/outputs"
app=org.aurora.TestClient
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
for _ in {1..100}; do
    gdbus introspect --session --dest "$service" --object-path "$object" >/dev/null 2>&1 && break
    sleep .03
done
[[ $(call CreateSession "$object/request/scene/one" "$session" "$app" '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/scene/two" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/scene/three" "$session" "$app" '' '{}') == *'uint32 0'* ]]
px=0 py=0
move() {
    call NotifyPointerMotion "$session" '{}' "$(($1-px)).0" "$(($2-py)).0" >/dev/null
    px=$1 py=$2
}
button() { call NotifyPointerButton "$session" '{}' "${2:-272}" "$1" >/dev/null; }
click() { move "$1" "$2"; button 1 "${3:-272}"; button 0 "${3:-272}"; }
key() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
escape() { key 1 1; key 1 0; }
super_digit() { key 125 1; key "$1" 1; key "$1" 0; key 125 0; }
control() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$1" "$2" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(8)
    connection.connect(sys.argv[1])
    connection.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(connection.makefile().readline())["ok"]
    request = dict(json.loads(sys.argv[3]), kind=sys.argv[2])
    connection.sendall(json.dumps(request).encode() + b"\n")
    reply = json.loads(connection.makefile().readline())
    assert reply["ok"], reply
    print(reply.get("data", ""))
PY
}
capture() {
    control screenshot "{\"path\":\"$out/$1.png\"}" >/dev/null
    [[ $(identify -format '%wx%h' "$out/$1.png") == "$size" ]]
}
geometry() {
    python3 - "$AURORA_SESSION_FILE" <<'PY'
import json, sys
items = json.load(open(sys.argv[1]))["windows"]
window = next(item for item in items if item["app_id"] == "org.aurora.SceneMoved")
print(*(window[key] for key in ("x", "y", "width", "height", "workspace")))
PY
}

# Use the same virtual connector name on both attachments, as on DRM.
control display.attach "{\"spec\":\"1440x900+1440+128@$scale\"}" >/dev/null
wait_for_log "$tmp/shell.log" "dock created for output 1"
capture before
# Match the dual-none reference: the primary stays on 1 while the secondary
# selects 2. The window starts on the primary and must remain visible.
click 1494 144
wait_for_log "$tmp/shell.log" 'output_workspaces=\[0, 1\]'
capture workspace-split-before-drag
# The pointer has crossed the seam, but the window's left edge is still on
# the first output. Local work area on the right starts at (1440+88,128+32).
move 500 167
button 1
move 1435 300
capture preview-primary
move 1445 300
capture preview-secondary
move 1550 300
capture during-drag
button 0
for _ in {1..40}; do
    if [[ -s "$AURORA_SESSION_FILE" ]]; then
        read -r x y w h workspace <<<"$(geometry)"
        [[ "$x" == 1528 ]] && break
    fi
    sleep .08
done
[[ "$x $y $w $h $workspace" == '1528 283 800 520 1' ]]
capture after-drag
# Validate actual framebuffer pixels before continuing the 1x-only cases.
python3 - "$out" "$scale" <<'PY_DRAG'
import os, subprocess, sys
folder, scale = sys.argv[1], float(sys.argv[2])
def crop(scene, x, y, w=1, h=1):
    x, y, w, h = (round(n * scale) for n in (x, y, w, h))
    return subprocess.check_output([
        "convert", os.path.join(folder, scene+".png"), "-crop", f"{w}x{h}+{x}+{y}",
        "+repage", "-depth", "8", "rgb:-"
    ])
# The preview belongs to one output at a time. Sample exposed wallpaper
# above the moving frame, outside the ribbon and the window shadow.
for x, scene, other in ((1000, "preview-primary", "preview-secondary"),
                         (2010, "preview-secondary", "preview-primary")):
    def sample(name):
        return crop(name, x, 195, 12, 12)
    clear = sample("workspace-split-before-drag")
    assert sample(scene) != clear, f"missing snap preview at {x}"
    assert sample(other) == sample("during-drag") == clear, f"stale preview at {x}"
# The green client must span both sides of the seam until the button is
# released. Sample below its header, clear of both Docks and the pointer.
for x in (1380, 1610):
    red, green, blue = crop("during-drag", x, 440)[:3]
    assert green > blue + 30 and blue > red + 30, f"drag clipped at x={x}"
# The previous position on the primary must return to wallpaper, including
# the trailing edge of the shadow when the window lands on the secondary.
for x in (1170, 1220, 1380):
    assert crop("after-drag", x, 440, 20, 60) == crop(
        "workspace-split-before-drag", x, 440, 20, 60
    ), f"stale drag pixels at x={x}"
PY_DRAG
if [[ $scale != 1 ]]; then
    echo "Mixed scale 1x + ${scale}x drag and restoration passed"
    exit 0
fi

# Right-click and open the launcher from the actual secondary Dock.
click 1480 292 273
capture secondary-menu
escape
click 1480 234
wait_for_log "$tmp/shell.log" "launcher open"
capture secondary-launcher
escape
wait_for_log "$tmp/shell.log" "launcher closed"

click "$((x+w-125))" "$((y+17))"
wait_for_log "$tmp/shell.log" "fullscreen output=1 active=true app=org.aurora.SceneMoved"
wait_for_log "$tmp/shell.log" "chrome input disabled on output 1"
wait_for_log "$tmp/shell.log" "dock input disabled on output 1"
# Disabling input precedes the first commit of the new layer surface.
wait_for_log "$tmp/shell.log" "fullscreen chip opened on Aurora-virtual-1"
for _ in {1..8}; do
    capture secondary-fullscreen
    if [[ $(convert "$out/secondary-fullscreen.png" -format '%[fx:p{2866,153}!=p{2490,153}]' info:) == 1 ]]; then
        break
    fi
done
! grep -q 'input disabled on output 0' "$tmp/shell.log"

# The capsule times out. The same y-relative edge on the primary must not
# reveal it, and y=129 on the vertically offset secondary must reveal it.
move 1400 1
"$bin/aurora-test-client" --app-id org.aurora.ScenePrimary --color 285DEC >"$tmp/primary.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/shell.log" "fullscreen chip hidden"
move 1400 1
sleep .25
! grep -q 'fullscreen chip summoned' "$tmp/shell.log"
move 2850 129
wait_for_log "$tmp/shell.log" "fullscreen chip summoned"
capture secondary-resummoned
click 2775 153
wait_for_log "$tmp/shell.log" "fullscreen output=1 active=false app=org.aurora.SceneMoved"
capture secondary-restored
[[ "$(geometry)" == "$x $y $w $h 1" ]]

# The maximized secondary window covers the released band while its Dock
# stays hidden. Revealing it must not resize the window or affect output 0.
click "$((x+w-57))" "$((y+17))"
wait_for_log "$tmp/comp.log" 'toggling maximize'
move 2220 580
sleep .45
capture secondary-dock-hidden
read -r max_x max_y max_w max_h max_workspace <<<"$(geometry)"
[[ "$max_x $max_y" == '1440 160' ]]
move 1441 386
sleep .12
capture secondary-dock-before-dwell
sleep .5
capture secondary-dock-revealed
[[ "$(geometry)" == "$max_x $max_y $max_w $max_h $max_workspace" ]]
move 2220 580
sleep .45
capture secondary-dock-hidden-again

# The .dock starts at local y=76 and is 618 px high with the six default
# pins, two running apps and Settings. Stay on the edge when crossing into
# the top and bottom rows to exercise vertical motion within the 2 px strip.
dock_boundary() {
    move 2220 580
    sleep .45
    move 1441 "$1"
    sleep .6
    capture "secondary-dock-outside-$1"
    move 1441 "$2"
    sleep .6
    capture "secondary-dock-inside-$2"
}
dock_boundary 203 204
dock_boundary 822 821

# Removing the six pins leaves just the two running apps and Settings. The
# bottom boundary moves up by six 51 px rows while the window stays maximized.
settings true 2 true false '["org.aurora.Settings"]'
sleep .45
dock_boundary 516 515
settings true 2 true false
move 2220 580
sleep .45
[[ "$(geometry)" == "$max_x $max_y $max_w $max_h $max_workspace" ]]

for variant in dark light blue violet amber reduce-transparency; do
    case "$variant" in
        light) settings false 2 false false ;;
        blue) settings true 0 false false ;;
        violet) settings true 1 false false ;;
        amber) settings true 3 false false ;;
        reduce-transparency) settings true 2 false true ;;
        *) settings true 2 false false ;;
    esac
    sleep .45
    capture "secondary-dock-hidden-$variant"
    move 1441 821
    sleep .85
    capture "secondary-dock-revealed-$variant"
    move 2220 580
    sleep .45
done

move 2150 177
button 1; button 0; button 1; button 0
for _ in {1..30}; do
    restored="$(geometry)"
    [[ "$restored" == "$x $y $w $h 1" ]] && break
    sleep .08
done
[[ "$restored" == "$x $y $w $h 1" ]] || {
    echo "maximized window restored to $restored, expected $x $y $w $h 1" >&2
    exit 1
}

# Fullscreen and chrome still use the expected output with each theme setting.
for variant in light blue violet amber reduce-transparency; do
    case "$variant" in
        light) settings false 2 false false ;;
        blue) settings true 0 false false ;;
        violet) settings true 1 false false ;;
        amber) settings true 3 false false ;;
        reduce-transparency) settings true 2 false true ;;
    esac
    sleep .45
    click "$((x+w-125))" "$((y+17))"
    sleep .65
    capture "secondary-fullscreen-$variant"
    click 2775 153
    sleep .65
done

# Capture each delivered theme state with distinct chips and visible clients on
# both screens. The position of the other screen's client stays constant.
for variant in dark light blue violet amber reduce-motion reduce-transparency; do
    case "$variant" in
        dark) settings true 2 false false ;;
        light) settings false 2 false false ;;
        blue) settings true 0 false false ;;
        violet) settings true 1 false false ;;
        amber) settings true 3 false false ;;
        reduce-motion) settings true 2 true false ;;
        reduce-transparency) settings true 2 false true ;;
    esac
    sleep .45
    capture "workspace-split-$variant"
done

# A pointer click and a keyboard shortcut change only the targeted output.
settings true 2 true false
sleep .45
click 1465 144
sleep .22
wait_for_log "$tmp/shell.log" 'output_workspaces=\[0, 0\]'
capture workspace-secondary-empty
move 2150 504
super_digit 3
sleep .22
capture workspace-secondary-returned
move 600 400
super_digit 4
wait_for_log "$tmp/shell.log" 'output_workspaces=\[2, 1\]'
capture workspace-primary-empty
super_digit 2
sleep .22
capture workspace-primary-returned

# The four overview columns belong to the selected screen. Clicking a column
# on the offset output uses global pointer coordinates and local layout.
click 1749 144
wait_for_log "$tmp/comp.log" 'opening overview'
capture workspace-secondary-overview
click 2240 340
wait_for_log "$tmp/shell.log" 'output_workspaces=\[0, 2\]'
capture workspace-secondary-column-selected
click 1494 144

# A sliding secondary window and its wallpaper may never draw on the primary
# side of the seam, even when switching toward the right.
settings true 2 false false
sleep .45
capture workspace-animation-before
click 1465 144
capture workspace-animation-during
sleep .65
click 1494 144
sleep .65

fullscreen_entries=$(grep -c 'fullscreen output=1 active=true' "$tmp/shell.log")
click "$((x+w-125))" "$((y+17))"
for _ in {1..50}; do
    [[ $(grep -c 'fullscreen output=1 active=true' "$tmp/shell.log") -gt "$fullscreen_entries" ]] && break
    sleep .1
done
[[ $(grep -c 'fullscreen output=1 active=true' "$tmp/shell.log") -gt "$fullscreen_entries" ]]

# Leaving a fullscreen workspace restores that screen's ribbon. Returning
# restores its fullscreen presentation without changing the primary.
move 2150 504
super_digit 2
sleep .65
capture workspace-fullscreen-hidden
super_digit 3
sleep .65
capture workspace-fullscreen-returned
control display.detach '{"output":"Aurora-virtual-1"}' >/dev/null
control screenshot "{\"path\":\"$out/detached.png\"}" >/dev/null
[[ $(identify -format '%wx%h' "$out/detached.png") == 1440x900 ]]
read -r detached_x detached_y detached_w detached_h detached_workspace <<<"$(geometry)"
[[ "$detached_workspace" == 0 ]]
(( detached_x >= 88 && detached_x + detached_w + 2 <= 1440 ))
(( detached_y >= 32 && detached_y + detached_h + 36 <= 900 ))
shell_checkpoint=$(wc -l <"$tmp/shell.log")
control display.attach '{"spec":"1440x900+1440+128"}' >/dev/null
for _ in {1..50}; do
    if [[ $(grep -c 'dock created for output 1' "$tmp/shell.log") == 2 ]] &&
        tail -n "+$((shell_checkpoint + 1))" "$tmp/shell.log" |
            grep -F 'output_workspaces=[0, 1]' >/dev/null; then
        break
    fi
    sleep .1
done
tail -n "+$((shell_checkpoint + 1))" "$tmp/shell.log" |
    grep -F 'output_workspaces=[0, 1]' >/dev/null
[[ $(grep -c 'dock created for output 1' "$tmp/shell.log") == 2 ]]
kill -0 "$shell"
# A new output's snapshot can arrive before its ribbon commits a buffer.
# Wait for the selected dot to be visible on the second ribbon as well.
for _ in {1..20}; do
    capture reattached
    read -r primary_dot secondary_dot < <(
        convert "$out/reattached.png" -format '%[pixel:p{20,16}] %[pixel:p{1483,144}]\n' info:
    )
    if [[ "$primary_dot" == "$secondary_dot" ]]; then
        break
    fi
    sleep .1
done
python3 - "$out" <<'PY'
import os, subprocess, sys
folder = sys.argv[1]
def crop(scene, x, y, w=1, h=1):
    return subprocess.check_output([
        "convert", os.path.join(folder, scene+".png"), "-crop", f"{w}x{h}+{x}+{y}",
        "+repage", "-depth", "8", "rgb:-"
    ])
full = "secondary-fullscreen"
assert crop(full, 24, 90, 45, 45) == crop("after-drag", 24, 90, 45, 45), "primary Dock changed"
assert crop(full, 5, 2, 115, 28) == crop("after-drag", 5, 2, 115, 28), "primary ribbon changed"
for variant in ("", "-light", "-blue", "-violet", "-amber", "-reduce-transparency"):
    frame = full + variant
    assert crop(frame, 1470, 306) == crop(frame, 1534, 306), f"{frame}: Dock still covers the client"
    plain = crop(frame, 2490, 153)
    assert crop(frame, 2866, 153) != plain, f"{frame}: missing capsule inside 12 px margin"
    assert crop(frame, 2869, 153) == plain, f"{frame}: capsule extends past 12 px margin"
    assert crop(frame, 2750, 137) == crop(frame, 2490, 137), f"{frame}: capsule starts above 10 px"
    assert crop(frame, 2750, 171) == crop(frame, 2490, 171), f"{frame}: capsule exceeds 32 px height"
assert crop("secondary-menu", 1518, 300, 145, 38) != crop("after-drag", 1518, 300, 145, 38), "menu did not open on the secondary"
assert crop("secondary-launcher", 2000, 240, 240, 60) != crop("after-drag", 2000, 240, 240, 60), "launcher did not open on the secondary"
assert crop("secondary-resummoned", 2866, 153) == crop(full, 2866, 153)
hidden = "secondary-dock-hidden"
revealed = "secondary-dock-revealed"
primary = (24, 90, 45, 45)
dock = (1464, 222, 45, 45)
assert crop(hidden, *primary) == crop(revealed, *primary), "primary Dock changed during reveal"
assert crop(hidden, *dock) == crop("secondary-dock-before-dwell", *dock), "secondary Dock revealed immediately"
assert crop(hidden, *dock) != crop(revealed, *dock), "left-edge dwell did not reveal the Dock"
assert crop(hidden, *dock) == crop("secondary-dock-hidden-again", *dock), "secondary Dock stayed visible"
for outside, inside in ((203, 204), (822, 821), (516, 515)):
    assert crop(hidden, *dock) == crop(f"secondary-dock-outside-{outside}", *dock), f"Dock revealed outside its height at y={outside}"
    assert crop(hidden, *dock) != crop(f"secondary-dock-inside-{inside}", *dock), f"Dock stayed hidden within its height at y={inside}"
for variant in ("dark", "light", "blue", "violet", "amber", "reduce-transparency"):
    before = f"secondary-dock-hidden-{variant}"
    after = f"secondary-dock-revealed-{variant}"
    assert crop(before, *dock) != crop(after, *dock), f"{variant}: bottom-edge dwell did not reveal the Dock"
    for y in (203, 822):
        assert crop(before, 1485, y) == crop(after, 1485, y), f"{variant}: Dock extends outside its height at y={y}"
# prototype.html .c-topbar and .ws-chip.on::before. Four original ribbon
# slots, each with a 4px dot only for that output's selected workspace.
def chip(scene, screen, index):
    # Only the selected chip expands. Each preceding chip is 20px + 3px gap.
    return crop(scene, 20 + index * 23 + screen * 1440, 16 + screen * 128)

for variant in ("dark", "light", "blue", "violet", "amber", "reduce-motion", "reduce-transparency"):
    scene = f"workspace-split-{variant}"
    primary_dot = chip(scene, 0, 0)
    secondary_dot = chip(scene, 1, 1)
    assert primary_dot == secondary_dot, f"{variant}: the two active dots do not use the same accent"
    assert all(chip(scene, screen, index) != primary_dot
               for screen, selected in ((0, 0), (1, 1))
               for index in range(4) if index != selected), f"{variant}: inactive chip is highlighted"
    assert crop(scene, 0, 32) != crop(scene, 0, 31), f"{variant}: missing 32px ribbon boundary"

baseline = "workspace-split-reduce-motion"
primary_client = (555, 444)
secondary_client = (1810, 444)
primary_pixel = crop(baseline, *primary_client)
secondary_pixel = crop(baseline, *secondary_client)
assert primary_pixel != secondary_pixel, "expected distinctive client colours"
assert crop("workspace-secondary-empty", *primary_client) == primary_pixel
assert crop("workspace-secondary-empty", *secondary_client) != secondary_pixel
assert crop("workspace-secondary-returned", *secondary_client) == secondary_pixel
assert crop("workspace-primary-empty", *primary_client) != primary_pixel
assert crop("workspace-primary-empty", *secondary_client) == secondary_pixel
assert crop("workspace-primary-returned", *primary_client) == primary_pixel
assert crop("workspace-secondary-overview", *primary_client) == primary_pixel

# The four 560px columns start at local y=176. Check the header and the lower
# half of every column on the offset secondary, away from its test client.
for cx in (1560, 1890, 2220, 2555):
    for cy in (320, 850):
        assert crop("workspace-secondary-overview", cx, cy) != crop(baseline, cx, cy)
assert chip("workspace-secondary-column-selected", 1, 2) == chip(baseline, 1, 1)
assert crop("workspace-animation-during", 1335, 310, 96, 330) == crop(
    "workspace-animation-before", 1335, 310, 96, 330
), "the secondary workspace animation leaked onto the primary"

hidden, returned = "workspace-fullscreen-hidden", "workspace-fullscreen-returned"
assert crop(hidden, 17, 4, 107, 24) == crop(returned, 17, 4, 107, 24)
assert crop(hidden, 1457, 132, 107, 24) != crop(returned, 1457, 132, 107, 24)
assert crop(returned, 1457, 132, 107, 24) == crop(returned, 1657, 132, 107, 24)
assert chip("reattached", 0, 0) == chip("reattached", 1, 1), "secondary selection was lost on reconnect"
PY
echo "Multi-output interaction passed at 1440x900 per display ($out)"
