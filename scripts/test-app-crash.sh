#!/usr/bin/env bash
# Exercise appd's exit reporting and the shell dialog at the Studio size.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe AURORA_APPD_NO_CGROUP=1
export AURORA_ASSET_DIR="$PWD/resources/assets" RUST_LOG=aurora_comp=info,smithay=error NO_COLOR=1
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-appd -p aurora-portal -p aurora-app-installer
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d /tmp/aurora-app-crash.XXXXXX)
out="$PWD/out/app-crash"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_NETWORK_PROMPTS=0
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME/applications"
cat >"$XDG_DATA_HOME/applications/org.example.Crash.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=WPS Office
Exec=/bin/false
DESKTOP

comp= shell= portal=
cleanup() {
    if (($? != 0)); then tail -n 25 "$tmp/"*.log >&2; fi
    for pid in "$portal" "$shell" "$comp"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    done
    rm -rf "$tmp"
}
trap cleanup EXIT
ulimit -c 0

drag_and_copy() {
    local object=/org/freedesktop/portal/desktop
    local session="$object/session/crash/selection"
    local app=org.aurora.TestClient request="$object/request/crash"
    AURORA_PORTAL_AUTO_APPROVE=1 "$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & portal=$!
    wait_for_log "$tmp/portal.log" 'aurora-portal ready'
    call() {
        gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora \
            --object-path "$object" --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
    }
    [[ $(call CreateSession "$request/one" "$session" "$app" '{}') == *'uint32 0'* ]]
    [[ $(call SelectDevices "$request/two" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
    [[ $(call Start "$request/three" "$session" "$app" '' '{}') == *'uint32 0'* ]]
    call NotifyPointerMotion "$session" '{}' 570.0 485.0 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    call NotifyPointerMotion "$session" '{}' -94.0 -121.0 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    call NotifyPointerMotion "$session" '{}' 22.0 0.0 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    call NotifyPointerMotion "$session" '{}' 452.0 207.0 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    timeout 6 "$bin/aurora-shell" --probe-data-control-read >"$tmp/dragged.log" 2>&1
    grep -Fxq 'data-control read bytes=#00' "$tmp/dragged.log"
    kill "$portal" 2>/dev/null || true
    wait "$portal" 2>/dev/null || true
    portal=
}

scene() {
    local name="$1" size="$2" settings="$3"
    shift 3
    export WAYLAND_DISPLAY="wayland-crash-$name" AURORA_SESSION_FILE="$tmp/session-$name.json"
    printf '%s\n' "$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    rm -f "$out/$name.png"
    local capture=128 end=136
    if [[ "$name" == stack-copied || "$name" == stack-dragged ]]; then capture=320 end=360; fi
    if [[ "$name" == stack-scrolled || "$name" == stack-collapsed || "$name" == launch-remove || "$name" == launch-cancel ]]; then capture=152 end=160; fi
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$size" --socket "$WAYLAND_DISPLAY" \
        --screenshot "$out/$name.png" --screenshot-frame "$capture" --exit-after-frames "$end" \
        --test-click-frame 100 "$@" >"$tmp/comp.log" 2>&1 &
    comp=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    AURORA_LAYOUT_DUMP=1 "$bin/aurora-shell" >"$tmp/shell.log" 2>&1 &
    shell=$!
    wait_for_log "$tmp/comp.log" 'shell connected'
    if [[ "$name" == launch-* ]]; then
        if [[ "$name" == launch-external ]]; then
            python3 - "$XDG_RUNTIME_DIR/aurora-notify.sock" <<'PYMSG'
import json,socket,sys
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as c:
    c.connect(sys.argv[1])
    c.sendall((json.dumps(dict(kind="launch-failure",title="org.example.Crash",body='"Execution"'))+"\n").encode())
PYMSG
        else
            if "$bin/aurora-appd" app-image --id test >"$tmp/app.log" 2>&1; then exit 1; fi
            grep -q 'Architecture' "$tmp/app.log"
        fi
    elif [[ "$name" == stack-* && "$name" != stack-missing ]]; then
        python3 - "$XDG_RUNTIME_DIR/aurora-notify.sock" <<'PY'
import json, socket, sys
trace = "\n".join(f"#{i:02d} aurora_crash_fixture_{i:02d}" for i in range(45))
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
    client.connect(sys.argv[1])
    client.sendall((json.dumps(dict(kind="app-crash", title="org.example.Crash",
                                    value=11, body=trace)) + "\n").encode())
PY
    else
        local code=0
        "$bin/aurora-appd" run --id org.example.Crash -- /bin/sh -c 'exit 1' >"$tmp/app.log" 2>&1 || code=$?
        [[ "$code" == 1 ]]
        ! grep -q 'aurora-app-crash' "$tmp/comp.log"
        "$bin/aurora-appd" run --id org.example.Crash -- /bin/sh -c 'kill -SEGV $$' >>"$tmp/app.log" 2>&1 || code=$?
        [[ "$code" == 139 ]]
    fi
    wait_for_log "$tmp/comp.log" 'aurora-app-crash'
    if [[ "$name" == stack-dragged ]]; then drag_and_copy; fi
    if [[ "$name" == stack-copied ]]; then
        wait_for_log "$tmp/comp.log" "injecting test pointer move.*x: 950"
        sleep .15
        timeout 5 "$bin/aurora-shell" --probe-data-control-read >"$tmp/clipboard.log" 2>&1
        grep -Fxq 'data-control read bytes=SIGSEGV (11)' "$tmp/clipboard.log"
        grep -Fxq '#00 aurora_crash_fixture_00' "$tmp/clipboard.log"
        grep -Fxq '#44 aurora_crash_fixture_44' "$tmp/clipboard.log"
    fi
    wait "$comp"
    comp=
    kill "$shell" 2>/dev/null || true
    wait "$shell" 2>/dev/null || true
    shell=
    [[ $(identify -format '%wx%h' "$out/$name.png") == "$size" ]]
}

fixture="$XDG_DATA_HOME/aurora/appimages/Test.AppImage"
mkdir -p "$(dirname "$fixture")"
python3 scripts/make-test-appimage.py "$fixture"
machine='\267\000'
if [[ $(uname -m) == aarch64 ]]; then machine='\076\000'; fi
printf '%b' "$machine" | dd of="$fixture" bs=1 seek=18 conv=notrunc status=none
chmod +x "$fixture"
for appearance in dark light blue violet amber motion transparency; do
    case "$appearance" in
        light) settings='{"dark":false}' ;;
        blue) settings='{"accent":0}' ;;
        violet) settings='{"accent":1}' ;;
        amber) settings='{"accent":3}' ;;
        motion) settings='{"reduce_motion":true}' ;;
        transparency) settings='{"reduce_transparency":true}' ;;
        *) settings='{"dark":true}' ;;
    esac
    scene "launch-$appearance" 1440x900 "$settings"
    grep -q 'layout name=session.launch x=490 y=352 w=460 h=196' "$tmp/shell.log"
    grep -q 'layout name=session.close x=830 y=490 w=96 h=34' "$tmp/shell.log"
    grep -q 'layout name=session.remove x=514 y=490 w=96 h=34' "$tmp/shell.log"
    scene "launch-confirm-$appearance" 1440x900 "$settings" --test-click 565,506
    grep -q 'layout name=session.launch x=490 y=352 w=460 h=196' "$tmp/shell.log"
    [[ -f "$fixture" ]]
done
scene launch-external 1440x900 '{}'
if grep -q 'layout name=session.remove' "$tmp/shell.log"; then exit 1; fi
scene launch-cancel 1440x900 '{}' --test-click 565,506 --test-click 880,506
[[ -f "$fixture" ]]
scene launch-remove 1440x900 '{}' --test-click 565,506 --test-click 565,506
[[ ! -f "$fixture" ]]

scene small 1280x800 '{"dark":true}'
grep -q 'layout name=session.crash x=440 y=322 w=400 h=156' "$tmp/shell.log"
scene dark 1440x900 '{"dark":true}' --test-click 1010,510
scene light 1440x900 '{"dark":false}'
scene blue 1440x900 '{"accent":0}'
scene violet 1440x900 '{"accent":1}'
scene amber 1440x900 '{"accent":3}'
scene reduced-motion 1440x900 '{"reduce_motion":true}'
scene reduced-transparency 1440x900 '{"reduce_transparency":true}'
scene small 800x600 '{"language":"es"}'
scene dismissed 1440x900 '{}' --test-click 848,487
for appearance in dark light blue violet amber reduced-motion reduced-transparency; do
    case "$appearance" in
        light) settings='{"dark":false}' ;;
        blue) settings='{"accent":0}' ;;
        violet) settings='{"accent":1}' ;;
        amber) settings='{"accent":3}' ;;
        reduced-motion) settings='{"reduce_motion":true}' ;;
        reduced-transparency) settings='{"reduce_transparency":true}' ;;
        *) settings='{}' ;;
    esac
    scene "stack-$appearance" 1440x900 "$settings" --test-click 570,485
done
scene stack-missing 1440x900 '{}' --test-click 570,485
scene stack-scrolled 1440x900 '{}' --test-click 570,485 --test-click 640,420,scroll
scene stack-collapsed 1440x900 '{}' --test-click 570,485 --test-click 490,615
scene stack-copied 1440x900 '{}' --test-click 570,485 --test-click 868,571 --test-click 950,571
scene stack-dragged 1440x900 '{}'

pixel() { convert "$out/$1.png" -format "%[hex:p{$2,$3}]" info: | cut -c1-6; }
[[ $(pixel launch-cancel 842 505) != 3DDBA0 && $(pixel launch-remove 842 505) != 3DDBA0 ]]
for pair in 'dark 3DDBA0' 'light 0E9B6C' 'blue 406EFF' 'violet 8B5CF6' 'amber F59E0B' \
    'reduced-motion 3DDBA0' 'reduced-transparency 3DDBA0'; do
    read -r name accent <<<"$pair"
    surface=0C1216
    [[ "$name" != light ]] || surface=FFFFFF
    variant=${name#reduced-}
    for prefix in launch launch-confirm; do
        [[ $(pixel "$prefix-$variant" 842 505) == "$accent" ]]
    done
    # Left and right inset edges, bottom panel inset, and the action's fill.
    [[ $(pixel "$name" 522 450) == "$surface" && $(pixel "$name" 917 450) == "$surface" ]]
    [[ $(pixel "$name" 720 525) == "$surface" && $(pixel "$name" 814 480) == "$accent" ]]
done
[[ $(pixel small 202 300) == 0C1216 && $(pixel small 494 330) == 3DDBA0 ]]
[[ $(pixel dismissed 814 480) != 3DDBA0 ]]
for pair in 'dark 3DDBA0' 'light 0E9B6C' 'blue 406EFF' 'violet 8B5CF6' 'amber F59E0B' \
    'reduced-motion 3DDBA0' 'reduced-transparency 3DDBA0'; do
    read -r name accent <<<"$pair"
    surface=0C1216
    [[ "$name" != light ]] || surface=FFFFFF
    [[ $(pixel "stack-$name" 442 450) == "$surface" && $(pixel "stack-$name" 997 450) == "$surface" ]]
    [[ $(pixel "stack-$name" 720 656) == "$surface" && $(pixel "stack-$name" 894 610) == "$accent" ]]
    [[ $(pixel "stack-$name" 700 450) != "$surface" ]]
done
[[ $(pixel stack-collapsed 522 450) == 0C1216 && $(pixel stack-collapsed 814 480) == 3DDBA0 ]]
stack_crop() { convert "$out/$1.png" -crop 380x190+480+340 +repage -format '%#' info:; }
[[ $(stack_crop stack-dark) != "$(stack_crop stack-scrolled)" ]]
[[ $(stack_crop stack-dark) != "$(stack_crop stack-missing)" ]]
echo "App crash dialog passed: fatal exit, collapsed and expanded geometry, scroll and copy in $out"
