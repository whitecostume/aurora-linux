#!/usr/bin/env bash
# Debug which inner sandbox check fails.
set -uo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/aurora-target}" AURORA_APPD_NO_CGROUP=1
export XDG_RUNTIME_DIR=/tmp/aurora-sbx-dbg
mkdir -p "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO" || exit 2

HOME_DIR=$(mktemp -d /tmp/aurora-dbg-home.XXXXXX)
echo "host-secret" >"$HOME_DIR/host-marker"

# Every check is separate so the failing one names itself.
SCRIPT=$(cat <<EOS
echo "HOME=\$HOME uid=\$(id -u)"
echo "DBUS=[\${DBUS_SESSION_BUS_ADDRESS:-unset}]"
echo "links=\$(ip -o link | wc -l)"
echo "ip-out:"; ip -o link || true
if [ -e /etc/shadow ]; then echo "FAIL /etc/shadow visible"; else echo "ok no /etc/shadow"; fi
if [ -e "$HOME_DIR/host-marker" ]; then echo "FAIL host marker visible"; else echo "ok no host marker"; fi
if [ -n "\${DBUS_SESSION_BUS_ADDRESS:-}" ]; then echo "FAIL dbus address present"; else echo "ok dbus unset"; fi
n=\$(ip -o link | wc -l); echo "link count=\$n"
if [ "\$n" -ne 1 ]; then echo "FAIL link count"; else echo "ok one link"; fi
if [ "\$(id -u)" -eq 0 ]; then echo "FAIL uid 0"; else echo "ok non-root"; fi
if unshare -m true 2>/dev/null; then echo "FAIL unshare allowed"; else echo "ok unshare denied"; fi
echo "checks-done"
EOS
)

env -u XDG_DATA_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY=nonexistent \
    "$CARGO_TARGET_DIR/debug/aurora-appd" run --id org.aurora.SandboxDebug -- \
    /bin/sh -c "$SCRIPT" 2>&1 | tail -20
rm -rf "$HOME_DIR"
