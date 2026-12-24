#!/usr/bin/env bash
# Terminal input test: render the same terminal twice, once with synthetic
# "echo hi" keystrokes injected through the compositor. The typed command and
# its output must change the frame.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-term -p aurora-portal

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

PLAIN="${1:-out/frame-term-plain.png}"
TYPED="${2:-out/frame-term-typed.png}"
mkdir -p "$(dirname "$PLAIN")" "$(dirname "$TYPED")"
rm -f "$PLAIN" "$TYPED"

COMP_PID=""
TERM_PID=""
COMP_LOG=""

cleanup() {
    if [[ -n "$TERM_PID" ]]; then
        kill "$TERM_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_LOG" ]]; then
        rm -f "$COMP_LOG"
    fi
}
trap cleanup EXIT

run_scene() {
    local out="$1"
    local injected="$2"
    local socket="wayland-term-input-$$-$RANDOM"
    COMP_LOG="$(mktemp)"

    local extra=()
    if [[ "$injected" == "yes" ]]; then
        extra=(--test-type)
    fi

    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 160 \
        --exit-after-frames 240 \
        "${extra[@]}" \
        >"$COMP_LOG" 2>&1 &
    COMP_PID=$!

    sleep 0.4
    WAYLAND_DISPLAY="$socket" SHELL=/bin/bash \
        "$CARGO_TARGET_DIR/debug/aurora-term" \
        >/dev/null 2>&1 &
    TERM_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$TERM_PID" 2>/dev/null || true
    wait "$TERM_PID" 2>/dev/null || true
    TERM_PID=""

    if [[ "$injected" == "yes" ]] && ! grep -q "injecting terminal input" "$COMP_LOG"; then
        echo "Terminal input test failed: keystrokes were not injected" >&2
        cat "$COMP_LOG" >&2
        exit 1
    fi
    rm -f "$COMP_LOG"
    COMP_LOG=""
}

run_scene "$PLAIN" "no"
run_scene "$TYPED" "yes"

if [[ ! -s "$PLAIN" || ! -s "$TYPED" ]]; then
    echo "Terminal input test failed: missing screenshot" >&2
    exit 1
fi

different="$(compare -metric AE "$PLAIN" "$TYPED" null: 2>&1 || true)"
if (( different < 200 )); then
    echo "Terminal input test failed: typed frame differs by only $different pixels" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "plain: $PLAIN"
    echo "typed: $TYPED"
fi

echo "Terminal input test passed: $TYPED (differing pixels=$different)"

# Use actual pointer and keyboard events and the session clipboard. A PTY
# fixture records what arrived, independent of the rendered selection.
dbus-run-session -- bash -s -- "$CARGO_TARGET_DIR/debug" <<'SCENE'
set -euo pipefail
source scripts/lib-wait.sh
bin=$1
tmp=$(mktemp -d /tmp/aurora-term-copy.XXXXXX)
export XDG_RUNTIME_DIR="$tmp/runtime" XDG_CONFIG_HOME="$tmp/config"
export XDG_STATE_HOME="$tmp/state" AURORA_SESSION_FILE="$tmp/session.json"
export WAYLAND_DISPLAY=aurora-term-copy AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_TERM_COPY_RESULT="$tmp/paste"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"text_size":100}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
mkdir -m 700 "$XDG_RUNTIME_DIR"
pids=()
cleanup() {
    local status=$?
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    if ((status != 0)); then tail -n 15 "$tmp/"*.log >&2; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
cat >"$tmp/fixture" <<'PTY'
#!/usr/bin/env bash
printf '你好 Aurora\n'
IFS= read -r pasted
printf '%s' "$pasted" >"$AURORA_TERM_COPY_RESULT"
stty -echo
IFS= read -r -n 1 control
[[ $control == $'\001' ]] || exit 1
for method in shortcut menu; do
    # Each pass has a fresh tail so a stale clipboard cannot satisfy it.
    printf '%s-start\n' "$method"
    for i in {1..60}; do printf '%s-row-%03d\n' "$method" "$i"; done
    printf '%s-end\n' "$method"
    touch "$AURORA_TERM_COPY_RESULT.$method.ready"
    while IFS= read -r line; do
        printf '%s\n' "$line" >>"$AURORA_TERM_COPY_RESULT.$method"
        [[ "$line" == "$method-end" ]] && break
    done
done
sleep 5
PTY
chmod +x "$tmp/fixture"
RUST_LOG=aurora_comp=info "$bin/aurora-comp" --backend headless --no-xwayland \
    --size 1440x900 --socket "$WAYLAND_DISPLAY" --test-place 130,150 >"$tmp/comp.log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
SHELL="$tmp/fixture" "$bin/aurora-term" >"$tmp/term.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/portal.log" "aurora-portal ready"
wait_for_log "$tmp/comp.log" "mapped window"
sleep .3
object=/org/freedesktop/portal/desktop
session="$object/session/term/clipboard"
call() {
    gdbus call --session --dest org.freedesktop.impl.portal.desktop.aurora \
        --object-path "$object" --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
app=org.aurora.TestClient
[[ $(call CreateSession "$object/request/term/one" "$session" "$app" '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/term/two" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/term/three" "$session" "$app" '' '{}') == *'uint32 0'* ]]
call NotifyPointerMotion "$session" '{}' 147.0 205.0 >/dev/null
call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
call NotifyPointerMotion "$session" '{}' 87.0 0.0 >/dev/null
call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
call NotifyPointerButton "$session" '{}' 273 1 >/dev/null
call NotifyPointerButton "$session" '{}' 273 0 >/dev/null
mkdir -p out
python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$PWD/out/frame-term-selection-menu.png" <<'PY'
import json
import socket
import sys
with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(8)
    connection.connect(sys.argv[1])
    connection.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(connection.makefile().readline())["ok"]
    connection.sendall(json.dumps({"kind": "screenshot", "path": sys.argv[2]}).encode() + b"\n")
    assert json.loads(connection.makefile().readline())["ok"]
PY
[[ $(identify -format '%wx%h' out/frame-term-selection-menu.png) == 1440x900 ]]
key() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
key 1 1; key 1 0
key 29 1; key 42 1; key 46 1; key 46 0; key 42 0; key 29 0
sleep .2
# Only one physical press. Without repeat the first five characters survive.
for _ in {1..6}; do key 30 1; key 30 0; done
key 14 1
sleep 1.1
key 14 0
key 29 1; key 42 1; key 47 1; key 47 0; key 42 0; key 29 0
sleep .3
key 28 1; key 28 0
for _ in {1..30}; do [[ -s "$AURORA_TERM_COPY_RESULT" ]] && break; sleep .05; done
[[ $(cat "$AURORA_TERM_COPY_RESULT") == '你好 Aurora' ]]
echo "Terminal held BackSpace and selection copy passed"
shortcut() { key 29 1; key 42 1; key "$1" 1; key "$1" 0; key 42 0; key 29 0; }
key 29 1; key 30 1; key 30 0; key 29 0
for method in shortcut menu; do
    file="$AURORA_TERM_COPY_RESULT.$method"
    for _ in {1..40}; do [[ -f "$file.ready" ]] && break; sleep .05; done
    [[ -f "$file.ready" ]]
    sleep .2
    if [[ $method == shortcut ]]; then
        shortcut 30
    else
        call NotifyPointerButton "$session" '{}' 273 1 >/dev/null
        call NotifyPointerButton "$session" '{}' 273 0 >/dev/null
        call NotifyPointerMotion "$session" '{}' 32.0 75.0 >/dev/null
        call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
        call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    fi
    sleep .1
    shortcut 46
    sleep .2
    shortcut 47
    sleep .2
    key 28 1; key 28 0
    for _ in {1..40}; do grep -qx "$method-end" "$file" 2>/dev/null && break; sleep .05; done
    grep -qx '你好 Aurora' "$file"
    {
        echo "$method-start"
        for i in {1..60}; do printf '%s-row-%03d\n' "$method" "$i"; done
        echo "$method-end"
    } | diff -u - <(sed -n "/^$method-start$/,/^$method-end$/p" "$file")
    echo "Select all via $method copied scrollback and viewport"
done
SCENE
