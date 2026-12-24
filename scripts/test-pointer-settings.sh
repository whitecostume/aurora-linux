#!/usr/bin/env bash
# N15: pointer speed and acceleration, end to end.
#
# The slider lives in the settings window, but the thing worth testing is that
# moving it reaches the compositor and is applied to libinput — and that a
# device plugged in later gets the stored values. A headless session has no
# real mouse, so this drives the real `pointer.apply` control request and
# asserts on the compositor's reply and log, checks the live settings-file
# reload, and renders the page at a stored position.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

TMP="$(mktemp -d /tmp/aurora-pointer-settings.XXXXXX)"
COMP_PID=""
APP_PID=""
cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Pointer settings test failed: $1" >&2
    echo "--- compositor ---" >&2
    tail -30 "$TMP/comp.log" 2>/dev/null || true
    exit 1
}

# A private config so the developer's own pointer settings cannot leak in.
export XDG_CONFIG_HOME="$TMP/config"
mkdir -p "$XDG_CONFIG_HOME/aurora"

# ---- 1. the control request reaches the compositor -----------------------
SOCKET="wayland-pointer-settings-$$"
: >"$TMP/comp.log"
# NO_COLOR keeps the tracing output free of ANSI escapes so the assertions can
# match the exact values.
NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --exit-after-frames 900 \
    --no-xwayland \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
sleep 0.5

CONTROL="$XDG_RUNTIME_DIR/aurora-control.sock"
for _ in $(seq 1 60); do
    [[ -S "$CONTROL" ]] && break
    sleep 0.1
done
[[ -S "$CONTROL" ]] || fail "the compositor control socket did not appear"

request() {
    python3 -I - "$CONTROL" "$1" <<'PY'
import json, socket, sys
path, payload = sys.argv[1], sys.argv[2]
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(path)
s.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
assert json.loads(s.makefile().readline())["ok"]
s.sendall(payload.encode() + b"\n")
data = b""
while not data.endswith(b"\n"):
    chunk = s.recv(4096)
    if not chunk:
        break
    data += chunk
reply = json.loads(data)
# `data` is a JSON string holding the per-request payload; print it so the
# shell can assert with grep instead of matching escaped quotes.
if reply.get("ok") and reply.get("data"):
    print(reply["data"])
else:
    print(json.dumps(reply))
PY
}

# A speed of 5 must come back clamped to 1.0, not passed through.
REPLY="$(request '{"kind":"pointer.apply","speed":5.0,"acceleration":false,"natural_scroll":false,"tap_to_click":false,"mouse_natural_scroll":true,"scroll_speed":2.3}')"
echo "$REPLY" | grep -q '"speed":1' || fail "the speed was not clamped: $REPLY"
echo "$REPLY" | grep -q '"acceleration":false' || fail "the profile was not stored: $REPLY"
echo "$REPLY" | grep -q '"natural_scroll":false' || fail "natural_scroll was not stored: $REPLY"
echo "$REPLY" | grep -q '"tap_to_click":false' || fail "tap_to_click was not stored: $REPLY"
echo "$REPLY" | grep -q '"devices":0' || fail "the headless device count is wrong: $REPLY"

# A speed-only request keeps the profile and touchpad toggles the previous call set.
REPLY="$(request '{"kind":"pointer.apply","speed":-9.0}')"
echo "$REPLY" | grep -q '"speed":-1' || fail "the low clamp is wrong: $REPLY"
echo "$REPLY" | grep -q '"acceleration":false' \
    || fail "a speed-only request changed the profile: $REPLY"
echo "$REPLY" | grep -q '"natural_scroll":false' \
    || fail "a speed-only request changed natural_scroll: $REPLY"
echo "$REPLY" | grep -q '"tap_to_click":false' \
    || fail "a speed-only request changed tap_to_click: $REPLY"

echo "$REPLY" | grep -q '"mouse_natural_scroll":true' || fail "mouse direction lost: $REPLY"
echo "$REPLY" | grep -q '"scroll_speed":2.3' || fail "wheel multiplier lost: $REPLY"
REPLY="$(request '{"kind":"keyboard.apply"}')"
echo "$REPLY" | grep -q '"repeat_delay":500,"repeat_rate":30' || fail "bad defaults: $REPLY"
request '{"kind":"keyboard.apply","repeat_rate":100}' >/dev/null
REPLY="$(request '{"kind":"keyboard.apply","repeat_delay":347}')"
echo "$REPLY" | grep -q '"repeat_delay":350,"repeat_rate":60' || fail "partial repeat change: $REPLY"

grep -q "pointer settings applied" "$TMP/comp.log" \
    || fail "the compositor never logged applying the pointer settings"

# ---- 2. a settings file change is picked up while running ---------------
cat >"$XDG_CONFIG_HOME/aurora/settings.json" <<'EOF'
{
  "dark": true,
  "accent": 0,
  "reduce_motion": true,
  "text_size": 125,
  "reduce_transparency": false,
  "displays": [],
  "pointer": { "speed": -0.5, "acceleration": true }
}
EOF
applied=""
for _ in $(seq 1 80); do
    if grep -q "pointer_speed=-0.5" "$TMP/comp.log"; then
        applied=1
        break
    fi
    sleep 0.1
done
[[ -n "$applied" ]] || fail "a settings file change did not reach the compositor"

kill "$COMP_PID" 2>/dev/null || true
wait "$COMP_PID" 2>/dev/null || true
COMP_PID=""

# ---- 3. the page renders the slider at the stored position --------------
PAGE="$OUT_DIR/frame-settings-pointer.png"
rm -f "$PAGE"
SOCKET="wayland-pointer-page-$$"
: >"$TMP/page.log"
NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --size 1280x800 --screenshot "$PAGE" \
    --screenshot-frame 100 \
    --exit-after-frames 150 \
    --no-xwayland \
    >"$TMP/page.log" 2>&1 &
COMP_PID=$!
sleep 0.5
WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-settings" --pointer \
    >"$TMP/app.log" 2>&1 &
APP_PID=$!
wait "$COMP_PID" || true
COMP_PID=""
kill "$APP_PID" 2>/dev/null || true
wait "$APP_PID" 2>/dev/null || true
APP_PID=""
[[ -s "$PAGE" ]] || fail "no screenshot of the pointer page"
grep -q "mapped window" "$TMP/page.log" || fail "the settings window never mapped"

accent="$(convert "$PAGE" -crop 722x12+377+310 +repage -format %c histogram:info:- |
    awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (b > 150 && b > r + 40 && b > g + 30) n += $1+0 } END { print n+0 }')"
(( accent > 600 && accent < 1000 )) || fail "expected a quarter-filled speed slider ($accent px)"

echo "Pointer settings test passed: clamp, profile retention, live file reload, $PAGE (slider)"
