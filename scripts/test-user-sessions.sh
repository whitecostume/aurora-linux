#!/usr/bin/env bash
# Exercise two concurrent headless desktops with distinct kernel UIDs.
set -Eeuo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
if [[ ${1:-} != --fixture ]]; then
    namespace=(--mount --propagation private --pid --fork --kill-child --mount-proc)
    if [[ $(id -u) != 0 ]] || ! unshare "${namespace[@]}" -- true; then
        echo "User session test requires root and permission to create private mount and PID namespaces." >&2
        exit 1
    fi
    cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-lock -p aurora-editor -p aurora-portal
    tmp=$(mktemp -d /tmp/aurora-user-sessions.XXXXXX)
    trap 'rm -rf -- "$tmp"' EXIT
    # NSS resolves these fixture accounts only within the private namespace.
    # No host account is created or used to run a client.
    cat >"$tmp/passwd" <<PASSWD
root:x:0:0:root:/root:/bin/bash
auroraqa:x:61001:61001:Aurora QA A:$tmp/auroraqa/home:/bin/bash
auroraqb:x:61002:61002:Aurora QA B:$tmp/auroraqb/home:/bin/bash
PASSWD
    chmod 0711 "$tmp"
    stage_scene_binaries "$tmp/bin" aurora-comp aurora-shell aurora-lock aurora-editor aurora-portal
    unshare "${namespace[@]}" -- bash -ec '
        mount --bind "$1/passwd" /etc/passwd
        exec bash "$2" --fixture "$1"
    ' bash "$tmp" "$0"
    exit
fi

tmp="${2:?missing fixture directory}"
bin="$tmp/bin"
a=auroraqa
b=auroraqb
[[ $$ == 1 && $(id -u "$a") == 61001 && $(id -u "$b") == 61002 ]]
umask 077
display=wayland-qa
service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/test/isolation"
pids=()
cleanup() {
    local status=$?
    if (( status != 0 )); then
        tail -n 30 "$tmp"/auroraq*/*.log >&2 || true
    fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
}
trap cleanup EXIT
trap 'echo "User session test failed at line $LINENO." >&2' ERR

user_command() {
    local user=$1
    shift
    local dir="$tmp/$user" uid
    uid=$(id -u "$user")
    command=(setpriv --reuid="$uid" --regid="$uid" --clear-groups -- env -i \
        PATH=/usr/bin:/bin LANG=C.UTF-8 HOME="$dir/home" USER="$user" LOGNAME="$user" \
        XDG_CONFIG_HOME="$dir/home/.config" XDG_DATA_HOME="$dir/home/.local/share" \
        XDG_STATE_HOME="$dir/home/.local/state" XDG_RUNTIME_DIR="$dir/run" WAYLAND_DISPLAY="$display" \
        DBUS_SESSION_BUS_ADDRESS="unix:path=$dir/run/bus" \
        DBUS_SYSTEM_BUS_ADDRESS="unix:path=$tmp/no-system-bus" \
        AURORA_SESSION_FILE="$dir/home/session.json" AURORA_ASSET_DIR="$PWD/resources/assets" \
        AURORA_LOCK_DEV_PASSWORD=qaonly AURORA_PORTAL_AUTO_APPROVE=1 AURORA_DOCPORTAL=0 \
        LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe NO_COLOR=1 RUST_LOG=aurora_comp=info,smithay=error \
        "$@")
}

as_user() {
    local -a command
    user_command "$@"
    "${command[@]}"
}

spawn() {
    local -a command
    user_command "$@"
    "${command[@]}" &
    pids+=("$!")
}

comp_query() {
    as_user "$1" python3 - "$tmp/$1/run/aurora-control.sock" "$2" <<'PY'
import json
import socket
import sys

with socket.socket(socket.AF_UNIX) as conn:
    conn.settimeout(5)
    conn.connect(sys.argv[1])
    conn.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(conn.makefile().readline())["ok"]
    conn.sendall(json.dumps({"kind": sys.argv[2]}).encode() + b"\n")
    reply = json.loads(conn.makefile().readline())
    assert reply["ok"], reply
    print(reply["data"])
PY
}

settings() { printf '%s/home/.config/aurora/settings.json\n' "$tmp/$1"; }
history() { printf '%s/home/.local/state/aurora/%s.json\n' "$tmp/$1" "$2"; }
prefs() {
    local theme=$1 accent=$2
    printf '{"dark":%s,"accent":%s,"clipboard_history":true,"reduce_motion":true,"text_size":100,"language":"en"}\n' \
        "$theme" "$accent"
}

start_desktop() {
    local user=$1 dir="$tmp/$1" theme=$2 accent=$3
    shift 3
    local uid
    uid=$(id -u "$user")
    install -d -m 0755 "$dir"
    install -d -m 0700 -o "$uid" -g "$uid" "$dir/run" "$dir/home"
    as_user "$user" mkdir -p "$dir/home/.config/aurora"
    prefs "$theme" "$accent" | as_user "$user" tee "$(settings "$user")" >/dev/null
    [[ $(stat -c '%a:%u' "$dir/home") == "700:$uid" ]]
    [[ $(stat -c '%a:%u' "$dir/run") == "700:$uid" ]]

    spawn "$user" dbus-daemon --session --nofork --address="unix:path=$dir/run/bus" >"$dir/bus.log" 2>&1
    wait_for_socket "$dir/run/bus"
    spawn "$user" "$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
        --socket "$display" "$@" >"$dir/comp.log" 2>&1
    wait_for_socket "$dir/run/$display"
    spawn "$user" "$bin/aurora-shell" >"$dir/shell.log" 2>&1
    wait_for_log "$dir/shell.log" 'clipboard capture enabled=true' 200
    spawn "$user" "$bin/aurora-portal" >"$dir/portal.log" 2>&1
    wait_for_log "$dir/portal.log" 'aurora-portal ready' 200
}

portal() {
    local user=$1 method=$2
    shift 2
    as_user "$user" gdbus call --session --timeout 5 --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.$method" -- "$@"
}

key_state() { portal "$1" RemoteDesktop.NotifyKeyboardKeycode "$session" '{}' "$2" "$3" >/dev/null; }
press() { key_state "$1" "$2" 1; key_state "$1" "$2" 0; }
bus_id() {
    as_user "$1" gdbus call --session --timeout 5 --dest org.freedesktop.DBus \
        --object-path /org/freedesktop/DBus --method org.freedesktop.DBus.GetId
}

# The development lock input advances by frame number. A frame limit keeps
# the clock moving during the otherwise idle portions of the locked scene.
start_desktop "$a" true 0 --test-place 130,150 --output 800x600+1440+0 \
    --test-lock-password qaonly --exit-after-frames 6000
[[ $(portal "$a" RemoteDesktop.CreateSession "$object/request/test/create" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(portal "$a" RemoteDesktop.SelectDevices "$object/request/test/select" "$session" org.aurora.TestClient "{'types': <uint32 1>}") == *'uint32 0'* ]]
[[ $(portal "$a" RemoteDesktop.Start "$object/request/test/start" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]

notes="$tmp/$a/home/private-notes.txt"
as_user "$a" bash -c 'printf "original\n" >"$1"' bash "$notes"
spawn "$a" "$bin/aurora-editor" "$notes" >"$tmp/$a/editor.log" 2>&1
editor=${pids[-1]}
wait_for_log "$tmp/$a/comp.log" 'mapped window' 200
wait_for_log "$tmp/$a/shell.log" 'snapshot windows=1' 200
press "$a" 30 # A types into the editor without saving.
[[ $(cat "$notes") == original ]]
comp_query "$a" snapshot >"$tmp/a-windows.json"
comp_query "$a" display.list >"$tmp/a-outputs.json"

start_desktop "$b" false 2
[[ $(bus_id "$a") != "$(bus_id "$b")" ]]
comp_query "$b" snapshot >"$tmp/b-windows.json"
comp_query "$b" display.list >"$tmp/b-outputs.json"
python3 - "$tmp" <<'PY'
import json
import sys
from pathlib import Path

directory = Path(sys.argv[1])

def read(name):
    return json.loads((directory / f"{name}.json").read_text())

a, b = read("a-windows"), read("b-windows")
window, = a["windows"]
assert "private-notes.txt" in window["title"], window
assert window["id"] == a["active"], a
assert b["windows"] == [] and b["active"] is None, b
assert len(read("a-outputs")) == 2 and len(read("b-outputs")) == 1
PY

for user in "$a" "$b"; do
    spawn "$user" timeout 60 "$bin/aurora-shell" --probe-data-control-hold --seconds 55 \
        --text "clipboard-$user" >"$tmp/$user/clipboard.log" 2>&1
    wait_for_log "$(history "$user" clipboard)" "clipboard-$user" 120
    [[ $(as_user "$user" timeout 8 "$bin/aurora-shell" --probe-data-control-read) == "data-control read bytes=clipboard-$user" ]]
    portal "$user" Notification.AddNotification test org.aurora.TestClient '' \
        "notification-$user" 'Private session notification' '[]' '{}' >/dev/null
    wait_for_log "$(history "$user" notifications)" "notification-$user" 120
done

for user in "$a" "$b"; do
    other=$a
    [[ $user != "$a" ]] || other=$b
    for store in clipboard notifications; do
        ! grep -q "$other" "$(history "$user" "$store")" || exit 1
    done
    # Check positive and negative kernel access with known paths, including
    # the same-name Wayland socket on each side and the private D-Bus socket.
    as_user "$user" python3 - "$tmp/$user" "$tmp/$other" "$display" <<'PY'
import socket
import sys
from pathlib import Path

own, other = map(Path, sys.argv[1:3])
for name in (sys.argv[3], "aurora-control.sock", "aurora-shell.sock", "aurora-notify.sock", "bus"):
    for root in (own, other):
        with socket.socket(socket.AF_UNIX) as conn:
            try:
                conn.connect(str(root / "run" / name))
            except PermissionError:
                assert root == other, (root, name)
            else:
                assert root == own, (root, name)

for name in (".config/aurora/settings.json", ".local/state/aurora/clipboard.json",
             ".local/state/aurora/notifications.json"):
    assert (own / "home" / name).is_file(), name
    try:
        (other / "home" / name).read_bytes()
    except PermissionError:
        pass
    else:
        raise AssertionError(name)
PY
done
as_user "$b" python3 - "$notes" <<'PY'
import sys
from pathlib import Path

try:
    Path(sys.argv[1]).read_bytes()
except PermissionError:
    pass
else:
    raise AssertionError("B can read A's document")
PY

prefs false 2 >"$tmp/b-settings.expected"
cmp "$tmp/b-settings.expected" "$(settings "$b")"
prefs false 3 | as_user "$a" tee "$(settings "$a").next" >/dev/null
as_user "$a" mv "$(settings "$a").next" "$(settings "$a")"
wait_for_log "$tmp/$a/comp.log" 'appearance settings changed.*accent=3' 100
cmp "$tmp/b-settings.expected" "$(settings "$b")"
! grep -q 'appearance settings changed' "$tmp/$b/comp.log" || exit 1

# The real lock client requests a lock. The headless compositor types the
# development password only after the lock surface maps and is confirmed.
spawn "$a" "$bin/aurora-lock" >"$tmp/$a/lock.log" 2>&1
wait_for_log "$tmp/$a/comp.log" 'session lock confirmed' 150
wait_for_log "$tmp/$a/comp.log" 'session unlocked' 150
! grep -q 'session lock confirmed' "$tmp/$b/comp.log" || exit 1
cmp "$tmp/a-windows.json" <(comp_query "$a" snapshot)
cmp "$tmp/a-outputs.json" <(comp_query "$a" display.list)
cmp "$tmp/b-windows.json" <(comp_query "$b" snapshot)
cmp "$tmp/b-outputs.json" <(comp_query "$b" display.list)

kill -0 "$editor"
[[ $(cat "$notes") == original ]]
key_state "$a" 29 1
press "$a" 31 # Ctrl+S proves the original, unsaved buffer survived.
key_state "$a" 29 0
wait_for_log "$notes" '^aoriginal$'
echo "Two user sessions passed: private homes, sockets, buses, windows, clipboard, notifications, settings and unsaved document after unlock."
