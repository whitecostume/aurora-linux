#!/usr/bin/env bash
# Run the remaining smoke recipes one by one and report a compact summary.
set -uo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/aurora-target}" LIBCLANG_PATH=/usr/lib/llvm-18/lib
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
export AURORA_APPD_NO_CGROUP=1
export XDG_RUNTIME_DIR=/tmp/aurora-suite
mkdir -p "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO" || exit 2
# shellcheck source=scripts/lib-skia.sh
source "$REPO/scripts/lib-skia.sh"
aurora_skia_env "$REPO"

eval "$(dbus-launch --sh-syntax)"

# An image build's Cargo arguments include --bin aurora-shell. Match the
# executable name so cleanup cannot terminate a concurrent build.
result=0
for recipe in "$@"; do
    echo "########## $recipe ##########"
    # A concurrent Fedora image test has its own PID namespace and sockets.
    pkill --ns "$BASHPID" --nslist pid -f '^([^ ]*/)?aurora-comp --backend headless( |$)' 2>/dev/null || true
    pkill --ns "$BASHPID" --nslist pid -x aurora-shell 2>/dev/null || true
    # WSLg ships /tmp/.X11-unix read-only; Xwayland needs to create its socket
    # there. Remount it writable and clear any socket left by an earlier run.
    if ! touch "/tmp/.X11-unix/.probe" 2>/dev/null; then
        mount -o remount,rw /tmp/.X11-unix 2>/dev/null || true
    fi
    rm -f "/tmp/.X11-unix/.probe" /tmp/.X11-unix/X* 2>/dev/null || true
    # Session restore persists window geometry by app-id. Every recipe drives
    # the same test client, so sharing one file would let the previous recipe's
    # snap/maximize leak into the next one.
    export AURORA_SESSION_FILE="/tmp/aurora-session-$recipe.json"
    rm -f "$AURORA_SESSION_FILE"
    # Appearance and display settings are per-user files; isolate them so a
    # scale change in one recipe cannot resize another recipe's screenshots.
    export XDG_CONFIG_HOME="/tmp/aurora-config-$recipe"
    rm -rf "$XDG_CONFIG_HOME"
    mkdir -p "$XDG_CONFIG_HOME"
    export XDG_DATA_HOME="$XDG_CONFIG_HOME/data"
    sleep 1
    # The sandbox test asserts uid != 0 inside the sandbox, so it must not run
    # as root; it goes through the unprivileged-user helper instead.
    if [[ "$recipe" == sandbox ]]; then
        runner=(bash scripts/wsl-as-user.sh test-sandbox.sh)
    else
        runner=(just "$recipe")
    fi
    if "${runner[@]}" >/tmp/recipe-$recipe.log 2>&1; then
        echo "PASS $recipe"
    else
        echo "FAIL $recipe (exit $?)"
        result=1
        tail -12 /tmp/recipe-$recipe.log
    fi
done

kill "$DBUS_SESSION_BUS_PID" 2>/dev/null || true
exit "$result"
