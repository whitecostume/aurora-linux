#!/usr/bin/env bash
# Drive the installed shell script with a local compositor and user-manager doubles.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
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
mkdir -p "$HOME" "$XDG_CONFIG_HOME/aurora" "$XDG_RUNTIME_DIR" "$tmp/bin"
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
    systemd-detect-virt) exit 1 ;;
    xdg-user-dirs-update|logger) exit 0 ;;
    dbus-update-activation-environment)
        [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || exit 1
        echo import >>"$TRACE"
        [[ $SCENE != import-failure ]] ;;
    systemctl)
        echo "$*" >>"$TRACE"
        case "$*" in
            "--user start aurora-session.target")
                if [[ $SCENE == interrupted ]]; then kill -TERM "$PPID"; fi ;;
            "--user start xdg-desktop-portal.service"*) sleep 4 ;;
            "--user start aurora-shell.service") touch "$TRACE.shell" ;;
        esac ;;
esac
MOCK
for cmd in id loginctl systemd-detect-virt xdg-user-dirs-update logger dbus-update-activation-environment systemctl; do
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

signal.signal(signal.SIGTERM, stop)
with socket.socket(socket.AF_UNIX) as listener:
    listener.bind(os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]))
    listener.listen()
    signal.pause()
PY
chmod +x "$tmp/bin/mock" "$tmp/bin/aurora-comp"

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
--user start aurora-shell.service
--user --no-block stop aurora-session.target
compositor stopped
--user stop aurora-session.target
EXPECTED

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
if grep -Eq '^(Wants|Requires|After)=.*network-online.target' resources/systemd/aurora-updated.service; then
    echo "Local update status must remain available offline" >&2
    exit 1
fi
echo "Session startup passed: optional services, duplicate lock, shutdown and failed startup"
