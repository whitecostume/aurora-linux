#!/usr/bin/env bash
# App-space sandbox test: prove that a sandboxed app can write its own space
# but cannot write /usr, /etc, /var or /, cannot see the host home, and has no
# network namespace.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-appd

APP_ID="org.aurora.SandboxTest"
HOME_DIR="$(mktemp -d /tmp/aurora-sandbox-home.XXXXXX)"
OUT_LOG="$(mktemp)"
HOST_MARKER="$HOME_DIR/host-marker"

cleanup() {
    rm -rf "$HOME_DIR"
    rm -f "$OUT_LOG"
}
trap cleanup EXIT

echo "host-secret" >"$HOST_MARKER"
FONT_DIR="$HOME_DIR/.local/share/fonts/aurora"
mkdir -p "$FONT_DIR"
cp resources/assets/fonts/NotoSansSC-VF.ttf "$FONT_DIR/preview.ttf"

SCRIPT=$(cat <<'EOS'
set -eu
echo ok > "$HOME/write.txt"
echo cache > "$XDG_CACHE_HOME/cache.txt"
echo config > "$XDG_CONFIG_HOME/config.json"
echo data > "$XDG_DATA_HOME/data.txt"
test -w "$HOME"

if echo evil > /usr/evil 2>/dev/null; then echo "wrote /usr" >&2; exit 10; fi
if echo evil > /etc/evil 2>/dev/null; then echo "wrote /etc" >&2; exit 11; fi
if echo evil > /var/evil 2>/dev/null; then echo "wrote /var" >&2; exit 12; fi
if echo evil > /evil 2>/dev/null; then echo "wrote /" >&2; exit 13; fi
if echo evil > "__HOST_HOME__/escape.txt" 2>/dev/null; then echo "wrote host home" >&2; exit 14; fi

test ! -e /etc/shadow
test ! -e "__HOST_MARKER__"
font="$XDG_DATA_HOME/fonts/aurora-user/preview.ttf"
test -r "$font"
if echo modified > "$font" 2>/dev/null; then echo "wrote host font" >&2; exit 18; fi
if command -v fc-list >/dev/null 2>&1; then
    fc-list -f '%{file}\n' | grep -Fx "$font" >/dev/null
fi
test -z "${DBUS_SESSION_BUS_ADDRESS:-}"
test "$(ip -o link | wc -l)" -eq 1
test "$(id -u)" -ne 0

# The seccomp deny-list blocks namespace creation even though the sandbox's
# user namespace would otherwise grant CAP_SYS_ADMIN.
if unshare -m true 2>/dev/null; then echo "unshare allowed" >&2; exit 15; fi

# The app is OOM-killed long before the compositor (which the session unit
# sets to -900); the scope or the seccomp-exec fallback must set +500.
oom="$(cat /proc/self/oom_score_adj)"
if [ "$oom" -ne 500 ]; then echo "oom_score_adj is $oom, expected 500" >&2; exit 16; fi

# io_uring and userfaultfd are attack surfaces an app sandbox does not need.
if command -v python3 >/dev/null 2>&1 && [ "$(uname -m)" = x86_64 ]; then
    if ! python3 - <<'PY'
import ctypes, sys
libc = ctypes.CDLL(None, use_errno=True)
params = ctypes.create_string_buffer(120)
status = libc.syscall(425, 8, params)  # io_uring_setup
if status != -1 or ctypes.get_errno() != 1:
    sys.exit(f"io_uring_setup returned {status} errno {ctypes.get_errno()}")
status = libc.syscall(323, 0)  # userfaultfd
if status != -1 or ctypes.get_errno() != 1:
    sys.exit(f"userfaultfd returned {status} errno {ctypes.get_errno()}")
PY
    then
        echo "seccomp did not block io_uring/userfaultfd" >&2
        exit 17
    fi
fi

echo "sandbox-ok home=$HOME"
EOS
)
SCRIPT="${SCRIPT//__HOST_HOME__/$HOME_DIR}"
SCRIPT="${SCRIPT//__HOST_MARKER__/$HOST_MARKER}"

set +e
env -u XDG_DATA_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" run --id "$APP_ID" -- \
    /bin/sh -c "$SCRIPT" >"$OUT_LOG" 2>&1
INNER_STATUS=$?
set -e

if (( INNER_STATUS != 0 )); then
    echo "Sandbox test failed: inner checks exited $INNER_STATUS" >&2
    cat "$OUT_LOG" >&2
    exit 1
fi
if ! grep -q "sandbox-ok" "$OUT_LOG"; then
    echo "Sandbox test failed: no sandbox marker in output" >&2
    cat "$OUT_LOG" >&2
    exit 1
fi

SPACE="$HOME_DIR/.local/share/aurora/apps/$APP_ID"
for file in home/write.txt cache/cache.txt config/config.json data/data.txt; do
    if [[ ! -s "$SPACE/$file" ]]; then
        echo "Sandbox test failed: missing app-space file $file" >&2
        find "$HOME_DIR" -maxdepth 8 -ls >&2
        exit 1
    fi
done
if [[ "$(cat "$HOST_MARKER")" != "host-secret" ]]; then
    echo "Sandbox test failed: host marker was modified" >&2
    exit 1
fi

# Every launch is recorded in the session audit log, without arguments.
AUDIT="$HOME_DIR/.local/state/aurora/audit/apps.log"
if [[ ! -s "$AUDIT" ]]; then
    echo "Sandbox test failed: missing audit log $AUDIT" >&2
    exit 1
fi
if ! grep -q "\"id\":\"$APP_ID\"" "$AUDIT"; then
    echo "Sandbox test failed: audit log does not name the app" >&2
    cat "$AUDIT" >&2
    exit 1
fi
if ! grep -q '"program":"sh"' "$AUDIT"; then
    echo "Sandbox test failed: audit log does not record the executable" >&2
    cat "$AUDIT" >&2
    exit 1
fi

# The policy report is machine-readable and defaults to no network.
env -u XDG_DATA_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" policy --id "$APP_ID" >"$OUT_LOG"
if ! grep -q '"network": false' "$OUT_LOG"; then
    echo "Sandbox test failed: default policy is not deny-network" >&2
    cat "$OUT_LOG" >&2
    exit 1
fi
if ! grep -q "\"app_space\": \"$HOME_DIR/.local/share/aurora/apps/$APP_ID\"" "$OUT_LOG"; then
    echo "Sandbox test failed: policy report has the wrong app space" >&2
    cat "$OUT_LOG" >&2
    exit 1
fi

if env -u XDG_DATA_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" run --id "../escape" -- /bin/true \
    >"$OUT_LOG" 2>&1; then
    echo "Sandbox test failed: path-traversal app id was accepted" >&2
    exit 1
fi

# A pre-planted symlink for the app directory must be refused, not followed.
SYMLINK_ID="org.aurora.Symlink"
mkdir -p "$HOME_DIR/.local/share/aurora/apps" "$HOME_DIR/redirect"
ln -s "$HOME_DIR/redirect" "$HOME_DIR/.local/share/aurora/apps/$SYMLINK_ID"
if env -u XDG_DATA_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" run --id "$SYMLINK_ID" -- /bin/true \
    >"$OUT_LOG" 2>&1; then
    echo "Sandbox test failed: symlinked app space was accepted" >&2
    exit 1
fi
if [[ -n "$(ls -A "$HOME_DIR/redirect")" ]]; then
    echo "Sandbox test failed: symlink target was populated" >&2
    exit 1
fi

# Installed policy files override the defaults and are reported.
NET_ID="org.aurora.NetApp"
mkdir -p "$HOME_DIR/.config/aurora/policies"
cat >"$HOME_DIR/.config/aurora/policies/$NET_ID.json" <<'JSON'
{
  "network": true,
  "wayland": false,
  "gpu": false
}
JSON

env -u XDG_DATA_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" policy --id "$NET_ID" >"$OUT_LOG"
if ! grep -q '"network": true' "$OUT_LOG"; then
    echo "Sandbox test failed: installed policy was not loaded" >&2
    cat "$OUT_LOG" >&2
    exit 1
fi
if ! grep -q "$NET_ID.json" "$OUT_LOG"; then
    echo "Sandbox test failed: policy source is not reported" >&2
    cat "$OUT_LOG" >&2
    exit 1
fi

# With network permission the sandbox joins the host network namespace and
# must not receive a Wayland socket.
LINKS="$(env -u XDG_DATA_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" run --id "$NET_ID" -- \
    /bin/sh -c 'test -z "${WAYLAND_DISPLAY:-}" && ip -o link | wc -l' 2>/dev/null)"
if (( LINKS < 2 )); then
    echo "Sandbox test failed: network policy produced $LINKS interfaces" >&2
    exit 1
fi

# Resource limits: the app runs in a transient systemd user scope.
CG_ID="org.aurora.CgroupTest"
cat >"$HOME_DIR/.config/aurora/policies/$CG_ID.json" <<'JSON'
{
  "network": false,
  "wayland": false,
  "gpu": false,
  "memory_max_mb": 96,
  "pids_max": 64,
  "cpu_quota_percent": 50
}
JSON

env -u XDG_DATA_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" run --id "$CG_ID" -- /bin/sleep 3 \
    >"$OUT_LOG" 2>&1 &
CG_PID=$!
sleep 0.5
CG_UNIT="aurora-app-${CG_ID//./-}-$CG_PID.scope"
CG_PROPS="$(systemctl --user show "$CG_UNIT" \
    -p MemoryMax -p TasksMax -p CPUQuotaPerSecUSec 2>/dev/null || true)"
if [[ -n "$CG_PROPS" ]]; then
    if ! grep -q "MemoryMax=100663296" <<<"$CG_PROPS"; then
        echo "Sandbox test failed: MemoryMax not applied" >&2
        echo "$CG_PROPS" >&2
        kill "$CG_PID" 2>/dev/null || true
        exit 1
    fi
    if ! grep -q "TasksMax=64" <<<"$CG_PROPS"; then
        echo "Sandbox test failed: TasksMax not applied" >&2
        echo "$CG_PROPS" >&2
        kill "$CG_PID" 2>/dev/null || true
        exit 1
    fi
    if ! grep -q "CPUQuotaPerSecUSec=500ms" <<<"$CG_PROPS"; then
        echo "Sandbox test failed: CPUQuota not applied" >&2
        echo "$CG_PROPS" >&2
        kill "$CG_PID" 2>/dev/null || true
        exit 1
    fi
else
    echo "note: systemd user scopes unavailable; cgroup assertions skipped" >&2
fi
wait "$CG_PID" || true

# Portal policy: the app gets a filtered session bus. The bus daemon is
# reachable, but unrelated names (e.g. systemd) are hidden and denied.
if [[ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ]] && command -v xdg-dbus-proxy >/dev/null; then
PORTAL_ID="org.aurora.PortalTest"
cat >"$HOME_DIR/.config/aurora/policies/$PORTAL_ID.json" <<'JSON'
{
  "network": false,
  "wayland": false,
  "gpu": false,
  "portals": true
}
JSON

PORTAL_SCRIPT=$(cat <<'EOS'
set -eu
test "${DBUS_SESSION_BUS_ADDRESS:-}" = "unix:path=/run/app/bus"
id=$(dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.GetId)
case "$id" in *string*) ;; *) echo "no bus id" >&2; exit 31;; esac
names=$(dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames)
case "$names" in *org.freedesktop.systemd1*) echo "systemd visible" >&2; exit 32;; esac
if dbus-send --session --print-reply --dest=org.freedesktop.systemd1 / org.freedesktop.DBus.Peer.Ping 2>&1 | grep -q "string"; then
    echo "systemd reachable" >&2
    exit 33
fi
echo "dbus-portal-ok"
EOS
)

if ! env -u XDG_DATA_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" run --id "$PORTAL_ID" -- \
    /bin/sh -c "$PORTAL_SCRIPT" >"$OUT_LOG" 2>&1; then
    echo "Sandbox test failed: filtered portal bus check failed" >&2
    cat "$OUT_LOG" >&2
    exit 1
fi
if ! grep -q "dbus-portal-ok" "$OUT_LOG"; then
    echo "Sandbox test failed: filtered portal bus produced no marker" >&2
    cat "$OUT_LOG" >&2
    exit 1
fi
else
    echo "note: no session bus or xdg-dbus-proxy; portal bus assertions skipped" >&2
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    cat "$OUT_LOG"
fi

echo "Sandbox test passed: app space $SPACE"
