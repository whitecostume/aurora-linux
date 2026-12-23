#!/usr/bin/env bash
# Drive the actual Wayland lock client against fake logind and greetd services.
set -Eeuo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
if [[ "${1:-}" != --fixture ]]; then
    namespace=(--mount --propagation private)
    if [[ "$(id -u)" != 0 ]]; then
        namespace+=(--user --map-root-user)
    fi
    if ! unshare "${namespace[@]}" -- true; then
        echo "Login handoff test needs permission to create a private mount namespace." >&2
        exit 1
    fi
    # A prebuilt directory is useful when iterating on the mocks. By default
    # the test compiles the actual compositor and lock client from this tree.
    if [[ -z "${AURORA_LOGIN_TEST_BIN_DIR:-}" ]]; then
        cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-lock
    fi
    tmp="$(mktemp -d /tmp/aurora-login-handoff.XXXXXX)"
    trap 'rm -rf -- "$tmp"' EXIT
    # Bind fake users only inside the test's private mount namespace. All
    # authentication goes to the fake greetd socket.
    cat >"$tmp/passwd" <<'PASSWD'
root:x:0:0:root:/root:/bin/bash
alice:x:1000:1000:Alice:/nonexistent:/bin/bash
bob:x:1001:1001:Bob:/nonexistent:/bin/bash
PASSWD
    printf 'UID_MIN 1000\n' >"$tmp/login.defs"
    unshare "${namespace[@]}" -- bash -ec '
        mount --bind "$1/passwd" /etc/passwd
        mount --bind "$1/login.defs" /etc/login.defs
        exec bash "$2" --fixture "$1"
    ' bash "$tmp" "$0"
    exit
fi

bin="${AURORA_LOGIN_TEST_BIN_DIR:-$CARGO_TARGET_DIR/debug}"
tmp="${2:?missing fixture directory}"
pids=()
bus_pid=
finish_scene() {
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    pids=()
}
cleanup() {
    local status=$?
    if (( status != 0 )) && [[ -d "$tmp/scenes" ]]; then
        tail -n 30 "$tmp"/scenes/*/*.log >&2 || true
    fi
    finish_scene
    if [[ -n "$bus_pid" ]]; then
        kill "$bus_pid" 2>/dev/null || true
        wait "$bus_pid" 2>/dev/null || true
    fi
}
trap cleanup EXIT
trap 'echo "Login handoff test failed at line $LINENO." >&2' ERR

unset AURORA_TEST_GREETER AURORA_LOCK_DEV_PASSWORD WAYLAND_SOCKET AURORA_MULTI_USER
export XDG_RUNTIME_DIR="$tmp/runtime" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe AURORA_LAYOUT_DUMP=1
export AURORA_POWER_DRY_RUN=1 RUST_LOG=aurora_comp=info,smithay=error
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '{"text_size":100,"reduce_motion":true,"lock":{"users":true,"media":false,"notifications":false}}\n' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"

# Both clients see the private bus in place of logind and use unique Wayland
# sockets and session files for each test.
export DBUS_SYSTEM_BUS_ADDRESS
dbus-daemon --session --nofork --print-address=1 >"$tmp/bus.address" &
bus_pid=$!
wait_for_log "$tmp/bus.address" '^unix:'
DBUS_SYSTEM_BUS_ADDRESS="$(<"$tmp/bus.address")"
export DBUS_SESSION_BUS_ADDRESS="$DBUS_SYSTEM_BUS_ADDRESS"

scene() {
    local mode="$1" expected="$2"
    shift 2
    local dir="$tmp/scenes/$mode"
    mkdir -p "$dir"
    export WAYLAND_DISPLAY="wayland-handoff-$mode" AURORA_SESSION_FILE="$dir/session.json"
    export GREETD_SOCK="$dir/greetd.sock"
    local -a lock=(--greeter)
    if [[ "$mode" == switch-* ]]; then
        export AURORA_MULTI_USER=1
        lock=()
    fi
    python3 scripts/login-handoff-mock.py "$mode" "$GREETD_SOCK" >"$dir/services.log" 2>&1 &
    pids+=("$!")
    wait_for_log "$dir/services.log" '^ready$'
    "$bin/aurora-comp" --backend headless --no-xwayland --size 800x600 \
        --socket "$WAYLAND_DISPLAY" --exit-after-ms 15000 --exit-after-frames 600 \
        "$@" >"$dir/comp.log" 2>&1 &
    local comp_pid=$!
    pids+=("$comp_pid")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-lock" "${lock[@]}" >"$dir/client.log" 2>&1 &
    local lock_pid=$!
    pids+=("$lock_pid")
    wait_for_log "$dir/comp.log" 'session lock confirmed'
    if [[ "$mode" == refresh ]]; then
        wait_for_log "$dir/client.log" 'greeter.cancel'
        # The greeter starts with Bob selected and Alice locked on a
        # different VT. Retire that desktop and remove Bob while it runs.
        printf 'root:x:0:0:root:/root:/bin/bash\nalice:x:1000:1000:Alice:/nonexistent:/bin/bash\n' >"$tmp/passwd"
        touch "$dir/refresh"
        wait_for_log "$dir/services.log" '^logind alice closing$'
        wait_for_log "$dir/client.log" "$expected" 120
    elif [[ "$mode" == inactive ]]; then
        wait_for_log "$dir/client.log" "$expected" 120
    else
        wait_for_log "$dir/services.log" "$expected" 120
    fi
    if [[ "$mode" == accept ]]; then
        for _ in {1..30}; do
            if ! kill -0 "$lock_pid" 2>/dev/null; then break; fi
            sleep .1
        done
        ! kill -0 "$lock_pid" 2>/dev/null || return 1
        wait "$lock_pid"
        wait_for_log "$dir/comp.log" 'keeping the session locked'
    else
        kill -0 "$lock_pid"
    fi
    kill -0 "$comp_pid"
    ! grep -Eq 'session unlocked|unlocked after' "$dir"/{comp,client}.log || return 1
    ! grep -q '^mock error:' "$dir/services.log" || return 1
    case "$mode" in
        accept) grep -qx 'greetd start_session' "$dir/services.log" ;;
        reject)
            ! grep -q '^greetd start_session' "$dir/services.log" || return 1
            wait_for_log "$dir/client.log" 'greeter rejected 0'
            ;;
        switch-*)
            # Verify that the desktop reports itself locked before logind
            # receives the request to switch to the greeter.
            local switch_message='logind activate greeter'
            [[ "$mode" != switch-new ]] || switch_message='logind vt 2'
            if [[ "$mode" == switch-fail ]]; then
                switch_message+=$'\nlogind idle false'
                wait_for_log "$dir/client.log" '^greeter rejected ' 120
            fi
            [[ "$(grep '^logind ' "$dir/services.log")" == $'logind locked true\nlogind idle false\nlogind idle true\n'"$switch_message" ]] || return 1
            ! grep -q '^greetd connected' "$dir/services.log" || return 1
            ;;
        resume-stale)
            wait_for_log "$dir/client.log" '^greeter rejected ' 120
            ! grep -Eq '^logind vt|^greetd connected' "$dir/services.log" || return 1
            ;;
        back|resume|inactive|refresh)
            ! grep -q '^greetd connected' "$dir/services.log" || return 1
            ;;
    esac
    finish_scene
}

scene reject '^greetd cancel_session$' --test-lock-password demo
scene accept '^greetd start_session$' --test-lock-password demo
scene inactive 'greeter rejected 0' --test-lock-password demo
scene back '^logind activate alice$' --test-click-frame 120 --test-click 80,565
# When resuming, Bob is selected initially because Alice already has a
# locked session. Move to Alice in the chooser and activate her account.
scene resume '^logind activate alice$' --test-click-frame 120 --test-click 709,562
scene resume-stale '^logind activate alice$' --test-click-frame 120 --test-click 709,562
scene switch-existing '^logind activate greeter$' --test-click-frame 120 --test-click 720,565
scene switch-new '^logind vt 2$' --test-click-frame 120 --test-click 720,565
scene switch-fail '^logind activate greeter$' --test-click-frame 120 --test-click 720,565
scene refresh '^greeter inventory accounts=1 selected=0 back=false$'

echo "Login handoff passed: authentication, switching, recovery, return, resume and account refresh."
