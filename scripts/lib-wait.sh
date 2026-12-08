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
