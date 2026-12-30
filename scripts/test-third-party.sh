#!/usr/bin/env bash
# Run as a non-root user on Linux with debug Aurora binaries and the package
# tools needed for the selected scene. Unprivileged user namespaces must
# be enabled. Flatpak's portal needs /usr/bin/flatpak to start renderers.
# bash scripts/test-third-party.sh flatpak /path/to/test/flatpak [bin-dir]
# bash scripts/test-third-party.sh appimage /path/to/LocalSend.AppImage [bin-dir]
# bash scripts/test-third-party.sh appimage-qq /path/to/QQ.AppImage [bin-dir]
# bash scripts/test-third-party.sh appimage-x11 /path/to/ksnip.AppImage [bin-dir]
# The Flatpak directory must contain a Flathub installation of the app.
# AURORA_THIRD_PARTY_FLATPAK_ID selects the app (default org.chromium.Chromium).
# AURORA_THIRD_PARTY_NETWORK_PROMPTS=1 checks Chromium's first network request.
# AURORA_THIRD_PARTY_KILL=1 tests parent death before the scene tears down.
# AURORA_THIRD_PARTY_DOCUMENT=1 opens a test HTML file in Chromium via aurora-open.
# It requires an empty /run/user/UID in a caller-provided private mount namespace.
# AURORA_THIRD_PARTY_X11=1 starts XWayland for Flatpaks with X11 permissions.
# AURORA_QQMUSIC_ONLINE=1 opts a disposable QQ Music profile into network access.
# AURORA_THIRD_PARTY_LAUNCH_TITLE checks a first-run window without dismissing it.
# AppImage scenes use the pinned upstream x86-64 releases below.
set -euo pipefail

if ((EUID == 0)); then
    echo "Run this scene as a non-root user" >&2
    exit 2
fi
if [[ ${1:-} != --isolated ]]; then
    # Flatpak's D-Bus portal starts renderer sandboxes in their own process
    # groups. End the scene in a private PID namespace so those helpers and
    # any other descendants are reaped even when a scene assertion fails.
    exec unshare --user --map-current-user --pid --fork --kill-child --mount-proc \
        bash "$0" --isolated "$@"
fi
shift
if (($$ != 1)); then
    echo "The scene must run as PID 1 in its own namespace" >&2
    exit 2
fi

kind=${1:?Specify flatpak, appimage or appimage-x11}
artifact=$(realpath -e "${2:?Supply a test Flatpak installation or an AppImage}")
bin_dir=${3:-}
if [[ -n "$bin_dir" ]]; then bin_dir=$(realpath -e "$bin_dir"); fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
programs=(aurora-comp aurora-shell aurora-portal aurora-appd aurora-appimage)
if [[ ${AURORA_THIRD_PARTY_DOCUMENT:-0} == 1 ]]; then programs+=(aurora-open); fi
if [[ -z "$bin_dir" ]]; then
    cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-portal \
        -p aurora-appd -p aurora-app-installer -p aurora-open
    bin_dir="$CARGO_TARGET_DIR/debug"
fi
out=$(realpath -m "${AURORA_THIRD_PARTY_OUT:-out/third-party}/$kind")
mkdir -p "$out"
tmp=$(mktemp -d -t aurora-third-party.XXXXXX)
pids=()
cleanup() {
    local status=$?
    for pid in "${pids[@]}"; do kill -- "-$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    if ((status != 0)); then tail -n 35 "$tmp/"*.log >&2 || true; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

# Keep the appd sibling and trusted Wayland clients pinned during the scene.
mkdir "$tmp/bin"
for program in "${programs[@]}"; do
    ln "$bin_dir/$program" "$tmp/bin/$program" 2>/dev/null ||
        cp --reflink=auto "$bin_dir/$program" "$tmp/bin/$program"
done
bin="$tmp/bin"
if [[ ${AURORA_THIRD_PARTY_DOCUMENT:-0} == 1 ]]; then
    # Flatpak uses /run/user/UID/doc inside its sandbox even when the
    # document portal reports a different XDG_RUNTIME_DIR outside it.
    if [[ ${XDG_RUNTIME_DIR:-} != "/run/user/$(id -u)" ]] ||
        [[ ! -d "$XDG_RUNTIME_DIR" || -n $(find "$XDG_RUNTIME_DIR" -mindepth 1 -maxdepth 1 -print -quit) ]]; then
        echo "The document scene needs an empty /run/user/UID in a private mount namespace" >&2
        exit 2
    fi
else
    export XDG_RUNTIME_DIR="$tmp/run"
    mkdir -m 0700 "$XDG_RUNTIME_DIR"
fi
export HOME="$tmp/home" XDG_DATA_HOME="$tmp/data"
export XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache" XDG_STATE_HOME="$tmp/state"
export AURORA_SESSION_FILE="$tmp/session.json" WAYLAND_DISPLAY=wayland-third-party
export AURORA_APPD_NO_CGROUP=1 AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_NETWORK_PROMPTS=${AURORA_THIRD_PARTY_NETWORK_PROMPTS:-0}
export XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=Aurora LIBGL_ALWAYS_SOFTWARE=1
export RUST_LOG=aurora_comp=info,smithay=warn
unset AURORA_BWRAP DISPLAY WAYLAND_SOCKET FLATPAK_USER_DIR
mkdir -m 0700 "$HOME" "$XDG_DATA_HOME"
mkdir -p "$XDG_CONFIG_HOME/aurora"
if [[ "$AURORA_NETWORK_PROMPTS" == 1 ]]; then
    mkdir -p "$tmp/share/aurora"
    cp resources/network-resolv.conf "$tmp/share/aurora/"
    ln -s aurora-appd "$bin/aurora-flatpak-network-bwrap"
    export AURORA_SCENE_NETWORK_REQUEST="$tmp/network.log"
    cat >"$bin/aurora-picker" <<'PICKER'
#!/bin/sh
printf '%s\n' "$@" >"$AURORA_SCENE_NETWORK_REQUEST"
exit 1
PICKER
    chmod 0755 "$bin/aurora-picker"
fi

# Start the bus after setting XDG_RUNTIME_DIR, so D-Bus-activated Flatpak
# services can see the sandbox records in the same runtime directory.
export DBUS_SESSION_BUS_ADDRESS="unix:path=$tmp/bus"
export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
setsid dbus-daemon --session --nofork --address="$DBUS_SESSION_BUS_ADDRESS" >"$tmp/bus.log" 2>&1 &
pids+=("$!")
wait_for_socket "$tmp/bus"

case "$kind" in
    flatpak)
        id=${AURORA_THIRD_PARTY_FLATPAK_ID:-org.chromium.Chromium}
        if [[ "$id" == com.visualstudio.code ]]; then
            # Use Code's own folder dialog in this scene without a desktop picker.
            profile="$HOME/.var/app/$id/config"
            mkdir -p "$profile/Code/User"
            touch "$profile/flatpak-vscode-first-run"
            printf '{"files.simpleDialog.enable":true,"security.workspace.trust.enabled":false,"workbench.startupEditor":"none"}\n' >"$profile/Code/User/settings.json"
        fi
        ln -s "$artifact" "$XDG_DATA_HOME/flatpak"
        flatpak_bin=${AURORA_FLATPAK:-flatpak}
        "$flatpak_bin" info --user "$id" >"$out/package.txt"
        [[ $("$flatpak_bin" info --user --show-origin "$id") == flathub ]]
        if [[ "$id" == com.qq.QQmusic ]]; then
            [[ ${AURORA_THIRD_PARTY_X11:-0} == 1 ]]
            "$flatpak_bin" info --user --show-permissions "$id" >"$out/permissions.txt"
            grep -Eq '^sockets=([^;]+;)*x11(;|$)' "$out/permissions.txt"
            if [[ ${AURORA_QQMUSIC_ONLINE:-0} == 1 ]]; then
                mkdir -p "$XDG_CONFIG_HOME/aurora/policies"
                printf '{"network":true}\n' >"$XDG_CONFIG_HOME/aurora/policies/$id.json"
            fi
        fi
        ;;
    appimage | appimage-qq | appimage-x11)
        if [[ "$kind" == appimage-x11 ]]; then
            test -x /usr/bin/xwayland-satellite && test -x /usr/bin/Xwayland
            id=ksnip
            image="$tmp/ksnip.AppImage"
            checksum=c9c992e6f08e594c9adca68ba71ac7dd0fe2722cae5bb5ce094c431344f7ed54
        elif [[ "$kind" == appimage-qq ]]; then
            id=qq_3.2.36_261216_x86_64_01
            image="$tmp/QQ_3.2.36_261216_x86_64_01.AppImage"
            checksum=c7867a1c505f3e7f4466d5551c96825238972ab6c7fe6e75e7555df72f44626c
        else
            id=localsend-1.19.1-linux-x86-64
            image="$tmp/LocalSend-1.19.1-linux-x86-64.AppImage"
            checksum=4759ffbe0e6bfe126ff27025b151a803333ed05afe97a9407b5457812a6800ff
        fi
        printf '%s  %s\n' "$checksum" "$artifact" | sha256sum -c >"$out/package.txt"
        ln "$artifact" "$image" 2>/dev/null || cp --reflink=auto "$artifact" "$image"
        "$bin/aurora-appimage" install "$image" >>"$out/package.txt"
        ;;
    *) echo "Unknown package type $kind" >&2; exit 2 ;;
esac
printf '{"dock_pins":["%s"],"reduce_motion":true,"text_size":100}\n' "$id" >"$XDG_CONFIG_HOME/aurora/settings.json"

comp_args=(--no-xwayland)
if [[ ${AURORA_THIRD_PARTY_X11:-0} == 1 ]]; then
    test "$kind" == flatpak
    command -v Xwayland >/dev/null
    export AURORA_XWAYLAND_DISPLAY_FILE="$tmp/xwayland-display"
    comp_args=()
fi
setsid "$bin/aurora-comp" --backend headless "${comp_args[@]}" --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" --exit-after-ms 150000 >"$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
wait_for_socket aurora-control.sock
if [[ ${AURORA_THIRD_PARTY_X11:-0} == 1 ]]; then
    wait_for_log "$AURORA_XWAYLAND_DISPLAY_FILE" '^:[0-9]\+$' 150
fi
setsid "$bin/aurora-shell" >"$tmp/shell.log" 2>&1 & pids+=("$!")
setsid "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/comp.log" 'shell connected'
wait_for_log "$tmp/shell.log" 'dock created for output 0' 150

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/test/thirdparty"
app=org.aurora.TestClient
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
for _ in {1..100}; do
    gdbus introspect --session --dest "$service" --object-path "$object" >/dev/null 2>&1 && break
    sleep .1
done
[[ $(call CreateSession "$object/request/test/session" "$session" "$app" '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/test/devices" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/test/start" "$session" "$app" '' '{}') == *'uint32 0'* ]]

px=0 py=0
move() {
    call NotifyPointerMotion "$session" '{}' "$(($1-px)).0" "$(($2-py)).0" >/dev/null
    px=$1 py=$2
}
click() {
    local button=${3:-272}
    move "$1" "$2"
    call NotifyPointerButton "$session" '{}' "$button" 1 >/dev/null
    call NotifyPointerButton "$session" '{}' "$button" 0 >/dev/null
}
key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null
}
tap() {
    key "$1" 1
    key "$1" 0
}

capture() {
    local path="$tmp/$1.png"
    capture_headless "$path"
    for _ in {1..50}; do
        if [[ -s "$path" ]] && [[ $(identify -format '%wx%h' "$path" 2>/dev/null) == 1440x900 ]]; then
            cp "$path" "$out/$1.png"
            return
        fi
        sleep .1
    done
    echo "No complete 1440x900 screenshot at $path" >&2
    return 1
}

expect_window() {
    # Keep polling snapshots until the window *and* the active workspace
    # settle. Checking only a map log would miss duplicate launches.
    python3 - "$1" "$2" "$3" "${4:-}" "$XDG_RUNTIME_DIR/aurora-control.sock" <<'PY'
import json
import socket
import sys
import time

workspace, expected_id, timeout = map(int, sys.argv[1:4])
deadline = time.monotonic() + timeout
title = sys.argv[4]
while True:
    with socket.socket(socket.AF_UNIX) as control:
        control.settimeout(4)
        control.connect(sys.argv[5])
        control.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
        assert json.loads(control.makefile().readline())["ok"]
        control.sendall(b'{"kind":"snapshot"}\n')
        reply = json.loads(control.makefile().readline())
    assert reply["ok"], reply
    state = json.loads(reply["data"])
    windows = state["windows"]
    if expected_id == -1 and not windows:
        break
    if len(windows) == 1 and expected_id != -1:
        window = windows[0]
        if (expected_id in (0, window["id"]) and window["active"] == (workspace == 0)
                and window["workspace"] == 0 and not window["minimized"]
                and window["title"] and title in window["title"] and state["workspace"] == workspace):
            print(window["id"])
            break
    if time.monotonic() > deadline:
        raise SystemExit(f"Unexpected window state: {state}")
    time.sleep(.12)
PY
}

# Chromium's actual page title proves the selected file was read. A plain
# application argument cannot reach this file inside Flatpak's private /tmp.
if [[ ${AURORA_THIRD_PARTY_DOCUMENT:-0} == 1 ]]; then
    test "$id" == org.chromium.Chromium
    document="$tmp/Notes 文档.html"
    title='Aurora document forwarding'
    printf '%s\n' "<!doctype html><title>$title</title><h1>$title</h1>" >"$document"
    test "$("$bin/aurora-open" --mime "$document")" == text/html
    "$bin/aurora-open" --candidates "$document" | grep -q "^$id"$'\t'
    "$bin/aurora-open" --set-default text/html "$id" >/dev/null
    "$bin/aurora-open" "$document"
    expect_window 0 0 85 "$title" >/dev/null
    capture opened-document
    grep -q "\"id\":\"$id\"" "$XDG_STATE_HOME/aurora/audit/apps.log"
    echo "$id opened the selected HTML file through its document portal"
    exit 0
fi

# Studio's .dock and .dock-app put the first pin at (45, 164).
# The second .ws in the ribbon is at (54, 16).
click 45 164
window=$(expect_window 0 0 85 "${AURORA_THIRD_PARTY_LAUNCH_TITLE:-}")
if [[ -n ${AURORA_THIRD_PARTY_LAUNCH_TITLE:-} ]]; then
    capture first-run
    grep -Fq " id=$id pid=" "$tmp/shell.log"
    echo "$kind $id displayed its first-run window"
    exit 0
fi
if [[ "$kind" == appimage-x11 ]]; then
    wait_for_log "$tmp/shell.log" 'Connected to Xwayland on :0'
    expect_window 0 "$window" 8 ksnip >/dev/null
fi
if [[ "$id" == org.chromium.Chromium && "$AURORA_NETWORK_PROMPTS" == 1 ]]; then
    # appd calls the cancelling picker only after receiving an outbound
    # packet on the private TAP interface. Ensure Chromium still starts.
    wait_for_log "$AURORA_SCENE_NETWORK_REQUEST" '^--confirm-network$' 150
    grep -Fq "($id)" "$AURORA_SCENE_NETWORK_REQUEST"
fi
if [[ "$id" == org.qbittorrent.qBittorrent ]]; then
    # Dismiss qBittorrent's first-run notice before testing the main window.
    expect_window 0 "$window" 8 'Legal Notice' >/dev/null
    tap 28
    window=$(expect_window 0 0 12 qBittorrent)
fi
wait_for_content() {
    # Electron and Flutter can map an empty buffer before painting their
    # first frame. Sample inside the client, away from the title bar and Dock.
    local colors
    for _ in {1..32}; do
        capture "$1"
        colors=$(convert "$out/$1.png" -crop 480x320+210+190 +repage -format '%k' info:)
        if ((colors > 40)); then return 0; fi
        sleep .25
    done
    echo "$id did not paint its content ($1)" >&2
    return 1
}
if [[ "$id" == com.visualstudio.code ]]; then
    wait_for_content editor
elif [[ "$id" == com.qq.QQmusic ]]; then
    sed -E 's/\x1b\[[0-9;]*m//g' "$tmp/comp.log" | grep -i 'X11 window mapped.*app_id=qqmusic' >"$out/x11.log"
    # The page can still be loading when Electron maps the main window.
    # Sample the app's logo, not the compositor decorations or wallpaper.
    for _ in {1..40}; do
        capture music
        colors=$(convert "$out/music.png" -crop 132x50+242+90 +repage -format '%k' info:)
        if ((colors > 60)); then break; fi
        sleep .25
    done
    ((colors > 60))
    if [[ ${AURORA_QQMUSIC_ONLINE:-0} == 1 ]]; then
        # The offline shell has the same controls, but no album artwork.
        for _ in {1..36}; do
            sleep 1
            capture online
            colors=$(convert "$out/online.png" -crop 650x400+480+280 +repage -format '%k' info:)
            if ((colors > 2500)); then break; fi
        done
        ((colors > 2500))
    fi
elif [[ "$kind" == appimage-qq ]]; then
    wait_for_content qq
elif [[ "$kind" == appimage ]]; then
    wait_for_content localsend
fi
wait_for_log "$tmp/comp.log" 'SetDockTargets { targets: \[DockTarget'
capture launch
click 45 164
wait_for_log "$tmp/comp.log" "Activate { id: $window }"
expect_window 0 "$window" 8 >/dev/null
click 54 16
expect_window 1 "$window" 8 >/dev/null
click 45 164
expect_window 0 "$window" 8 >/dev/null
if [[ "$kind" == appimage || "$id" == com.visualstudio.code ]]; then
    wait_for_content restored
else
    capture restored
fi
[[ $(grep -Fc " id=$id pid=" "$tmp/shell.log") == 1 ]]

if [[ "$id" == org.chromium.Chromium ]]; then
    # about:version forces Chromium to render a real page in its own
    # renderer sandbox. It also works without any outbound connection.
    key 29 1; tap 38; key 29 0
    for code in 30 48 24 22 20; do tap "$code"; done
    key 42 1; tap 39; key 42 0
    for code in 47 18 19 31 23 24 49 28; do tap "$code"; done
    expect_window 0 "$window" 12 'About Version' >/dev/null
    capture browser-version
fi

if [[ "$id" == com.visualstudio.code ]]; then
    # Dismiss onboarding, then Ctrl+K Ctrl+O to reload the current window.
    tap 1; sleep .6
    key 29 1; tap 37; tap 24; key 29 0
    sleep 1
    key 29 1; tap 30; key 29 0
    # /app/share/vscode
    for code in 53 30 25 25 53 31 35 30 19 18 53 47 31 46 24 32 18; do tap "$code"; done
    sleep .5
    # Enter the selected directory, then confirm it.
    tap 28; sleep .5; tap 28
    window=$(expect_window 0 0 12 vscode)
    wait_for_content folder
    expect_window 0 "$window" 8 vscode >/dev/null
fi

if [[ ${AURORA_THIRD_PARTY_KILL:-0} == 1 ]]; then
    # The scene owns a private PID namespace. Track only the launched tree,
    # excluding unrelated session clients and services started by the bus.
    launcher=$(grep -F " id=$id pid=" "$tmp/shell.log" | sed -n 's/.* pid=\([0-9]*\)$/\1/p')
    python3 - "$launcher" <<'PY'
import os, pathlib, select, signal, sys
root = int(sys.argv[1])
assert root > 1
children = {}
names = {}
for path in pathlib.Path('/proc').glob('[0-9]*/status'):
    try:
        status = dict(line.split(':', 1) for line in path.read_text().splitlines())
        pid = int(status['Pid'])
        names[pid] = status['Name'].strip()
        children.setdefault(int(status['PPid']), []).append(pid)
    except FileNotFoundError:
        continue
tree = [root]
for pid in tree:
    tree.extend(children.get(pid, []))
assert len(tree) >= 3, tree
poll = select.poll()
pending = {}
for pid in tree:
    try:
        fd = os.pidfd_open(pid)
    except ProcessLookupError:
        continue
    pending[fd] = (pid, names[pid])
    poll.register(fd, select.POLLIN)
os.kill(root, signal.SIGKILL)
while pending:
    events = poll.poll(5000)
    assert events, f"Processes survived appd: {list(pending.values())}"
    for fd, _ in events:
        poll.unregister(fd)
        pending.pop(fd)
print(f"Parent death stopped the launch tree ({len(tree)} processes sampled)")
PY
    expect_window 0 -1 10
    exit 0
fi

# dock-v2.css .dock-actions exposes the close control on the first row.
click 45 164 273
wait_for_log "$tmp/comp.log" 'aurora-dock-window-list'
sleep .30
click 338 97
expect_window 0 -1 10
grep -Fq "Close { id: $window }" "$tmp/comp.log"
capture closed
# These two Flatpaks exit when their last window closes on a clean profile.
# Wait for appd too, so forced scene teardown cannot make an app that failed
# to exit look like a successful quit. Other apps can stay in the tray.
if [[ "$id" == org.chromium.Chromium || "$id" == com.visualstudio.code ]]; then
    launcher_pid=$(grep -F " id=$id pid=" "$tmp/shell.log" | sed -n 's/.* pid=\([0-9]*\)$/\1/p')
    [[ $launcher_pid =~ ^[1-9][0-9]*$ ]]
    for _ in {1..100}; do
        if ! kill -0 "$launcher_pid" 2>/dev/null; then break; fi
        sleep .1
    done
    if kill -0 "$launcher_pid" 2>/dev/null; then
        echo "appd still running after $id closed its last window" >&2
        exit 1
    fi
fi
python3 - "$XDG_STATE_HOME/aurora/audit/apps.log" "$id" <<'PY'
import json
import sys

with open(sys.argv[1]) as audit:
    launches = [event for row in audit if (event := json.loads(row))["event"] == "launch"]
assert len(launches) == 1, launches
import os
network = sys.argv[2] == "com.qq.QQmusic" and os.environ.get("AURORA_QQMUSIC_ONLINE") == "1"
assert launches[0]["id"] == sys.argv[2] and launches[0]["policy"]["network"] == network, launches
PY
echo "$kind $id passed: one appd launch, Dock reuse, workspace restore and close"
