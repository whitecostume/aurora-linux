#!/usr/bin/env bash
# Run the sandbox test in a WSL container-like environment:
#  - a private dbus session (the portal-bus assertions)
#  - AURORA_APPD_NO_CGROUP=1: WSL has no systemd user manager, and the script
#    skips the cgroup assertions when it sees this
#  - a real XDG_RUNTIME_DIR owned by the caller (WSLg's is owned by uid 1000)
set -uo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/aurora-target}" LIBCLANG_PATH=/usr/lib/llvm-18/lib
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
export AURORA_APPD_NO_CGROUP=1
export XDG_RUNTIME_DIR=/tmp/aurora-sbx-$$
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO" || exit 2

eval "$(dbus-launch --sh-syntax)"
echo "session bus: $DBUS_SESSION_BUS_ADDRESS"
echo "runtime dir: $XDG_RUNTIME_DIR"

./scripts/test-sandbox.sh 2>&1 | tail -30
status=${PIPESTATUS[0]}
kill "$DBUS_SESSION_BUS_PID" 2>/dev/null || true
rm -rf "$XDG_RUNTIME_DIR"
exit "$status"
