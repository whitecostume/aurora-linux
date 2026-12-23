#!/usr/bin/env bash
# Drive the real Settings client with Wayland and a private account service.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ ${1:-} != --inside ]]; then
    exec env -u XDG_RUNTIME_DIR dbus-run-session -- bash "$0" --inside
fi
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-settings
tmp=$(mktemp -d /tmp/aurora-account-ui.XXXXXX)
bin="$tmp/bin"
stage_scene_binaries "$bin" aurora-comp aurora-portal aurora-settings
out="$PWD/out/settings-accounts"
export XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export AURORA_LAYOUT_DUMP=1 AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_ASSET_DIR="$PWD/resources/assets"
export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
export RUST_LOG=aurora_comp=info,smithay=error
export AURORA_SESSION_FILE="$tmp/session.json"
export WAYLAND_DISPLAY=wayland-accounts
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$out"
settings="$XDG_CONFIG_HOME/aurora/settings.json"
app_log="$tmp/settings.log"
comp_log="$tmp/comp.log"
portal_log="$tmp/portal.log"
mock_log="$tmp/mock.log"
pids=()
scene_pids=()
cleanup() {
    local status=$?
    if ((status != 0)); then
        tail -n 40 -- "$app_log" "$comp_log" "$portal_log" "$mock_log" >&2 || true
    fi
    stop_scene
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT

stop_scene() {
    for pid in "${scene_pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${scene_pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    scene_pids=()
}

configure() {
    local dark="$1" accent="$2" motion="$3" transparency="$4" size="$5"
    printf '{"language":"zh-CN","dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s,"text_size":%s}\n' \
        "$dark" "$accent" "$motion" "$transparency" "$size" >"$settings.stage"
    mv "$settings.stage" "$settings"
}
configure true 2 false false 100

/usr/bin/python3 -u - <<'PY' >"$mock_log" 2>&1 &
import fcntl
import json
import os
import time
import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

IFACE = "org.aurora.Accounts1"
PATH = "/org/aurora/Accounts1"
state = dict(caller=1000, legacy=True, pending=False, session_labels={"12": "seat0 · tty2"}, users=[
    dict(uid=1000, name="lin", display="林岚", avatar=3, admin=True, disabled=False, sessions=["11"]),
    dict(uid=1001, name="chen", display="陈澄", avatar=1, admin=False, disabled=False, sessions=["12"]),
    dict(uid=1002, name="zhou", display="周青", avatar=0, admin=False, disabled=True, sessions=[]),
])
deny_delete = True

class Accounts(dbus.service.Object):
    @dbus.service.method(IFACE, out_signature="s")
    def ListAccounts(self):
        return json.dumps(state, ensure_ascii=False)

    @dbus.service.method(IFACE, in_signature="sh", out_signature="s")
    def ChangeAccount(self, request, descriptor):
        global deny_delete
        raw = json.loads(request)
        fd = descriptor.take()
        try:
            assert fcntl.fcntl(fd, fcntl.F_GET_SEALS) == 15
            password = os.pread(fd, 513, 0)
        finally:
            os.close(fd)
        if isinstance(raw, str):
            assert raw == "Migrate" and not password
            state.update(legacy=False, pending=True)
            print(raw)
            return "ok"
        (operation, data), = raw.items()
        user = next((item for item in state["users"] if item["uid"] == data.get("uid")), None)
        if user is not None:
            assert user["name"] == data["name"]
        assert password == (b"testpass" if operation in ("Create", "Password") else b"")
        match operation:
            case "Create":
                assert data["name"] == "maya" and not data["admin"]
                state["users"].append(dict(uid=1003, name=data["name"], display=data["display"],
                                          avatar=0, admin=False, disabled=False, sessions=[]))
            case "Profile":
                assert user["uid"] == 1001 and data["avatar"] == 4 and data["display"] == "Chen"
                user.update(display=data["display"], avatar=data["avatar"])
            case "EndSession":
                assert user["uid"] == 1001 and data["session"] == "12"
                user["sessions"].remove(data["session"])
            case "Admin":
                assert user["uid"] == 1001 and data["admin"]
                user.update(admin=True)
            case "Disable":
                assert user["uid"] == 1001
                user.update(disabled=data["disabled"])
                operation = "Disable" if data["disabled"] else "Enable"
            case "Delete":
                assert user["uid"] == 1001
                if deny_delete:
                    deny_delete = False
                    time.sleep(0.6)
                    print("Delete denied")
                    return "denied"
                state["users"].remove(user)
            case "Password":
                assert user["uid"] == 1001
            case _:
                raise ValueError(operation)
        print(operation)
        return "ok"

DBusGMainLoop(set_as_default=True)
bus_name = dbus.service.BusName(IFACE, bus=dbus.SystemBus())
service = Accounts(bus_name, PATH)
print("ready")
GLib.MainLoop().run()
PY
pids+=("$!")
wait_for_log "$mock_log" '^ready$'

start_scene() {
    "$bin/aurora-comp" --backend headless --no-xwayland --size "$1" \
        --socket "$WAYLAND_DISPLAY" --test-place 95,43 >"$comp_log" 2>&1 &
    scene_pids+=("$!")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-settings" --accounts >"$app_log" 2>&1 &
    scene_pids+=("$!")
    "$bin/aurora-portal" >"$portal_log" 2>&1 &
    scene_pids+=("$!")
    wait_for_log "$portal_log" 'aurora-portal ready'
    wait_for_log "$comp_log" 'mapped window'
}

start_scene 1440x900
wait_for_log "$app_log" 'settings-accounts page=List rows=3 row_height=48 input_height=34 fields=0 busy=false'
wait_for_log "$app_log" 'settings-reflow page=Accounts width=1118 height=684 nav=240 scale=1 '
wait_for_log "$app_log" 'cards=\[(28, 96, 822, 209),'

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/settings/accounts"
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
[[ $(call CreateSession "$object/request/settings/one" "$session" org.aurora.TestClient '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/settings/two" "$session" org.aurora.TestClient "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/settings/three" "$session" org.aurora.TestClient '' '{}') == *'uint32 0'* ]]

key() {
    call NotifyKeyboardKeycode "$session" '{}' "$1" 1 >/dev/null
    call NotifyKeyboardKeycode "$session" '{}' "$1" 0 >/dev/null
}

click_control() {
    local attempt box x y w h scroll
    for ((attempt=0; attempt<30; attempt++)); do
        box=$(awk -v key="$1" '
            /^settings-accounts page=/ { current="" }
            index($0,"settings-account-control " key " ") == 1 {
                current=$(NF-3) " " $(NF-2) " " $(NF-1) " " $NF
            }
            /^settings-reflow page=Accounts/ {
                last=""
                if (current != "") {
                    for (i=1; i<=NF; i++) if ($i ~ /^scroll=/) {
                        split($i, offset, "=")
                        last=current " " offset[2]
                    }
                }
            }
            END { print last }
        ' "$app_log")
        [[ -n $box ]] && break
        sleep .1
    done
    [[ -n $box ]] || { printf 'Missing Settings control %s\n' "$1" >&2; return 1; }
    read -r x y w h scroll <<<"$box"
    # Card controls are logged relative to the 240 px sidebar and the content
    # scroll position. The compositor places the 1120x720 window at (95, 43).
    call NotifyPointerMotion "$session" '{}' -10000.0 -10000.0 >/dev/null
    call NotifyPointerMotion "$session" '{}' \
        "$((95 + 1 + 240 + x + w / 2)).0" \
        "$((43 + 35 + y + h / 2 - scroll)).0" >/dev/null
    call NotifyPointerButton "$session" '{}' 272 1 >/dev/null
    call NotifyPointerButton "$session" '{}' 272 0 >/dev/null
    sleep .45
}

expect_current() {
    local attempt
    for ((attempt=0; attempt<40; attempt++)); do
        if grep '^settings-accounts' "$app_log" | tail -1 | grep -qF -- "$1"; then
            return
        fi
        sleep .1
    done
    printf 'Settings did not enter %s\n' "$1" >&2
    return 1
}

capture() {
    local name="$1"
    # Layout is logged before the frame reaches the compositor. Wait across
    # the settings reload and frame dispatch before sampling the new state.
    sleep .35
    rm -f -- "$out/$name.png"
    /usr/bin/python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$out/$name.png" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as conn:
    conn.settimeout(20)
    conn.connect(sys.argv[1])
    conn.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(conn.makefile().readline())["ok"]
    conn.sendall(json.dumps(dict(kind="screenshot", path=sys.argv[2])).encode() + b"\n")
    reply = json.loads(conn.makefile().readline())
    assert reply["ok"], reply
PY
    wait_for_log "$comp_log" "portal screenshot written .*$name.png"
    test -s "$out/$name.png"
}

expect() {
    wait_for_log "$app_log" "$1"
}

operation() {
    click_control Submit
    wait_for_log "$mock_log" "^$1$" || { printf 'Account service did not receive %s\n' "$1" >&2; return 1; }
    sleep .3
}

capture list-dark
for presentation in 'false 2 false false list-light' 'true 0 false false list-blue' \
    'true 1 false false list-violet' 'true 3 false false list-amber' \
    'true 2 true false list-reduced-motion' 'true 2 false true list-opaque'; do
    read -r dark accent motion opaque label <<<"$presentation"
    configure "$dark" "$accent" "$motion" "$opaque" 100
    sleep .3
    capture "$label"
done
configure true 2 false false 100
sleep .3

click_control 'Form(Create)'
expect 'settings-accounts page=Form(Create).*input_height=34 fields=4'
capture create
click_control 'Field(Name)'
for code in 50 30 21 30; do key "$code"; done # maya
click_control 'Field(Password)'
for code in 20 18 31 20 25 30 31 31; do key "$code"; done # testpass
click_control Submit
expect 'error=Some("mismatch")'
capture invalid
click_control 'Field(Password)'
for code in 20 18 31 20 25 30 31 31; do key "$code"; done
click_control 'Field(Confirm)'
for code in 20 18 31 20 25 30 31 31; do key "$code"; done
operation Create
expect 'settings-accounts page=List rows=4'

click_control 'User(1000)'
expect_current 'page=Detail rows=4'
capture own-account
awk '/^settings-accounts page=/ {unsafe=0} /settings-account-control Form\(Delete\)/ {unsafe=1} END {exit unsafe}' "$app_log"
click_control Back
click_control 'User(1001)'
expect_current 'page=Detail'
capture other-account
click_control 'Form(Profile)'
expect_current 'page=Form(Profile)'
capture profile
click_control 'Field(Display)'
call NotifyKeyboardKeycode "$session" '{}' 29 1 >/dev/null
key 30 # Ctrl+A
call NotifyKeyboardKeycode "$session" '{}' 29 0 >/dev/null
call NotifyKeyboardKeycode "$session" '{}' 42 1 >/dev/null
key 46 # C
call NotifyKeyboardKeycode "$session" '{}' 42 0 >/dev/null
for code in 35 18 49; do key "$code"; done # hen
click_control 'Avatar(4)'
operation Profile
click_control 'Form(Password)'
expect_current 'page=Form(Password)'
capture password
click_control 'Field(Password)'
for code in 20 18 31 20 25 30 31 31; do key "$code"; done
click_control 'Field(Confirm)'
for code in 20 18 31 20 25 30 31 31; do key "$code"; done
operation Password
click_control Sessions
expect_current 'page=Sessions'
capture sessions
click_control 'End("12")'
expect_current 'page=Form(Terminate)'
capture terminate
operation EndSession
click_control Back
click_control 'Form(Role)'
expect_current 'page=Form(Role)'
capture role
click_control ChooseRole
click_control 'Admin(true)'
for ((attempt=0; attempt<50; attempt++)); do
    if awk '/^settings-accounts page=/ {open=0} /settings-account-control Admin\(true\)/ {open=1} END {exit open}' "$app_log"; then
        break
    fi
    sleep .1
done
((attempt < 50))
operation Admin
click_control 'Form(Disable)'
expect_current 'page=Form(Disable)'
capture disable
operation Disable
click_control 'Form(Disable)'
expect_current 'page=Form(Disable)'
capture enable
operation Enable
click_control 'Form(Delete)'
expect_current 'page=Form(Delete)'
capture delete
click_control Submit
expect 'page=Form(Delete).*busy=true'
wait_for_log "$mock_log" '^Delete denied$'
expect_current 'error=Some("denied")'
capture operation-error
operation Delete
click_control 'Form(Migrate)'
expect_current 'page=Form(Migrate)'
capture migrate
operation Migrate
expect_current 'page=List'
capture migration-pending

configure true 2 true true 150
expect 'settings-reflow page=Accounts .*scale=1.5'
expect_current 'page=List rows=3 row_height=72 input_height=51'
capture enlarged
if cmp -s "$out/enlarged.png" "$out/migration-pending.png"; then
    echo "Text-size change was not visible in the captured frame" >&2
    exit 1
fi
stop_scene
export WAYLAND_DISPLAY=wayland-accounts-compact
export AURORA_SESSION_FILE="$tmp/compact-session.json"
start_scene 800x600
expect 'settings-reflow page=Accounts width=698 height=520 nav=176 scale=1.5'
expect 'settings-accounts page=List rows=3 row_height=72 input_height=51'
capture compact-800x600
echo "Settings account scenes passed ($out)"
