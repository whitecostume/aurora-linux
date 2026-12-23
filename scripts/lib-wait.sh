#!/usr/bin/env bash
# Shared test helpers. Source this from a `test-*.sh`:
#
#   source "$(dirname "${BASH_SOURCE[0]}")/lib-wait.sh"
#   wait_for_socket "$SOCKET" || fail "the compositor never listened"
#
# Background: every integration test used to `sleep 0.4` after starting the
# compositor and hope the socket existed. On llvmpipe, EGL init plus font
# loading occasionally takes longer, and the client then dies with "Could not
# find wayland compositor" — a flake that has nothing to do with the feature
# under test. `test-perf.sh` grew a wait for this reason; this is the same
# logic in one place so the rest can use it.

export AURORA_DEV_UNSIGNED=1
export AURORA_TEST_SCREENSHOT_CLIENT="$(command -v python3)"

# Cargo may replace a running executable when a concurrent build unifies
# different features. Pin all trusted siblings for the lifetime of a scene.
stage_scene_binaries() {
    local directory="$1" program
    shift
    mkdir "$directory"
    for program in "$@"; do
        ln "$CARGO_TARGET_DIR/debug/$program" "$directory/$program" 2>/dev/null ||
            cp --reflink=auto "$CARGO_TARGET_DIR/debug/$program" "$directory/$program"
    done
}

# Wait until $1 is a Unix socket, up to $2 tenths of a second (default 100 =
# 10 s). Returns 0 on success, 1 on timeout.
wait_for_socket() {
    local socket="$1"
    local attempts="${2:-100}"
    local runtime="${XDG_RUNTIME_DIR:-}"
    local path
    if [[ "$socket" == /* ]]; then
        path="$socket"
    elif [[ -n "$runtime" ]]; then
        path="$runtime/$socket"
    else
        path="$socket"
    fi
    local i
    for ((i = 0; i < attempts; i++)); do
        [[ -S "$path" ]] && return 0
        sleep 0.1
    done
    return 1
}

# Wait until a process has printed $2 in its log file $1, up to $3 tenths
# (default 50 = 5 s). Used for "the compositor created the layer surface"
# style handshakes where a socket is not the signal.
wait_for_log() {
    local log="$1"
    local pattern="$2"
    local attempts="${3:-50}"
    local i
    for ((i = 0; i < attempts; i++)); do
        grep -q -- "$pattern" "$log" 2>/dev/null && return 0
        sleep 0.1
    done
    return 1
}

# Capture the current frame after the scene has reached its expected state.
capture_headless() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$1" <<'PY'
import json
import socket
import sys

with socket.socket(socket.AF_UNIX) as connection:
    connection.settimeout(20)
    connection.connect(sys.argv[1])
    connection.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(connection.makefile().readline())["ok"]
    request = {"kind": "screenshot", "path": sys.argv[2]}
    connection.sendall(json.dumps(request).encode() + b"\n")
    reply = json.loads(connection.makefile().readline())
    assert reply["ok"], reply
PY
}
