#!/usr/bin/env bash
# The same .ws-chip, .ov-col and Dock paths used by Wayland apps must also
# work for X11 clients. The captures use the 1440x900 Studio baseline.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh

for command in Xwayland xeyes python3 gdbus jq convert identify; do
    command -v "$command" >/dev/null || { echo "X11 workspace test requires $command" >&2; exit 1; }
done
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp -p aurora-portal -p aurora-shell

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
stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-portal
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
RUST_LOG=aurora_comp=info "$bin/aurora-comp" --backend headless --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-shell" >"$tmp/shell.log" 2>&1 & pids+=("$!")
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/comp.log" "shell connected"
for _ in {1..100}; do [[ ! -s "$tmp/display" ]] || break; sleep .05; done
[[ -s "$tmp/display" ]]
export DISPLAY
DISPLAY=$(<"$tmp/display")

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/scene/x11_workspaces"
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
button() { call NotifyPointerButton "$session" '{}' 272 "$1" >/dev/null; }
click() { move "$1" "$2"; button 1; button 0; }
key() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
control() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$1" "$2" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(10)
    connection.connect(sys.argv[1])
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
snapshot() {
    for _ in {1..80}; do
        if control snapshot '{}' | jq -e --argjson id "$id" "$1" >/dev/null; then return; fi
        sleep .05
    done
    control snapshot '{}' >&2
    return 1
}

xeyes -geometry 300x220+200+150 -title 'Workspace Eyes' >"$tmp/eyes.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/comp.log" "X11 window mapped"
id=$(control snapshot '{}' | jq -er '.windows[] | select(.title == "Workspace Eyes") | .id')
snapshot '.active == $id and .windows[0].workspace == 0'
capture visible

# Switch via the ribbon's second chip. The snapshot retains the assignment
# for Dock, while the pointer and keyboard no longer target the hidden window.
click 51 16
snapshot '.output_workspaces == [1] and .active == null and .windows[0].workspace == 0'
click 330 240
snapshot '.active == null'
capture hidden
pixel() { convert "$out/$1.png" -format '%[pixel:p{330,240}]' info:; }
[[ $(pixel visible) != "$(pixel hidden)" ]]

# Alt+Tab has only the new window to choose from on workspace 2.
xeyes -geometry 200x140+600+170 -title 'Second Eyes' >"$tmp/second.log" 2>&1 &
second=$!
pids+=("$second")
snapshot 'any(.windows[]; .title == "Second Eyes" and .workspace == 1 and .active)'
key 56 1; key 15 1; key 15 0; key 56 0
snapshot 'any(.windows[]; .title == "Second Eyes" and .active)'
! grep -q "opening Alt+Tab switcher" "$tmp/comp.log"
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
control display.detach '{"output":"Aurora-virtual-1"}' >/dev/null
snapshot '.output_workspaces == [2] and .windows[0].output == 0 and .windows[0].workspace == 1'
click 51 16
snapshot '.output_workspaces == [1] and .active == $id'
capture after-detach
echo "X11 workspace test passed: $out"
