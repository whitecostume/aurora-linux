#!/usr/bin/env bash
# Drive the installed shell script with a local compositor and user-manager doubles.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-appd
tmp=$(mktemp -d /tmp/aurora-startup.XXXXXX)
pid=
cleanup() {
    if [[ -n "$pid" ]]; then
        kill -TERM "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    fi
    rm -rf -- "$tmp"
}
trap cleanup EXIT

# Keep all service calls, paths and the session lock private, including on a
# developer desktop with an active systemd user manager.
export HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/config" XDG_RUNTIME_DIR="$tmp/run/user/61234"
export XDG_SEAT=seat0 WAYLAND_DISPLAY=wayland-test TRACE="$tmp/trace"
export XDG_CONFIG_DIRS="$tmp/system-config" XDG_DATA_HOME="$tmp/data"
export XDG_DATA_DIRS="$tmp/custom:/usr/local/share"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/aurora" "$XDG_RUNTIME_DIR" "$tmp/bin"
ln -s "$CARGO_TARGET_DIR/debug/aurora-appd" "$tmp/bin/aurora-appd"
touch "$XDG_CONFIG_HOME/aurora/firstrun.json"
sed -e "s|^PATH=.*|PATH=$tmp/bin:/usr/bin:/bin|" \
    -e "s|/run/user/|$tmp/run/user/|g" \
    -e "s|/usr/bin/aurora-comp|$tmp/bin/aurora-comp|" \
    resources/aurora-session.sh >"$tmp/session"
grep -Fqx "PATH=$tmp/bin:/usr/bin:/bin" "$tmp/session"
grep -Fq "exec $tmp/bin/aurora-comp " "$tmp/session"
grep -Fq "RUNTIME_DIR=\"$tmp/run/user/" "$tmp/session"
cat >"$tmp/bin/mock" <<'MOCK'
#!/bin/bash
case "${0##*/}" in
    id) echo 61234 ;;
    loginctl) echo greetd ;;
    systemd-detect-virt)
        [[ -n ${TEST_VM:-} ]] || exit 1
        echo "$TEST_VM" ;;
    xdg-user-dirs-update|logger) exit 0 ;;
    dbus-update-activation-environment)
        [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || exit 1
        for key in XDG_CURRENT_DESKTOP XDG_CONFIG_HOME XDG_CONFIG_DIRS XDG_DATA_HOME XDG_DATA_DIRS; do
            [[ " $* " == *" $key "* && -n "${!key}" ]] || exit 1
        done
        [[ $XDG_CURRENT_DESKTOP == Aurora ]] || exit 1
        [[ $XDG_DATA_DIRS == "$XDG_DATA_HOME/flatpak/exports/share:/var/lib/flatpak/exports/share:${HOME%/*}/custom:/usr/local/share:/usr/share" ]] || exit 1
        echo import >>"$TRACE"
        [[ $SCENE != import-failure ]] ;;
    systemctl)
        echo "$*" >>"$TRACE"
        case "$*" in
            "--user start aurora-session.target")
                if [[ $SCENE == interrupted ]]; then kill -TERM "$PPID"; fi ;;
            "--user start xdg-desktop-portal.service"*) sleep 4 ;;
            "--user --no-block start aurora-autostart.service") touch "$TRACE.shell" ;;
        esac ;;
    aurora-lock)
        echo "lock $*" >>"$TRACE"
        [[ $SCENE != lock-failed ]] ;;
esac
MOCK
for cmd in id loginctl systemd-detect-virt xdg-user-dirs-update logger dbus-update-activation-environment systemctl aurora-lock; do
    ln -s mock "$tmp/bin/$cmd"
done
cat >"$tmp/bin/aurora-comp" <<'PY'
#!/usr/bin/python3
import os
import signal
import socket
import sys

def stop(*_):
    with open(os.environ["TRACE"], "a") as out:
        print("compositor stopped", file=out)
    sys.exit(0)

def crash(*_):
    sys.exit(7)

signal.signal(signal.SIGTERM, stop)
signal.signal(signal.SIGUSR1, crash)
with open(os.environ["TRACE"] + ".compositor-pid", "w") as out:
    print(os.getpid(), file=out)
if os.environ.get("SCENE") == "early-crash":
    sys.exit(9)
with socket.socket(socket.AF_UNIX) as listener:
    listener.bind(os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]))
    listener.listen()
    ready_fd = os.environ.get("AURORA_READY_FD")
    if ready_fd:
        fd = int(ready_fd)
        os.write(fd, b"READY=1\n")
        os.close(fd)
    signal.pause()
PY
chmod +x "$tmp/bin/mock" "$tmp/bin/aurora-comp"

# Exercise both launchers' mode selection without requiring a real greetd
# socket or a VT. The host owns the preferred size only on VirtualBox.
for TEST_VM in oracle kvm ""; do
    export TEST_VM
    expected=""
    if [[ "$TEST_VM" == kvm ]]; then expected="--drm-mode 1280x800"; fi
    sed -n '/^DRM_ARGS=/,/^fi$/p' resources/aurora-session.sh >"$tmp/mode.sh"
    echo 'echo "$DRM_ARGS"' >>"$tmp/mode.sh"
    [[ "$(PATH="$tmp/bin:$PATH" sh -u "$tmp/mode.sh")" == "$expected" ]]
    sed -n '/^drm_args=/,/^fi$/p' resources/aurora-greeter.sh >"$tmp/mode.sh"
    echo 'echo "${drm_args[*]}"' >>"$tmp/mode.sh"
    [[ "$(PATH="$tmp/bin:$PATH" bash -u "$tmp/mode.sh")" == "$expected" ]]
done
unset TEST_VM

# No XWayland marker is ever published. An unavailable optional backend must
# not consume its whole timeout before a Wayland client can start.
export SCENE=normal
sh "$tmp/session" --authenticated &
pid=$!
for _ in {1..100}; do
    [[ ! -e "$TRACE.shell" ]] || break
    sleep .02
done

[[ -f "$TRACE.shell" ]]
if sh "$tmp/session" --authenticated 2>"$tmp/duplicate"; then exit 1; fi
grep -q 'already running' "$tmp/duplicate"
kill -TERM "$pid"
wait "$pid" || [[ $? == 143 ]]
pid=
diff -u - "$TRACE" <<'EXPECTED'
import
--user start aurora-session.target
--user --no-block start xdg-desktop-portal.service xdg-document-portal.service
--user --no-block start aurora-autostart.service
--user --no-block stop aurora-session.target
compositor stopped
--user stop aurora-session.target
EXPECTED

# A7: legacy per-user template path (without --authenticated) must unlock
# through aurora-lock --boot first, then invoke the exact same unified user
# unit graph without any sleep polling.
rm -f "$TRACE" "$TRACE.shell" "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
export AURORA_RUNTIME_DIR="$tmp/aurora-runtime"
sh "$tmp/session" &
pid=$!
for _ in {1..100}; do
    [[ ! -e "$TRACE.shell" ]] || break
    sleep .02
done
[[ -f "$TRACE.shell" ]]
kill -TERM "$pid"
wait "$pid" || [[ $? == 143 ]]
pid=
diff -u - "$TRACE" <<'EXPECTED'
--user stop aurora-shell.service
lock --boot
import
--user start aurora-session.target
--user --no-block start xdg-desktop-portal.service xdg-document-portal.service
--user --no-block start aurora-autostart.service
--user --no-block stop aurora-session.target
compositor stopped
--user stop aurora-session.target
EXPECTED

# A7: an early compositor crash closes AURORA_READY_FD and must fail fast
# without starting any user session units or sleeping for a timeout.
rm -f "$TRACE" "$TRACE.shell" "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
SCENE=early-crash timeout 3 sh "$tmp/session" --authenticated 2>"$tmp/early-crash" && exit 1 || [[ $? == 1 ]]
[[ ! -e "$TRACE.shell" ]]
if grep -q 'start aurora-session.target' "$TRACE" 2>/dev/null; then exit 1; fi

# A7: failed boot lock on the legacy path keeps the desktop locked and never
# starts aurora-session.target.
rm -f "$TRACE" "$TRACE.shell" "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
SCENE=lock-failed timeout 3 sh "$tmp/session" 2>"$tmp/lock-failed" && exit 1 || [[ $? == 1 ]]
[[ ! -e "$TRACE.shell" ]]
if grep -q 'start aurora-session.target' "$TRACE" 2>/dev/null; then exit 1; fi
unset AURORA_RUNTIME_DIR

# A7: session startup scripts and units must not contain sleep polling loops.
for f in resources/aurora-session.sh resources/aurora-greeter.sh \
    resources/systemd/aurora-session@.service resources/systemd/user/aurora-*.service \
    resources/systemd/user/aurora-session.target; do
    if grep -Eq '(^|[[:space:];])sleep[[:space:]]' "$f"; then
        echo "Unexpected sleep polling in $f" >&2
        exit 1
    fi
done

for SCENE in interrupted import-failure; do
    rm -f "$TRACE" "$TRACE.shell" "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
    if timeout 5 sh "$tmp/session" --authenticated 2>"$tmp/$SCENE"; then
        exit 1
    else
        [[ $? == 1 ]]
    fi
    [[ ! -e "$TRACE.shell" ]]
    grep -qx 'compositor stopped' "$TRACE"
    if grep -q 'start xdg-desktop-portal' "$TRACE"; then exit 1; fi
done

# The wizard can still be busy when the Wayland backend exits. The session
# must terminate and reap it before another login can start for this UID.
cat >"$tmp/bin/aurora-firstrun" <<'PY'
#!/usr/bin/python3
import os
import signal
import sys

def stop(*_):
    with open(os.environ["TRACE"], "a") as out:
        print("wizard stopped", file=out)
    sys.exit(0)

signal.signal(signal.SIGTERM, stop)
with open(os.environ["TRACE"] + ".wizard-pid", "w") as out:
    print(os.getpid(), file=out)
signal.pause()
PY
chmod +x "$tmp/bin/aurora-firstrun"
rm -f "$XDG_CONFIG_HOME/aurora/firstrun.json"
export SCENE=normal
"$tmp/bin/aurora-appd" session-clean
for mode in compositor-failed session-stopped; do
    rm -f "$TRACE" "$TRACE.wizard-pid" "$TRACE.compositor-pid" "$TRACE.shell" "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
    timeout 10 sh "$tmp/session" --authenticated 2>"$tmp/$mode" &
    pid=$!
    wait_for_log "$TRACE.wizard-pid" '^[0-9]\+$'
    wizard=$(cat "$TRACE.wizard-pid")
    compositor=$(cat "$TRACE.compositor-pid")
    if [[ "$mode" == compositor-failed ]]; then
        kill -USR1 "$compositor"
        expected=7
    else
        # timeout's direct child is the session shell. Signal the shell so
        # only its cleanup code can stop the wizard and the compositor.
        session_shell="$(cat "/proc/$pid/task/$pid/children")"
        session_shell="${session_shell% }"
        kill -TERM "$session_shell"
        expected=143
    fi
    status=0
    wait "$pid" || status=$?
    pid=
    [[ "$status" == "$expected" ]]
    grep -qx 'wizard stopped' "$TRACE"
    if kill -0 "$wizard" 2>/dev/null; then
        echo "Wizard survived $mode" >&2
        exit 1
    fi
done

# The next login must still start Shell, but skip third-party autostart.
touch "$XDG_CONFIG_HOME/aurora/firstrun.json"
for reason in crashes console; do
    appd="$tmp/bin/aurora-appd"
    if [[ $reason == crashes ]]; then
        [[ $("$appd" session-begin) == 0 ]]
        [[ $("$appd" session-begin) == 0 ]]
    else
        "$appd" safe-mode
    fi
    rm -f "$TRACE" "$TRACE.shell" "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"
    sh "$tmp/session" --authenticated 2>"$tmp/$reason" &
    pid=$!
    wait_for_log "$TRACE" 'start aurora-session.target'
    grep -q 'Aurora safe mode' "$tmp/$reason"
    kill -TERM "$pid"
    wait "$pid" || [[ $? == 143 ]]
    pid=
    [[ ! -e "$TRACE.shell" ]]
    [[ $("$appd" session-begin) == 0 ]]
    "$appd" session-clean
done

if grep -Eq '^(Wants|Requires|After)=.*network-online.target' resources/systemd/aurora-updated.service; then
    echo "Local update status must remain available offline" >&2
    exit 1
fi
echo "Session startup passed: optional services, duplicate lock, shutdown, failed startup and wizard cleanup"
