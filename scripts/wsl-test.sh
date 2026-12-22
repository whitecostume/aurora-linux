#!/usr/bin/env bash
# Aurora integration test driver. Run inside WSL.
#
#   wsl-test.sh golden|lock|osd|files|session|capability-gate|smoke|verify
#
# The compositor needs EGL/GLES. WSLg provides a Wayland/X11 display, but the
# headless backend is what every integration test uses: it renders into an
# offscreen texture with llvmpipe, so no display server is required.
set -uo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/aurora-target}"
export LIBCLANG_PATH=/usr/lib/llvm-18/lib
# Deterministic software rendering.
export LIBGL_ALWAYS_SOFTWARE=1
export GALLIUM_DRIVER=llvmpipe
export MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
# Each invocation gets its own runtime dir. Reusing WSLg's means two tests
# (or a stale compositor) collide on aurora-shell.sock / wayland sockets.
export XDG_RUNTIME_DIR="/tmp/aurora-rt-$$"
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
# Session restore keys window geometry by app-id. The integration tests all
# drive the same client, so a stale entry from an earlier test would place the
# window somewhere unexpected; start every invocation with no session file.
export AURORA_SESSION_FILE="/tmp/aurora-session-$$.json"
rm -f "$AURORA_SESSION_FILE"

# Appearance and display settings persist per user. A recipe that changes the
# scale would otherwise leak into every later run, so each invocation gets a
# private config dir. Tests that need a stable file across two compositor runs
# pass their own HOME.
export XDG_CONFIG_HOME="/tmp/aurora-config-$$"
rm -rf "$XDG_CONFIG_HOME"
mkdir -p "$XDG_CONFIG_HOME"
    export XDG_DATA_HOME="$XDG_CONFIG_HOME/data"
trap 'rm -rf "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME"' EXIT

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO" || exit 2
# shellcheck source=scripts/lib-skia.sh
source "$REPO/scripts/lib-skia.sh"
aurora_skia_env "$REPO"

# A killed test can leak a compositor; it would hold the shell socket and
# poison the next run.
# A concurrent Fedora image test has its own PID namespace and sockets.
pkill --ns "$BASHPID" --nslist pid -f '^([^ ]*/)?aurora-comp --backend headless( |$)' 2>/dev/null || true
pkill --ns "$BASHPID" --nslist pid -x aurora-shell 2>/dev/null || true

# WSLg ships /tmp/.X11-unix as a read-only tmpfs. Xwayland needs to create its
# socket there, so every test run (re)mounts it writable and clears sockets left
# by an earlier Xwayland.
if ! touch "/tmp/.X11-unix/.probe" 2>/dev/null; then
    if mount -o remount,rw /tmp/.X11-unix 2>/dev/null; then
        echo "remounted /tmp/.X11-unix writable"
    else
        echo "warning: /tmp/.X11-unix is not writable; the xwayland test will fail" >&2
    fi
fi
rm -f "/tmp/.X11-unix/.probe" /tmp/.X11-unix/X* 2>/dev/null || true

case "${1:-}" in
golden-update)
    shift
    AURORA_GOLDEN_UPDATE=1 ./scripts/test-golden.sh "$@" 2>&1 | tail -40
    ;;
*)
    recipe="${1:?usage: wsl-test.sh <recipe> [args]}"
    shift
    echo "=== just $recipe $* ==="
    just "$recipe" "$@" 2>&1 | tail -60
    ;;
esac
