#!/usr/bin/env bash
# Exercise two lock surfaces and display changes with real Wayland clients.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-lock
tmp="$(mktemp -d /tmp/aurora-lock-outputs.XXXXXX)"
out="$PWD/out/lock-outputs"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data"
export XDG_STATE_HOME="$tmp/state" AURORA_SESSION_FILE="$tmp/session.json"
export AURORA_LOCK_DEV_PASSWORD=demo RUST_LOG=aurora_comp=info WAYLAND_DISPLAY=lock-outputs
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME/aurora"
ln -s "$PWD/resources/assets/wallpapers" "$XDG_DATA_HOME/aurora/backgrounds"
printf '%s\n' '{"dark":true,"text_size":100,"reduce_motion":true}' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"
stage_scene_binaries "$tmp/bin" aurora-comp aurora-lock
comp_pid=
lock_pid=
cleanup() {
    if (($? != 0)); then
        tail -n 40 -- "$tmp/"*.log >&2
    fi
    for pid in "$lock_pid" "$comp_pid"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    rm -rf "$tmp"
}
trap cleanup EXIT

start_compositor() {
    local name="$1"
    shift
    export WAYLAND_DISPLAY="$name"
    "$tmp/bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
        --socket "$WAYLAND_DISPLAY" --exit-after-ms 25000 "$@" >"$tmp/$name.log" 2>&1 &
    comp_pid=$!
    wait_for_socket "$WAYLAND_DISPLAY"
    wait_for_socket aurora-control.sock
}

control() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$@" <<'PY'
import json
import socket
import sys

path, kind, params, *expected_error = sys.argv[1:]
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(8)
    connection.connect(path)
    connection.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(connection.makefile().readline())["ok"]
    connection.sendall(json.dumps(dict(json.loads(params), kind=kind)).encode() + b"\n")
    reply = json.loads(connection.makefile().readline())
    if expected_error:
        assert not reply["ok"] and expected_error[0] in str(reply), reply
    else:
        assert reply["ok"], reply
PY
}

# The second 1440×900 baseline is offset on both axes. Each region must show
# its own clock. A lock incorrectly rendered at the desktop origin fails
# the second crop.
rm -f "$out/locked.png" "$out/unlocked.png" "$out/blanked.png" "$out/awake.png"
start_compositor dual-lock --output 1440x900+1440+128 --test-lock \
    --screenshot "$out/locked.png" --screenshot-on-lock
wait "$comp_pid"
comp_pid=
[[ $(identify -format '%wx%h' "$out/locked.png") == 2880x1028 ]]
for offset in '440+120' '1880+248'; do
    clock_ink="$(convert "$out/locked.png" -crop "400x220+$offset" +repage \
        -colorspace Gray -threshold 70% -format '%[fx:mean]' info:)"
    awk -v ink="$clock_ink" 'BEGIN { exit !(ink > 0.01) }'
done

# Keep the authenticated client's shared password field across an output
# change. The final pointer click lands on the newly attached second
# surface, at the local submit button's centre (866, 560).
start_compositor hotplug-lock --test-lock --test-lock-password demo --test-lock-type-only \
    --test-click-frame 900 --test-click 2306,688 \
    --screenshot "$out/unlocked.png" --screenshot-on-unlock
log="$tmp/hotplug-lock.log"
wait_for_log "$log" 'lock output configured 1440x900' 100
wait_for_log "$log" 'lock test input finished' 100
control display.attach '{"spec":"1440x900+1440+128"}'
wait_for_log "$log" 'new session lock surface.*Aurora-virtual-1'
control display.mode '{"output":"Aurora-virtual-1","width":1280,"height":800}'
wait_for_log "$log" 'lock output configured 1280x800'
control display.detach '{"output":"Aurora-0"}'
wait_for_log "$log" 'lock output removed, 1 remaining'
control display.attach '{"spec":"1440x900+1280+128"}'
wait_for_log "$log" 'new session lock surface.*Aurora-virtual-2'
control display.position '{"output":"Aurora-virtual-2","x":1440,"y":128}'
control screenshot "{\"path\":\"$out/private.png\"}" "session locked"
control perf.sample '{"duration_ms":100}' "session locked"
wait "$comp_pid"
comp_pid=
grep -q 'session unlocked' "$log"
[[ -s "$out/unlocked.png" ]]

# A test-only idle clock blanks the displays before locking. The lock remains
# black until a pointer move wakes the active output.
start_compositor blanked-lock --test-idle 660 --test-lock \
    --screenshot-frame 90 --screenshot "$out/blanked.png"
wait "$comp_pid"
comp_pid=
grep -q 'session lock confirmed' "$tmp/blanked-lock.log"
[[ $(convert "$out/blanked.png" -colorspace Gray -format '%[fx:maxima]' info:) == 0 ]]
start_compositor waking-lock --test-idle 660 --test-lock \
    --test-click-frame 120 --test-click 1040,120 \
    --screenshot-on-lock --screenshot "$out/awake.png"
wait "$comp_pid"
comp_pid=
grep -q 'waking the display' "$tmp/waking-lock.log"
convert "$out/awake.png" -crop 400x220+440+120 +repage -colorspace Gray \
    -threshold 70% -format '%[fx:mean]' info: | awk '{ exit !($1 > 0.01) }'

# Losing a confirmed lock client must keep both capture and unlock blocked
# while displays are reconfigured.
start_compositor abandoned-lock
"$tmp/bin/aurora-lock" --boot >"$tmp/locker.log" 2>&1 &
lock_pid=$!
wait_for_log "$tmp/locker.log" 'lock output configured 1440x900' 100
kill "$lock_pid"
wait "$lock_pid" 2>/dev/null || true
lock_pid=
wait_for_log "$tmp/abandoned-lock.log" 'the lock client disappeared; keeping the session locked'
control display.attach '{"spec":"1440x900+1440+128"}'
control display.detach '{"output":"Aurora-0"}'
control screenshot "{\"path\":\"$out/private.png\"}" "session locked"
echo "Lock output tests passed"
