#!/usr/bin/env bash
# Run a recipe script with the full toolchain environment.
# The scripts default CARGO_TARGET_DIR from just/their own logic, so export
# both PATH (cargo) and CARGO_TARGET_DIR before invoking.
set -uo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/aurora-target}"
export LIBCLANG_PATH=/usr/lib/llvm-18/lib
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
export AURORA_APPD_NO_CGROUP=1
export XDG_RUNTIME_DIR=/tmp/aurora-env
mkdir -p "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
# WSLg exports its own runtime dir (owned by uid 1000); dbus-run-session
# refuses to use it as a different user, so make sure the child sees ours.
export XDG_RUNTIME_DIR
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO" || exit 2
# shellcheck source=scripts/lib-skia.sh
source "$REPO/scripts/lib-skia.sh"
aurora_skia_env "$REPO"

script="${1:?usage: wsl-script.sh <script-name>}"
shift
# A concurrent Fedora image test has its own PID namespace and sockets.
pkill --ns "$BASHPID" --nslist pid -f '^([^ ]*/)?aurora-comp --backend headless( |$)' 2>/dev/null || true
pkill --ns "$BASHPID" --nslist pid -x aurora-shell 2>/dev/null || true
pkill --ns "$BASHPID" --nslist pid -x aurora-updated 2>/dev/null || true
pkill --ns "$BASHPID" --nslist pid -x aurora-accountsd 2>/dev/null || true
sleep 1
eval "$(dbus-launch --sh-syntax)"
echo "=== $script ==="
"./scripts/$script" "$@" >/tmp/script-out.log 2>&1
status=$?
tail -40 /tmp/script-out.log
echo "EXIT=$status"
kill "$DBUS_SESSION_BUS_PID" 2>/dev/null || true
exit "$status"
