#!/usr/bin/env bash
# A user service loses its whole cgroup when its main process dies. A plain
# fork/kill test cannot reproduce that cleanup, so exercise both launch paths.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-files -p aurora-appd -p aurora-test-client
bin="$CARGO_TARGET_DIR/debug"
tmp=$(mktemp -d)
unit="aurora-restart-test-$$"
managed=${AURORA_TEST_USER_MANAGER:-0}
comp= shell_pid=
cleanup() {
    if (($?)); then tail -n 25 "$tmp/"*.log >&2 || true; fi
    if [[ $managed == 1 ]]; then systemctl --user stop "$unit.service" 2>/dev/null || true; fi
    if [[ -n $shell_pid ]]; then kill "$shell_pid" 2>/dev/null || true; fi
    if [[ -n $comp ]]; then kill "$comp" 2>/dev/null || true; wait "$comp" || true; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
export AURORA_DEV_UNSIGNED=1
export HOME="$tmp/home" XDG_CONFIG_HOME="$tmp/config" XDG_DATA_HOME="$tmp/data" XDG_DATA_DIRS="$tmp/share:/usr/share"
export XDG_RUNTIME_DIR="$tmp/run" WAYLAND_DISPLAY=wayland-restart AURORA_SESSION_FILE="$tmp/session"
mkdir -m700 "$XDG_RUNTIME_DIR"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/aurora" "$tmp/share/applications"
if [[ $managed == 1 ]]; then
    ln -s "/run/user/$UID/systemd" "$XDG_RUNTIME_DIR/systemd"
    unset AURORA_APPD_NO_CGROUP
else
    export AURORA_APPD_NO_CGROUP=1
fi
printf '%s\n' '{"dock_pins":["org.aurora.Files"],"reduce_motion":true}' > "$XDG_CONFIG_HOME/aurora/settings.json"
space="$XDG_DATA_HOME/aurora/apps/org.example.Zeta/home"
mkdir -p "$space"
cp "$bin/aurora-test-client" "$space/client"
cat >"$tmp/share/applications/org.example.Zeta.desktop" <<'ENTRY'
[Desktop Entry]
Type=Application
Name=Zeta
Exec=/app/home/client --app-id org.example.Zeta
ENTRY
RUST_LOG=aurora_comp=info "$bin/aurora-comp" --backend headless --no-xwayland --socket "$WAYLAND_DISPLAY" \
    --exit-after-frames 1000 --test-click-frame 50 --test-click 45,98 --test-search-text zeta \
    --test-click 1200,600 --test-click 45,166 >"$tmp/comp.log" 2>&1 &
comp=$!
wait_for_socket "$WAYLAND_DISPLAY"
if [[ $managed == 1 ]]; then
    systemd-run --user --unit="$unit" --collect --property="StandardOutput=file:$tmp/first.log" \
        --property=StandardError=inherit --setenv=HOME --setenv=XDG_RUNTIME_DIR --setenv=WAYLAND_DISPLAY \
        --setenv=XDG_DATA_HOME --setenv=XDG_DATA_DIRS --setenv=XDG_CONFIG_HOME --setenv=AURORA_TEST_USER_MANAGER --setenv=AURORA_DEV_UNSIGNED \
        "$bin/aurora-shell"
    shell_pid=$(systemctl --user show -p MainPID --value "$unit.service")
    [[ "$shell_pid" -gt 1 ]]
else
    "$bin/aurora-shell" >"$tmp/first.log" 2>&1 & shell_pid=$!
fi
wait_for_log "$tmp/first.log" 'snapshot windows=2' 120
grep -q 'launching desktop app Zeta' "$tmp/first.log"
window_ids() {
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" <<'PY'
import json, socket, sys
with socket.socket(socket.AF_UNIX) as s:
    s.settimeout(3)
    s.connect(sys.argv[1])
    s.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
    assert json.loads(s.makefile().readline())["ok"]
    s.sendall(b'{"kind":"snapshot"}\n')
    rows = json.loads(json.loads(s.makefile().readline())["data"])["windows"]
    assert sorted(w["app_id"] for w in rows) == ["org.aurora.Files","org.example.Zeta"], rows
    print(sorted((w["app_id"],w["id"]) for w in rows))
PY
}
before=$(window_ids)
kill -KILL "$shell_pid"
wait "$shell_pid" 2>/dev/null || true
shell_pid=
if [[ $managed == 1 ]]; then
    for _ in {1..100}; do systemctl --user is-active --quiet "$unit.service" || break; sleep .05; done
fi
"$bin/aurora-shell" >"$tmp/second.log" 2>&1 & shell_pid=$!
wait_for_log "$tmp/second.log" 'snapshot windows=2'
sleep .5
grep 'snapshot windows=' "$tmp/second.log" | tail -1 | grep 'windows=2'
after=$(window_ids)
[[ $before == "$after" ]]
echo "Shell restart passed (user manager=$managed)"
