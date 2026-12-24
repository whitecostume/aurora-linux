#!/usr/bin/env bash
# The same .ws-chip, .ov-col and Dock paths used by Wayland apps must also
# work for X11 clients. The captures use the 1440x900 Studio baseline.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh

for command in Xwayland xeyes xwininfo xprop xclip cc python3 gdbus jq convert identify; do
    command -v "$command" >/dev/null || { echo "X11 workspace test requires $command" >&2; exit 1; }
done
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp -p aurora-portal -p aurora-shell -p aurora-test-client

tmp=$(mktemp -d /tmp/aurora-x11-workspaces.XXXXXX)
out="$PWD/out/x11-workspaces"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export XDG_DATA_DIRS="$tmp/share" AURORA_SESSION_FILE="$tmp/session.json"
export WAYLAND_DISPLAY=aurora-x11-workspaces AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_XWAYLAND_DISPLAY_FILE="$tmp/display" AURORA_ASSET_DIR="$PWD/resources/assets"
unset DISPLAY
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_DIRS/applications"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 30 -- "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
bin="$tmp/bin"
stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-portal aurora-test-client
cat >"$tmp/ewmh.c" <<'EOF'
#include <stdlib.h>
#include <string.h>
#include <X11/Xatom.h>
#include <X11/Xlib.h>
#include <X11/Xutil.h>

int main(int argc, char **argv) {
    if (argc != 4 && !(argc == 2 && !strcmp(argv[1], "csd"))) return 1;
    Display *display = XOpenDisplay(NULL);
    if (!display) return 1;
    if (argc == 2) {
        Window client = XCreateSimpleWindow(display, DefaultRootWindow(display),
                                             200, 150, 640, 420, 0, 0, 0x00aa88);
        Atom motif = XInternAtom(display, "_MOTIF_WM_HINTS", False);
        unsigned long hints[] = {2, 0, 0, 0, 0};
        XChangeProperty(display, client, motif, motif, 32, PropModeReplace,
                        (unsigned char *)hints, 5);
        XSizeHints limits = {.flags = PMinSize | PMaxSize, .min_width = 410,
                             .min_height = 280, .max_width = 920, .max_height = 600};
        XSetWMNormalHints(display, client, &limits);
        XStoreName(display, client, "CSD Limits");
        XMapWindow(display, client);
        XEvent next;
        for (;;) XNextEvent(display, &next);
    }
    Window window = strtoul(argv[1], NULL, 0);
    if (strcmp(argv[2], "resize") == 0) {
        XMoveResizeWindow(display, window, 300, 240, 200, 180);
    } else {
        XEvent event = {0};
        event.xclient.type = ClientMessage;
        event.xclient.display = display;
        event.xclient.window = window;
        event.xclient.message_type = XInternAtom(display, "_NET_WM_STATE", False);
        event.xclient.format = 32;
        event.xclient.data.l[0] = strtol(argv[2], NULL, 0);
        event.xclient.data.l[1] = XInternAtom(display, argv[3], False);
        if (strcmp(argv[3], "_NET_WM_STATE_MAXIMIZED_VERT") == 0) {
            event.xclient.data.l[2] = XInternAtom(display, "_NET_WM_STATE_MAXIMIZED_HORZ", False);
        }
        event.xclient.data.l[3] = 1; // The request comes from a normal application.
        XSendEvent(display, DefaultRootWindow(display), False,
                   SubstructureRedirectMask | SubstructureNotifyMask, &event);
    }
    XCloseDisplay(display);
    return 0;
}
EOF
cc -O2 -Wall -Wextra -o "$tmp/ewmh" "$tmp/ewmh.c" -lX11
cat >"$XDG_DATA_DIRS/applications/xeyes.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Eyes
Exec=xeyes
StartupWMClass=XEyes
EOF
settings() {
    printf '{"text_size":100,"dock_pins":["xeyes"],"dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s}\n' \
        "$@" >"$XDG_CONFIG_HOME/aurora/settings.json"
}
settings true 2 true false
NO_COLOR=1 RUST_LOG=aurora_comp=debug "$bin/aurora-comp" --backend headless --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-shell" >"$tmp/shell.log" 2>&1 & shell_pid=$!; pids+=("$shell_pid")
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/comp.log" "shell connected"
for _ in {1..100}; do [[ ! -s "$tmp/display" ]] || break; sleep .05; done
[[ -s "$tmp/display" ]]
export DISPLAY
DISPLAY=$(<"$tmp/display")

source scripts/lib-scene-input.sh
control() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$1" "$2" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(10)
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
    capture_headless "$out/$1.png"
    [[ $(identify -format '%wx%h' "$out/$1.png") == "${2:-1440x900}" ]]
}
capture_secondary_fullscreen() {
    # The X11 configure and the shell's first chip buffer arrive separately.
    # Wait for both. The moving pupil can cover one sample but not both.
    local scene=$1
    for _ in {1..20}; do
        capture "$scene" 2880x1028
        if [[ "$(convert "$out/$scene.png" -format '%[fx:(p{1700,430}.r==1||p{1780,700}.r==1)&&p{2866,153}.r>0]' info:)" == 1 ]]; then
            return 0
        fi
        sleep .05
    done
    echo "Missing fullscreen client or chip in $scene" >&2
    return 1
}
wait_for_fullscreen_capsules() {
    local scene="$1" primary secondary
    # The opening event precedes Wayland configure and the first buffer.
    # Wait for both capsules to paint before keeping the reference capture.
    for _ in {1..30}; do
        capture "$scene" 2880x1028
        read -r primary secondary <<<"$(convert "$out/$scene.png" \
            -format '%[fx:round(255*p{1426,24}.r)] %[fx:round(255*p{2866,153}.r)]' info:)"
        if [[ "$primary" != '22' && "$secondary" != '0' ]]; then return 0; fi
        sleep .05
    done
    echo "Both fullscreen capsules did not paint in $scene" >&2
    return 1
}
snapshot() {
    for _ in {1..80}; do
        if control snapshot '{}' | jq -e --argjson id "$id" "$1" >/dev/null; then return; fi
        sleep .05
    done
    control snapshot '{}' >&2
    return 1
}

# A client that paints its own frame keeps the same content origin on
# every configure. Exercise both limits within one uninterrupted grab.
"$tmp/ewmh" csd >"$tmp/csd.log" 2>&1 &
csd=$!
pids+=("$csd")
id=0
snapshot 'any(.windows[]; .title == "CSD Limits")'
expect_geometry() {
    local info
    for _ in {1..40}; do
        info=$(LC_ALL=C xwininfo -name "CSD Limits")
        if [[ $(awk '/Absolute upper-left X:|Absolute upper-left Y:|^  Width:|^  Height:/ {print $NF}' <<<"$info" | paste -sd, -) == "200,150,$1,$2" ]]; then return; fi
        sleep .05
    done
    echo "$info" >&2
    return 1
}
expect_geometry 640 420
move 838 568
button 1
move 490 350
expect_geometry 410 280
move 1300 850
expect_geometry 920 600
button 0
expect_geometry 920 600
kill "$csd"
wait "$csd" || true
snapshot '(.windows | length) == 0'
move 0 0
xeyes +shape -geometry 300x220+200+150 -bg '#2a9a41' -title 'Workspace Eyes' >"$tmp/eyes.log" 2>&1 &
eyes=$!
pids+=("$eyes")
snapshot 'any(.windows[]; .title == "Workspace Eyes")'
id=$(control snapshot '{}' | jq -er '.windows[] | select(.title == "Workspace Eyes") | .id')
snapshot '.active == $id and .windows[0].workspace == 0'
capture visible

# Map a native client over an existing X11 window. Check the actual overlap,
# the order published to Shell and pointer targeting on both sides.
"$bin/aurora-test-client" --app-id org.aurora.StackTest --color 285DEC >"$tmp/native.log" 2>&1 &
native=$!
pids+=("$native")
front_native='(.windows | length == 2) and .windows[-1].app_id == "org.aurora.StackTest" and .windows[-1].active and .windows[-1].id == .active'
front_x11='(.windows | length == 2) and .windows[-1].id == $id and .active == $id and .windows[-1].active'
snapshot "$front_native"
capture native-front
overlap() { convert "$out/$1.png" -crop 30x30+310+230 +repage -depth 8 rgb:- | cksum; }
click 330 240
snapshot "$front_native"
click 230 123
snapshot "$front_x11"
capture x11-front
[[ $(overlap native-front) != "$(overlap x11-front)" ]]
click 330 240
snapshot "$front_x11"
click 160 250
snapshot "$front_native"
capture native-raised
[[ $(overlap native-front) == "$(overlap native-raised)" ]]
key 56 1; key 15 1; key 15 0; key 56 0
snapshot "$front_x11"
key 56 1; key 15 1; key 15 0; key 56 0
snapshot "$front_native"
kill "$native"
wait "$native" || true
unset 'pids[-1]'
snapshot '(.windows | length == 1) and .active == $id'

# Transfer an actual UTF-8 selection in each direction. The native holder
# uses a space before charset, while XWayland translates UTF8_STRING without it.
hold_native() {
    : >"$tmp/holder.log"
    "$bin/aurora-shell" --probe-data-control-hold --seconds 30 --text "$1" "${@:2}" \
        >"$tmp/holder.log" 2>&1 &
    pids+=("$!")
    wait_for_log "$tmp/holder.log" 'data-control holding'
}
read_x11() { timeout 3 xclip -selection clipboard -out -target UTF8_STRING 2>/dev/null; }
hold_native 'Aurora 剪贴板'
for _ in {1..40}; do
    if [[ $(read_x11) == 'Aurora 剪贴板' ]]; then break; fi
    sleep .05
done
[[ $(read_x11) == 'Aurora 剪贴板' ]]
printf 'X11 音乐' | xclip -selection clipboard -in -quiet >"$tmp/xclip.log" 2>&1 &
pids+=("$!")
timeout 7 "$bin/aurora-shell" --probe-data-control-read --mime 'text/plain;charset=utf-8' \
    >"$tmp/read.log" 2>&1
grep -Fxq 'data-control read bytes=X11 音乐' "$tmp/read.log"
hold_native 'private' --sensitive
# Wait for the X server to acknowledge the ownership change. Reading the
# old X11 selection during handoff does not exercise the Wayland proxy.
for _ in {1..60}; do
    value=$(read_x11 || true)
    [[ "$value" == 'X11 音乐' ]] || break
    sleep .05
done
[[ -z "$value" ]]
[[ -z $(read_x11) ]]
hold_native 'foreground only'
for _ in {1..40}; do
    if [[ $(read_x11) == 'foreground only' ]]; then break; fi
    sleep .05
done
[[ $(read_x11) == 'foreground only' ]]

# Switch via the ribbon's second chip. The snapshot retains the assignment
# for Dock, while the pointer and keyboard no longer target the hidden window.
click 51 16
snapshot '.output_workspaces == [1] and .active == null and .windows[0].workspace == 0'
[[ -z $(read_x11) ]]
click 330 240
snapshot '.active == null'
capture hidden
pixel() { convert "$out/$1.png" -format '%[pixel:p{330,240}]' info:; }
[[ $(pixel visible) != "$(pixel hidden)" ]]

switches=$(grep -c "opening Alt+Tab switcher" "$tmp/comp.log" || true)
# Alt+Tab has only the new window to choose from on workspace 2.
xeyes -geometry 200x140+600+170 -title 'Second Eyes' >"$tmp/second.log" 2>&1 &
second=$!
pids+=("$second")
snapshot 'any(.windows[]; .title == "Second Eyes" and .workspace == 1 and .active)'
key 56 1; key 15 1; key 15 0; key 56 0
snapshot 'any(.windows[]; .title == "Second Eyes" and .active)'
[[ $(grep -c "opening Alt+Tab switcher" "$tmp/comp.log" || true) == "$switches" ]]
settings true 2 false false
wait_for_log "$tmp/comp.log" 'appearance settings changed.*reduce_motion.*false'
# Super+Left must route through the same snap shortcut as an XDG window.
# 1440 - 88 logical work area, then two one-pixel frame borders.
key 125 1; key 105 1; key 105 0; key 125 0
for _ in {1..50}; do
    width=$(LC_ALL=C xwininfo -name 'Second Eyes' | awk '/Width:/ { print $2 }')
    [[ "$width" == 674 ]] && break
    sleep .05
done
[[ "$width" == 674 ]] || { echo "Unexpected snapped X11 width $width" >&2; exit 1; }
# Client configure jumps to 674px, while the decorated destination travels
# continuously from 202px to 676px in the common geometry springs.
wait_for_log "$tmp/comp.log" 'X11 frame motion.*settled.*true'
python3 - "$tmp/comp.log" <<'PY_MOTION'
import re, sys
log = re.sub(r"\x1b\[[0-9;]*m", "", open(sys.argv[1]).read())
frames = [int(w) for w in re.findall(r"X11 frame motion.*?width=(\d+)", log)]
assert frames and frames[-1] == 676 and any(202 < w < 676 for w in frames), frames
PY_MOTION
settings true 2 true false
wait_for_log "$tmp/comp.log" 'appearance settings changed.*reduce_motion.*true'
kill "$second"
wait "$second" || true
unset 'pids[-1]'
snapshot '.windows | length == 1'

# Switching via the Dock has to restore the window itself, even when minimized.
click 45 164
snapshot '.output_workspaces == [0] and .active == $id'
click 408 132
snapshot '.windows[0].minimized'
click 51 16
click 45 164
snapshot '.output_workspaces == [0] and .active == $id and (.windows[0].minimized | not)'
capture restored

# Four overview columns, 320 px wide, 560 px high, starting at (100,176).
# The first card sits below the first column header. Drag it to column 3,
# where the same X11 content is still selectable.
key 125 1; key 15 1; key 15 0; key 125 0
capture overview
move 245 300; button 1; move 903 300; button 0
snapshot '.windows[0].workspace == 2'
capture overview-moved
click 903 300
snapshot '.output_workspaces == [2] and .active == $id'

control display.attach '{"spec":"1440x900+1440+128"}' >/dev/null
wait_for_log "$tmp/shell.log" "dock created for output 1"
click 1491 144
snapshot '.output_workspaces == [2, 1] and .windows[0].output == 0'
move 228 131; button 1; move 1590 300; button 0
snapshot '.output_workspaces == [2, 1] and .windows[0].output == 1 and .windows[0].workspace == 1'
capture dual 2880x1028
click 1464 144
snapshot '.output_workspaces == [2, 0] and .active == null and .windows[0].workspace == 1'
capture dual-hidden 2880x1028

# Ensure the existing theme variants preserve the selected chip placement
# and the X11 ownership on the reference-sized output.
for variant in light mint blue violet amber motion transparency; do
    case "$variant" in
        light) settings false 2 true false ;;
        mint) settings true 2 true false ;;
        blue) settings true 0 true false ;;
        violet) settings true 1 true false ;;
        amber) settings true 3 true false ;;
        motion) settings true 2 false false ;;
        transparency) settings true 2 true true ;;
    esac
    sleep .55
    capture "dual-$variant" 2880x1028
    snapshot '.output_workspaces == [2, 0] and .windows[0].output == 1 and .windows[0].workspace == 1'
done

# A real EWMH request must get the same per-output ribbon and Dock behavior
# as an xdg-toplevel. The offset output matches the Studio reference size
# and catches use of y=0 as the summon edge on every screen.
settings true 2 true false
click 1491 144
move 2230 610
snapshot '.output_workspaces == [2, 1] and .active == $id'
sleep .55
capture x11-windowed 2880x1028
xid=$(LC_ALL=C xwininfo -name 'Workspace Eyes' | awk '/Window id:/ {print $4}')
x11_geometry() {
    LC_ALL=C xwininfo -id "$xid" |
        awk -F ': *' '/Absolute upper-left [XY]:|^[[:space:]]*(Width|Height):/ {
            printf "%s%s", sep, $2
            sep = " "
        }'
}
expect_geometry() {
    for _ in {1..80}; do
        [[ $(x11_geometry) != "$1" ]] || return 0
        sleep .05
    done
    echo "Expected X11 geometry $1, got $(x11_geometry)" >&2
    return 1
}
checkpoint() { shell_log_start=$(($(wc -l <"$tmp/shell.log") + 1)); }
since_checkpoint() { tail -n "+$shell_log_start" "$tmp/shell.log"; }
wait_shell() {
    local needle="$1"
    for _ in {1..100}; do
        if since_checkpoint | grep -Fq "$needle"; then return 0; fi
        sleep .05
    done
    echo "Missing shell event: $needle" >&2
    return 1
}
ewmh() { "$tmp/ewmh" "$xid" "$1" "_NET_WM_STATE_$2"; }
enter_fullscreen() {
    checkpoint
    ewmh 1 FULLSCREEN
    wait_shell "fullscreen output=1 active=true app=XEyes"
    wait_shell "fullscreen chip opened"
    wait_shell "chrome input disabled on output 1"
    if [[ "${1:-}" != maximized ]]; then wait_shell "dock input disabled on output 1"; fi
    if since_checkpoint | grep -q "input disabled on output 0"; then
        echo "Fullscreen on the secondary output disabled primary input" >&2
        return 1
    fi
    expect_geometry '1440 128 1440 900'
    xprop -id "$xid" _NET_WM_STATE | grep -Fq '_NET_WM_STATE_FULLSCREEN'
}
leave_fullscreen() {
    wait_shell "fullscreen output=1 active=false app=XEyes"
    wait_shell "chrome input enabled on output 1"
    expect_geometry "$1"
    if xprop -id "$xid" _NET_WM_STATE | grep -Fq '_NET_WM_STATE_FULLSCREEN'; then
        echo "X11 fullscreen state survived exit" >&2
        return 1
    fi
}
windowed_geometry=$(x11_geometry)
enter_fullscreen
capture_secondary_fullscreen x11-fullscreen-dark
ewmh resize FULLSCREEN
wait_shell 'fullscreen chip hidden'
expect_geometry '1440 128 1440 900'

# The capsule must exit its own X11 window while the focused window is
# another application on the primary output.
xeyes -geometry 200x140+500+200 -title 'Primary Eyes' >"$tmp/primary.log" 2>&1 &
primary=$!
pids+=("$primary")
snapshot 'any(.windows[]; .title == "Primary Eyes" and .output == 0 and .active)'
checkpoint
move 1380 1
sleep .2
if since_checkpoint | grep -q 'fullscreen chip summoned'; then
    echo "The primary output summoned the secondary fullscreen chip" >&2
    exit 1
fi
move 2850 129
wait_shell 'fullscreen chip summoned'
capture x11-fullscreen-resummoned 2880x1028
checkpoint
click 2775 153
leave_fullscreen "$windowed_geometry"
wait_shell "dock input enabled on output 1"
capture x11-fullscreen-restored 2880x1028
kill "$primary"
wait "$primary" || true
unset 'pids[-1]'
snapshot '.windows | length == 1'

# Exit back to the maximal work area, then unmaximize back to the pre-max
# rectangle. A client-originated request exercises the same state machine.
ewmh 1 MAXIMIZED_VERT
for _ in {1..80}; do
    if xprop -id "$xid" _NET_WM_STATE | grep -Fq '_NET_WM_STATE_MAXIMIZED_VERT' &&
        [[ $(x11_geometry) != "$windowed_geometry" ]]; then break; fi
    sleep .05
done
maximized_geometry=$(x11_geometry)
[[ "$maximized_geometry" != "$windowed_geometry" ]]
enter_fullscreen maximized
checkpoint
ewmh 0 FULLSCREEN
leave_fullscreen "$maximized_geometry"
xprop -id "$xid" _NET_WM_STATE | grep -Fq '_NET_WM_STATE_MAXIMIZED_VERT'
ewmh 0 MAXIMIZED_VERT
expect_geometry "$windowed_geometry"

# Reuse .app-fs-chip for both themes, every accent, normal motion and
# reduced transparency. The client still paints its own content.
for variant in light blue violet amber motion transparency; do
    case "$variant" in
        light) settings false 2 true false ;;
        blue) settings true 0 true false ;;
        violet) settings true 1 true false ;;
        amber) settings true 3 true false ;;
        motion) settings true 2 false false ;;
        transparency) settings true 2 true true ;;
    esac
    sleep .55
    enter_fullscreen
    if [[ "$variant" == motion ]]; then sleep .6; fi
    capture_secondary_fullscreen "x11-fullscreen-$variant"
    checkpoint
    ewmh 0 FULLSCREEN
    leave_fullscreen "$windowed_geometry"
done
settings true 2 true false
sleep .55

# Enter the Studio fullscreen state on both outputs. On the old singleton
# path, the second entry made the first output show its ribbon and Dock again.
move 800 480
"$bin/aurora-test-client" --app-id org.aurora.PrimaryFullscreen --color 285DEC --fullscreen \
    >"$tmp/primary-fullscreen.log" 2>&1 &
wayland=$!
pids+=("$wayland")
wait_for_log "$tmp/shell.log" 'fullscreen output=0 active=true app=org.aurora.PrimaryFullscreen'
wait_for_log "$tmp/shell.log" 'fullscreen chip opened on Aurora-0'
enter_fullscreen
move 800 480
move 1408 1
capture simultaneous-fullscreen 2880x1028
wait_for_log "$tmp/shell.log" 'fullscreen chip hidden on Aurora-0' 100
wait_for_log "$tmp/shell.log" 'fullscreen chip hidden on Aurora-virtual-1' 100
move 800 480
checkpoint
move 1408 1
wait_shell 'fullscreen chip summoned on Aurora-0'
if since_checkpoint | grep -Fq 'fullscreen chip summoned on Aurora-virtual-1'; then
    echo "The primary edge revealed the secondary capsule" >&2
    exit 1
fi
capture simultaneous-primary-chip 2880x1028
checkpoint
move 2850 129
wait_shell 'fullscreen chip summoned on Aurora-virtual-1'
capture simultaneous-secondary-chip 2880x1028

checkpoint
kill "$shell_pid"
wait "$shell_pid" || true
"$bin/aurora-shell" >>"$tmp/shell.log" 2>&1 & shell_pid=$!; pids[1]="$shell_pid"
wait_shell 'fullscreen chip opened on Aurora-0'
wait_shell 'fullscreen chip opened on Aurora-virtual-1'
wait_shell 'chrome input disabled on output 0'
wait_shell 'chrome input disabled on output 1'
wait_for_fullscreen_capsules simultaneous-shell-restarted

checkpoint
mode_log_start=$(($(wc -l <"$tmp/primary-fullscreen.log") + 1))
control display.mode '{"output":"Aurora-0","width":1360,"height":860}' >/dev/null
for _ in {1..80}; do
    if tail -n "+$mode_log_start" "$tmp/primary-fullscreen.log" |
        grep -Fq 'new_size=(Some(1360), Some(860))'; then break; fi
    sleep .05
done
tail -n "+$mode_log_start" "$tmp/primary-fullscreen.log" |
    grep -Fq 'new_size=(Some(1360), Some(860))'
expect_geometry '1440 128 1440 900'
control display.mode '{"output":"Aurora-0","width":1440,"height":900}' >/dev/null
for _ in {1..80}; do
    if tail -n "+$mode_log_start" "$tmp/primary-fullscreen.log" |
        grep -Fq 'new_size=(Some(1440), Some(900))'; then break; fi
    sleep .05
done
tail -n "+$mode_log_start" "$tmp/primary-fullscreen.log" |
    grep -Fq 'new_size=(Some(1440), Some(900))'
if since_checkpoint | grep -Fq 'chrome input enabled on output'; then
    echo 'Changing the mode restored fullscreen chrome' >&2
    exit 1
fi

checkpoint
move 2200 550
move 2850 129
click 2775 153
leave_fullscreen "$windowed_geometry"
wait_shell 'dock input enabled on output 1'
if since_checkpoint | grep -Fq 'chrome input enabled on output 0'; then
    echo "Exiting X11 fullscreen restored the other output's ribbon" >&2
    exit 1
fi
capture simultaneous-secondary-exit 2880x1028

# Restore the X11 fullscreen geometry on its own workspace while the
# Wayland window on the primary stays fullscreen.
enter_fullscreen
move 2230 610
super_digit() { key 125 1; key "$1" 1; key "$1" 0; key 125 0; }
checkpoint
super_digit 2
snapshot '.output_workspaces == [2, 0] and any(.windows[]; .app_id == "org.aurora.PrimaryFullscreen" and .active)'
wait_shell 'chrome input enabled on output 1'
wait_shell 'dock input enabled on output 1'
capture x11-fullscreen-workspace-away 2880x1028
xprop -id "$xid" _NET_WM_STATE | grep -Fq '_NET_WM_STATE_FULLSCREEN'
checkpoint
super_digit 3
snapshot '.output_workspaces == [2, 1] and .active == $id'
wait_shell 'chrome input disabled on output 1'
wait_shell 'dock input disabled on output 1'
capture x11-fullscreen-workspace-back 2880x1028
checkpoint

# Detach the output while both apps are fullscreen. Only its local window
# should exit fullscreen. Its former index must not erase the other capsule.
control display.detach '{"output":"Aurora-virtual-1"}' >/dev/null
snapshot '.output_workspaces == [2] and any(.windows[]; .id == $id and .output == 0 and .workspace == 2)'
if xprop -id "$xid" _NET_WM_STATE | grep -Fq '_NET_WM_STATE_FULLSCREEN'; then
    echo "X11 fullscreen state survived output removal" >&2
    exit 1
fi
# Detach clamps the pointer to the surviving output. Move against its edges
# so the script and compositor agree on the origin before the next click.
call NotifyPointerMotion "$session" '{}' -2880.0 -1028.0 >/dev/null
px=0 py=0
wait_shell 'fullscreen output=1 active=false app=XEyes'
if since_checkpoint | grep -Fq 'chrome input enabled on output 0'; then
    echo "Detaching the fullscreen display restored the other output's ribbon" >&2
    exit 1
fi
capture simultaneous-after-detach
checkpoint
kill "$wayland"
wait "$wayland" || true
unset 'pids[-1]'
snapshot '.windows | length == 1'
wait_shell 'fullscreen output=0 active=false app=org.aurora.PrimaryFullscreen'
wait_shell 'chrome input enabled on output 0'
click 590 420
snapshot '.output_workspaces == [2] and any(.windows[]; .id == $id and .active)'
capture after-detach

checkpoint
ewmh 1 FULLSCREEN
wait_shell 'fullscreen output=0 active=true app=XEyes'
expect_geometry '0 0 1440 900'
checkpoint
kill "$eyes"
snapshot '.windows | length == 0'
wait_shell 'fullscreen output=0 active=false app=XEyes'
wait_shell 'dock input enabled on output 0'

python3 - "$out" <<'PY'
import subprocess
import sys
from pathlib import Path

folder = Path(sys.argv[1])


def crop(scene, x, y, width=1, height=1):
    return subprocess.check_output(
        ["convert", str(folder / (scene + ".png")), "-crop",
         f"{width}x{height}+{x}+{y}", "+repage", "-depth", "8", "rgb:-"]
    )


for region in ((5, 2, 115, 28), (24, 90, 45, 45)):
    assert crop("x11-fullscreen-dark", *region) == crop("x11-windowed", *region), region

# prototype.html .screen.app-fs and .app-fs-chip. XEyes fills the resized
# background with black. It covers the ribbon and Dock positions and leaves
# the white eyes visible. The 32 px chip sits 10 px from the top and 12 px
# from the right of the secondary screen.
background = b"\x00" * 3
for variant in ("dark", "light", "blue", "violet", "amber", "motion", "transparency"):
    scene = f"x11-fullscreen-{variant}"
    for x, y in ((1458, 138), (1458, 245), (1458, 1015), (2869, 1015)):
        assert crop(scene, x, y) == background, (variant, x, y)
    assert b"\xff" * 3 in (crop(scene, 1700, 430), crop(scene, 1780, 700)), variant
    assert crop(scene, 2866, 153) != crop(scene, 2869, 153), variant
    assert crop(scene, 2869, 153) == background, variant
    assert crop(scene, 2750, 137) == crop(scene, 2750, 171) == background, variant
    subprocess.run(
        ["convert", str(folder / (scene + ".png")), "-crop", "1440x900+1440+128",
         "+repage", str(folder / (scene + "-secondary.png"))],
        check=True,
    )

assert crop("x11-fullscreen-resummoned", 2866, 153) != background
assert crop("x11-fullscreen-restored", 1458, 138) != background
assert crop("x11-fullscreen-workspace-away", 1458, 138) != background
assert crop("x11-fullscreen-workspace-back", 1458, 138) == background

# The Wayland fixture has a solid top strip. Its ribbon area and its chip
# must stay independent of the X11 app, which paints its own black backdrop.
primary_bg = bytes((22, 24, 32))
for scene in (
    "simultaneous-fullscreen",
    "simultaneous-primary-chip",
    "simultaneous-secondary-chip",
    "simultaneous-shell-restarted",
    "simultaneous-secondary-exit",
    "simultaneous-after-detach",
):
    assert crop(scene, 18, 11) == primary_bg, scene
    assert crop(scene, 1380, 9) == crop(scene, 1429, 24) == primary_bg, scene
for scene in ("simultaneous-fullscreen", "simultaneous-primary-chip", "simultaneous-secondary-chip"):
    assert crop(scene, 1426, 24) != primary_bg, scene
    assert crop(scene, 1458, 138) == crop(scene, 1458, 245) == background, scene
assert crop("simultaneous-fullscreen", 2866, 153) != background
assert crop("simultaneous-primary-chip", 2866, 153) == background
assert crop("simultaneous-secondary-chip", 2866, 153) != background
assert crop("simultaneous-shell-restarted", 1426, 24) != primary_bg
assert crop("simultaneous-shell-restarted", 2866, 153) != background
assert crop("simultaneous-secondary-exit", 1458, 138) != background
PY
echo "X11 workspace test passed: $out"
