#!/usr/bin/env bash
# Round 8 (B20) end-to-end test: dynamic workspaces (1..=9), naming, deletion
# window migration & focus rules, persistence across restart, ribbon context
# menu + inline rename popover, and multi-output focus / launcher routing.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-portal -p aurora-test-client

tmp=$(mktemp -d /tmp/aurora-workspaces-b20.XXXXXX)
out="$PWD/out/workspaces-b20"
mkdir -p "$out"
export XDG_RUNTIME_DIR="$tmp/run"
export XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data"
export XDG_STATE_HOME="$tmp/state"
export AURORA_SESSION_FILE="$tmp/session.json"
export WAYLAND_DISPLAY="aurora-b20-$$"
export AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_ASSET_DIR="$PWD/resources/assets"
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME/aurora"
printf '{"dark":true,"accent":2,"reduce_motion":true,"reduce_transparency":false}\n' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"
# Pre-seed ClientB and ClientC with saved geometry on output 0, workspace 0:
# switching to another workspace (or output) and launching them must open them
# on the active workspace of the launch output rather than back on workspace 0.
printf '{"windows":[{"app_id":"org.aurora.B20B","workspace":0,"x":180,"y":160,"width":800,"height":520,"maximized":false},{"app_id":"org.aurora.B20C","workspace":0,"x":220,"y":180,"width":760,"height":480,"maximized":false}]}\n' \
    >"$AURORA_SESSION_FILE"

pids=()
cleanup() {
    local status=$?
    if ((status != 0)); then
        tail -n 40 -- "$tmp/"*.log >&2 || true
    fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
    return "$status"
}
trap 'echo "ERR at line $LINENO: $BASH_COMMAND" >&2' ERR
trap cleanup EXIT

bin="$tmp/bin"
stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-portal aurora-test-client

start_stack() {
    local tag="$1"
    export WAYLAND_DISPLAY="aurora-b20-$$-$tag"
    rm -f "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" "$XDG_RUNTIME_DIR/aurora-shell.sock" "$XDG_RUNTIME_DIR/aurora-control.sock"
    RUST_LOG=aurora_comp=info "$bin/aurora-comp" --backend headless --no-xwayland \
        --size 1440x900 --socket "$WAYLAND_DISPLAY" >"$tmp/comp-$tag.log" 2>&1 &
    COMP_PID=$!
    pids+=("$COMP_PID")
    wait_for_socket "$WAYLAND_DISPLAY"
    "$bin/aurora-shell" >"$tmp/shell-$tag.log" 2>&1 &
    SHELL_PID=$!
    pids+=("$SHELL_PID")
    wait_for_log "$tmp/comp-$tag.log" "shell connected"
}

start_stack "run1"
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
pids+=("$!")

service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/scene/b20"
app=org.aurora.TestClient
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
for _ in {1..100}; do
    gdbus introspect --session --dest "$service" --object-path "$object" >/dev/null 2>&1 && break
    sleep .03
done
[[ $(call CreateSession "$object/request/b20/1" "$session" "$app" '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/b20/2" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/b20/3" "$session" "$app" '' '{}') == *'uint32 0'* ]]

px=0 py=0
move() {
    call NotifyPointerMotion "$session" '{}' "$(($1-px)).0" "$(($2-py)).0" >/dev/null
    px=$1 py=$2
}
button() { call NotifyPointerButton "$session" '{}' "${2:-272}" "$1" >/dev/null; }
click() { move "$1" "$2"; button 1 "${3:-272}"; button 0 "${3:-272}"; }
key() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
tap() { key "$1" 1; key "$1" 0; }
super_key() { key 125 1; tap "$1"; key 125 0; }

control() {
    local payload="${2:-}"
    [[ -z "$payload" ]] && payload='{}'
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$1" "$payload" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as conn:
    conn.settimeout(8)
    conn.connect(sys.argv[1])
    conn.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(conn.makefile().readline())["ok"]
    req = dict(json.loads(sys.argv[3]), kind=sys.argv[2])
    conn.sendall(json.dumps(req).encode() + b"\n")
    reply = json.loads(conn.makefile().readline())
    assert reply["ok"], reply
    print(reply.get("data", ""))
PY
}

snapshot() { control snapshot '{}'; }
capture() { control screenshot "{\"path\":\"$out/$1.png\"}" >/dev/null; }

wait_snapshot() {
    local expr="$1"
    for _ in {1..50}; do
        local s
        s="$(snapshot)"
        if python3 -c "import json,sys; d=json.loads(sys.argv[1]); assert ($expr), d" "$s" 2>/dev/null; then
            echo "$s"
            return 0
        fi
        sleep 0.05
    done
    local final
    final="$(snapshot)"
    echo "Assertion failed ($expr); snapshot: $final" >&2
    return 1
}

# Launch two clients: ClientA on workspace 0, then switch to workspace 1 and launch ClientB.
"$bin/aurora-test-client" --app-id org.aurora.B20A --color 3B82F6 >"$tmp/client-a.log" 2>&1 &
pids+=("$!")
wait_snapshot 'len(d["windows"]) == 1 and d["workspace_count"] == 4' >/dev/null

# Move pointer onto primary output so workspace_input_output() is deterministic.
move 400 400
# Super+2 switches to workspace 1 (evdev 3 = key '2').
super_key 3
wait_snapshot 'd["output_workspaces"][0] == 1' >/dev/null

"$bin/aurora-test-client" --app-id org.aurora.B20B --color 22C58A >"$tmp/client-b.log" 2>&1 &
pids+=("$!")
wait_snapshot 'len(d["windows"]) == 2 and any(w["app_id"]=="org.aurora.B20B" and w["workspace"]==1 and w["output"]==0 and d["active"]==w["id"] for w in d["windows"])' >/dev/null

# --- 1. Overview B20: add workspace (4 -> 5), inline F2 rename, delete non-empty ---
# Open overview with Super+Tab (evdev 15).
super_key 15
wait_for_log "$tmp/comp-run1.log" "opening overview"

# Add workspace via '+' key (evdev 13 = KEY_EQUAL -> XKB 21).
tap 13
wait_snapshot 'd["workspace_count"] == 5' >/dev/null
capture overview-5

# Navigate to column 1 (currently focused is new column 4; press Left x3: 4->3->2->1).
tap 105; tap 105; tap 105
# Press F2 (evdev 60 -> XKB 68) to start inline rename of workspace 1, type "dev", press Enter (evdev 28).
tap 60
tap 32; tap 18; tap 47 # d e v
tap 28
wait_snapshot 'd["workspace_names"][1] == "dev"' >/dev/null
capture overview-renamed

# Delete non-empty workspace 1 ("dev", containing ClientB) via Delete (evdev 111 -> XKB 119).
tap 111
# Verify: count=4, ClientB migrated to workspace 0 (max(1-1,0)), output 0 switched to 0 & active window restored!
wait_snapshot 'd["workspace_count"] == 4 and all(w["workspace"] == 0 for w in d["windows"]) and d["output_workspaces"][0] == 0 and d["active"] is not None' >/dev/null
capture overview-after-delete

# Delete down to min=1 and verify an extra Delete cannot drop below 1.
tap 111; tap 111; tap 111; tap 111
wait_snapshot 'd["workspace_count"] == 1' >/dev/null

# Add up to max=9 and verify a 10th '+' caps at 9.
for _ in {1..10}; do tap 13; done
wait_snapshot 'd["workspace_count"] == 9' >/dev/null
capture overview-max-9

# Close overview with Esc (evdev 1) and verify focus restored to an active window.
tap 1
wait_snapshot 'd["active"] is not None' >/dev/null

# --- 2. Top ribbon right-click context menu & inline rename popover ---
# Trim back to 4 workspaces via overview for ribbon menu test.
super_key 15
for _ in {1..5}; do tap 111; done
tap 1
wait_snapshot 'd["workspace_count"] == 4' >/dev/null

# Right-click workspace chip 1 at (25, 16) in the top ribbon (evdev 273 = BTN_RIGHT).
click 25 16 273
sleep 0.15
capture ribbon-ws-menu
# Press Down/Enter to select first menu item ("Rename workspace…") -> opens inline rename popover.
tap 28
sleep 0.15
# Type "work" (w=17, o=24, r=19, k=37) and press Enter.
tap 17; tap 24; tap 19; tap 37
tap 28
wait_snapshot 'd["workspace_names"][0] == "work"' >/dev/null
capture ribbon-named

# Verify workspaces.json was persisted with exact count=4 and name[0]="work".
python3 - "$XDG_DATA_HOME/aurora/workspaces.json" <<'PY'
import json, sys
data = json.load(open(sys.argv[1]))
assert len(data["names"]) == 4 and data["names"][0] == "work", data
PY

# --- 3. Multi-output: secondary launcher routing, shared workspace delete, detach focus ---
control display.attach '{"spec":"1440x900+1440+0@1"}' >/dev/null
wait_for_log "$tmp/shell-run1.log" "dock created for output 1"

# Move pointer to secondary output and switch it to workspace 2 (Super+3 -> evdev 4).
move 2000 400
super_key 4
wait_snapshot 'd["output_workspaces"] == [0, 2]' >/dev/null

# Launch ClientC (previously saved on output 0 / workspace 0) while pointer is
# on output 1 / workspace 2: it must map on output 1 / workspace 2 and take focus.
"$bin/aurora-test-client" --app-id org.aurora.B20C --color F59E0B >"$tmp/client-c.log" 2>&1 &
pids+=("$!")
wait_snapshot 'any(w["app_id"]=="org.aurora.B20C" and w["output"]==1 and w["workspace"]==2 and d["active"]==w["id"] for w in d["windows"])' >/dev/null

# Press Super+Space (evdev 57) on secondary output -> launcher opens on output 1, Esc closes and restores focus.
super_key 57
wait_for_log "$tmp/shell-run1.log" "launcher open"
tap 1
wait_for_log "$tmp/shell-run1.log" "launcher closed"
wait_snapshot 'd["active"] is not None' >/dev/null

# Open overview on secondary output (pointer is at x=2000) and delete workspace 2 (where output 1 is):
# output 1 must move cleanly to workspace 1 while output 0 stays on workspace 0!
super_key 15
tap 111
tap 1
wait_snapshot 'd["workspace_count"] == 3 and d["output_workspaces"] == [0, 1]' >/dev/null

# Detach secondary output -> primary stays alive with valid window focus.
control display.detach '{"output":"Aurora-virtual-1"}' >/dev/null
wait_snapshot 'len(d["output_workspaces"]) == 1 and d["active"] is not None' >/dev/null

# --- 4. Persistence across compositor restart ---
kill "$SHELL_PID" "$COMP_PID" 2>/dev/null || true
wait "$SHELL_PID" "$COMP_PID" 2>/dev/null || true
start_stack "run2"
wait_snapshot 'd["workspace_count"] == 3 and d["workspace_names"][0] == "work"' >/dev/null

echo "Workspaces B20 + multi-output focus test passed ($out)"
