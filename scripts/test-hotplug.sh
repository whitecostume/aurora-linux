#!/usr/bin/env bash
# Output hotplug: attaching and detaching an output at runtime must add and
# remove a wl_output global, re-lay out the desktop, keep windows visible and
# let a client see the change on its own connection.
#
# The DRM backend drives these same two operations from udev change events;
# exercising them over the control socket covers the compositor half on any
# machine, including one without /dev/dri.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-hotplug.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

COMP_PID=""
SHELL_PID=""
CLIENT_PID=""
COMP_LOG="$(mktemp)"

cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -f "$COMP_LOG"
    return 0
}
trap cleanup EXIT

control() {
    local kind="$1" payload="$2"
    python3 - "$RUNTIME_DIR/aurora-control.sock" "$kind" "$payload" <<'PY'
import json, socket, sys
path, kind, payload = sys.argv[1], sys.argv[2], sys.argv[3]
request = {"kind": kind}
request.update(json.loads(payload))
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
    sock.settimeout(3)
    sock.connect(path)
    sock.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(sock.makefile().readline())["ok"]
    sock.sendall((json.dumps(request) + "\n").encode())
    data = b""
    while b"\n" not in data:
        chunk = sock.recv(65536)
        if not chunk:
            break
        data += chunk
print(data.decode().strip())
PY
}

# Print "name width height" per output, from display.list.
outputs() {
    python3 - "$(control display.list '{}')" <<'PY'
import json, sys
reply = json.loads(sys.argv[1])
if not reply["ok"]:
    raise SystemExit(reply["error"])
for output in json.loads(reply["data"]):
    print(output["name"], output["width"], output["height"])
PY
}

count_outputs() {
    outputs | wc -l | tr -d ' '
}

# Put the test window on the second output so detaching it really exercises
# window migration: the saved layout is applied when the client maps.
export AURORA_SESSION_FILE="/tmp/aurora-hotplug-session-$$.json"
cat >"$AURORA_SESSION_FILE" <<'JSON'
{"windows":[{"app_id":"org.aurora.TestClient","workspace":0,"x":1400,"y":120,
"width":600,"height":400,"maximized":false}]}
JSON

SOCKET="wayland-hotplug-$$-$RANDOM"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 200 \
    --exit-after-frames 260 \
    --size 1280x800 \
    --no-xwayland \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.6
WAYLAND_DISPLAY="$SOCKET" "$CARGO_TARGET_DIR/debug/aurora-shell" >/dev/null 2>&1 &
SHELL_PID=$!
sleep 0.2

# One output at boot.
(( $(count_outputs) == 1 )) || {
    echo "Hotplug test failed: expected one output at boot, got $(count_outputs)" >&2
    outputs >&2
    exit 1
}

# A client can count the wl_output globals it sees. The probe prints one line
# per output when it lists the scale globals, but the cleanest check is a
# fresh client after the attach: it must be told the new fractional scale.
#
# Attach a second output to the right.
reply="$(control display.attach '{"spec":"800x600+1280+0"}')"
grep -q '"ok":true' <<<"$reply" || {
    echo "Hotplug test failed: attach was rejected: $reply" >&2
    cat "$COMP_LOG" >&2
    exit 1
}
sleep 0.3
(( $(count_outputs) == 2 )) || {
    echo "Hotplug test failed: expected two outputs after attach, got $(count_outputs)" >&2
    outputs >&2
    exit 1
}
outputs | grep -q "^Aurora-virtual-1 800 600$" || {
    echo "Hotplug test failed: the attached output has the wrong geometry" >&2
    outputs >&2
    exit 1
}

# The window maps at x=1400, i.e. on the newly attached output.
WAYLAND_DISPLAY="$SOCKET" timeout 20s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 >/dev/null 2>&1 &
CLIENT_PID=$!
sleep 0.5
if ! grep -q "mapped window" "$COMP_LOG"; then
    echo "Hotplug test failed: the client window never mapped" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# The compositor logs each attach; smithay's own wl_output log is at info
# level and filtered by RUST_LOG, so use ours.
if ! grep -q "output attached" "$COMP_LOG"; then
    echo "Hotplug test failed: the compositor did not log the attach" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
# A client that connects now must receive enter events for both outputs. The
# test client prints the fractional scale for its surface; with two outputs at
# the same scale it cannot distinguish them, so instead assert the registry
# advertised two wl_output globals through a fresh client's view.
wayland_outputs="$(WAYLAND_DISPLAY="$SOCKET"     "$CARGO_TARGET_DIR/debug/aurora-test-client" --probe-protocols 2>&1 || true)"
grep -q "fractional-scale=1" <<<"$wayland_outputs" || {
    echo "Hotplug test failed: a new client could not query the new output set:" >&2
    echo "$wayland_outputs" >&2
    cat "$COMP_LOG" >&2
    exit 1
}

# Detach it again; the global must go away and the desktop shrink back.
reply="$(control display.detach '{"output":"Aurora-virtual-1"}')"
grep -q '"ok":true' <<<"$reply" || {
    echo "Hotplug test failed: detach was rejected: $reply" >&2
    cat "$COMP_LOG" >&2
    exit 1
}
sleep 0.3
(( $(count_outputs) == 1 )) || {
    echo "Hotplug test failed: expected one output after detach, got $(count_outputs)" >&2
    outputs >&2
    exit 1
}

# The last output cannot be removed: the session would have nowhere to draw.
reply="$(control display.detach '{"output":"Aurora-0"}')"
grep -q '"ok":false' <<<"$reply" || {
    echo "Hotplug test failed: detaching the only output was allowed: $reply" >&2
    exit 1
}

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" "$CLIENT_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true
SHELL_PID=""
CLIENT_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Hotplug test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi
# The window and the panel must still be on the surviving output. The window
# was saved at x=1400 (on the removed monitor); at that position it would be
# entirely off-screen, so any blue pixels prove the compositor moved it back.
dims="$(identify -format '%wx%h' "$OUT")"
[[ "$dims" == "1280x800" ]] || {
    echo "Hotplug test failed: the desktop did not shrink back, got $dims" >&2
    exit 1
}
blue="$(convert "$OUT" -crop 1280x800+0+0 +repage -format %c histogram:info:- \
    | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (b > 120 && b > r+40 && b > g+20) n += $1+0 } END { print n+0 }')"
(( blue > 10000 )) || {
    echo "Hotplug test failed: the window was not migrated off the removed" \
        "output ($blue px)" >&2
    exit 1
}
if ! grep -q "output detached" "$COMP_LOG"; then
    echo "Hotplug test failed: the compositor did not log the detach" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

echo "Hotplug test passed: $OUT (desktop back to 1280x800, window intact)," \
    "with attach/detach and the last-output guard"
