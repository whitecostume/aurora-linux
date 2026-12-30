#!/usr/bin/env bash
# UF46 end-to-end test: native screenshot & screen-recording overlay toolbar,
# PrintScreen / Super+Shift+S shortcuts, window-snap PNG + clipboard + thumbnail
# toast, live top-ribbon recording pill + playable MP4, and mixed-scale
# multi-output capture accuracy.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-portal -p aurora-screencast -p aurora-test-client

bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d /tmp/aurora-capture.XXXXXX)
out="$ROOT/out/capture"
mkdir -p "$out" "$tmp/run" "$tmp/config/aurora" "$tmp/pictures"
chmod 700 "$tmp/run"

export XDG_RUNTIME_DIR="$tmp/run"
export XDG_CONFIG_HOME="$tmp/config"
export XDG_PICTURES_DIR="$tmp/pictures"
export AURORA_ASSET_DIR="$ROOT/resources/assets"
export AURORA_LAYOUT_DUMP=1
export AURORA_PORTAL_AUTO_APPROVE=1
export RUST_LOG=aurora_comp=info,smithay=error

DATA_ROOT="$tmp/share"
bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1
export XDG_DATA_DIRS="$DATA_ROOT/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

pids=()
stop_all() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    local code=$?
    if ((code != 0)); then
        tail -n 30 -- "$tmp/"*.log >&2 || true
    fi
    stop_all
    rm -rf "$tmp"
}
trap cleanup EXIT

configure() {
    local path="$XDG_CONFIG_HOME/aurora/settings.json"
    printf '{"language":"zh-CN","dark":%s,"accent":2,"reduce_motion":true,"clipboard_history":true}\n' "$1" >"$path.tmp"
    mv "$path.tmp" "$path"
}

object=/org/freedesktop/portal/desktop
session="$object/session/capture/test"
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" 1 >/dev/null
    call NotifyKeyboardKeycode "$session" '{}' "$1" 0 >/dev/null
}
capture_screen() {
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

configure true
export WAYLAND_DISPLAY="aurora-capture-$$"
export AURORA_SESSION_FILE="$tmp/session.json"

"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 --socket "$WAYLAND_DISPLAY" \
    >"$tmp/comp.log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"

"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
"$bin/aurora-shell" >"$tmp/shell.log" 2>&1 & pids+=("$!")
"$bin/aurora-test-client" --app-id org.aurora.Editor --width 640 --height 420 --color 22C58A \
    >"$tmp/client.log" 2>&1 & pids+=("$!")

wait_for_log "$tmp/portal.log" 'aurora-portal ready'
wait_for_log "$tmp/comp.log" 'mapped window'
wait_for_log "$tmp/shell.log" 'ribbon.clock'

[[ $(call CreateSession "$object/request/capture/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/capture/two" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/capture/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]

# 1. PrintScreen (evdev 99) opens the native capture toolbar in Region mode.
key 99
wait_for_log "$tmp/shell.log" 'capture overlay opened'
wait_for_log "$tmp/shell.log" 'layout name=capture.bar '
capture_screen overlay-region-dark

# Verify Light theme overlay fidelity too.
configure false
sleep 0.35
capture_screen overlay-region-light
configure true
sleep 0.25

# 2. Press '2' (evdev 3) for Window snap mode, capture overlay, then Enter (evdev 28).
key 3
sleep 0.2
capture_screen overlay-window-dark
key 28
wait_for_log "$tmp/shell.log" 'screenshot saved path=' 120
wait_for_log "$tmp/shell.log" 'toast: 已保存截图并复制到剪贴板' 120
sleep 0.25
capture_screen toast-dark

# Verify saved PNG matches the snapped window dimensions (not full 1440x900).
shot_file=$(ls -t "$XDG_PICTURES_DIR/Screenshots/"Aurora-*.png | head -n1)
test -s "$shot_file"
python3 - "$shot_file" <<'PY'
import struct, sys
data = open(sys.argv[1], "rb").read()
assert data[:8] == b"\x89PNG\r\n\x1a\n", "invalid PNG header"
w, h = struct.unpack(">II", data[16:24])
print(f"Window-snapped PNG: {w}x{h}")
assert w == 802 and h == 556, f"unexpected window shot size {w}x{h}"
PY

# 3. Super+Shift+S (evdev 125 + 42 + 31) opens capture -> 'r' (19) Record -> '3' (4) Fullscreen -> Enter (28).
call NotifyKeyboardKeycode "$session" '{}' 125 1 >/dev/null
call NotifyKeyboardKeycode "$session" '{}' 42 1 >/dev/null
key 31
call NotifyKeyboardKeycode "$session" '{}' 42 0 >/dev/null
call NotifyKeyboardKeycode "$session" '{}' 125 0 >/dev/null
wait_for_log "$tmp/shell.log" 'capture overlay opened' 120
key 19
key 4
key 28
wait_for_log "$tmp/shell.log" 'screen recording started' 120
wait_for_log "$tmp/shell.log" 'layout name=ribbon.recording ' 120
sleep 1.2
capture_screen ribbon-recording

# Pressing PrintScreen stops recording and cleanly finalizes the MP4.
key 99
wait_for_log "$tmp/shell.log" 'recording saved path=' 120
rec_file=$(ls -t "$XDG_PICTURES_DIR/Screenshots/"Aurora-*.mp4 | head -n1)
test -s "$rec_file"
ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,width,height -of default=nw=1 "$rec_file" | tee "$tmp/ffprobe.txt"
grep -q 'width=1440' "$tmp/ffprobe.txt"
grep -q 'height=900' "$tmp/ffprobe.txt"

stop_all

# 4. Mixed-scale multi-output accuracy: Output 0 (1440x900@1.0) + Output 1 (1280x800@1.5 -> 1920x1200).
export WAYLAND_DISPLAY="aurora-capture-multi-$$"
"$bin/aurora-comp" --backend headless --no-xwayland \
    --size 1440x900 --output "1280x800+1440+0@1.5" \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp-multi.log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"

multi_mp4="$tmp/multi-out1.mp4"
"$bin/aurora-screencast" --output Aurora-1 --record "$multi_mp4" --fps 10 --frames 4 >"$tmp/rec-multi.log" 2>&1
grep -q 'recording-started .* size 1920x1200' "$tmp/rec-multi.log"
test -s "$multi_mp4"
ffprobe -v error -select_streams v:0 -show_entries stream=width,height -of default=nw=1 "$multi_mp4" | tee "$tmp/ffprobe-multi.txt"
grep -q 'width=1920' "$tmp/ffprobe-multi.txt"
grep -q 'height=1200' "$tmp/ffprobe-multi.txt"

# Exercise the bootc encoder even on developer hosts that have FFmpeg.
if command -v gst-launch-1.0 >/dev/null; then
    mkdir "$tmp/gst-bin"
    ln -s "$(command -v gst-launch-1.0)" "$tmp/gst-bin/"
    gst_mp4="$tmp/gst-region.mp4"
    PATH="$tmp/gst-bin" "$bin/aurora-screencast" --output Aurora-0 \
        --record "$gst_mp4" --region 10,10,129,65 --fps 10 >"$tmp/rec-gst.log" 2>&1 &
    gst_pid=$!
    pids+=("$gst_pid")
    wait_for_log "$tmp/rec-gst.log" 'recording-started .* size 129x65'
    kill -INT "$gst_pid"
    wait "$gst_pid"
    ffprobe -v error -select_streams v:0 -show_entries stream=codec_name,width,height \
        -of default=nw=1 "$gst_mp4" >"$tmp/ffprobe-gst.txt"
    grep -qx 'codec_name=h264' "$tmp/ffprobe-gst.txt"
    grep -qx 'width=130' "$tmp/ffprobe-gst.txt"
    grep -qx 'height=66' "$tmp/ffprobe-gst.txt"
    ffmpeg -v error -xerror -i "$gst_mp4" -f null -
else
    echo "Skipping GStreamer recording (gst-launch-1.0 is unavailable)"
fi

echo "Capture (UF46) end-to-end suite passed: $out"
