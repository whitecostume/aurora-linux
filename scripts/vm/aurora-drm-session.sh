#!/bin/sh
# Guest-side session for the QEMU KMS demo. Runs as root from
# aurora-drm-demo.service with a builtin libseat session.
set -eu

export XDG_RUNTIME_DIR=/run/aurora-vm
export HOME=/root
export AURORA_DEV_UNSIGNED=1
export AURORA_TEST_SCREENSHOT_CLIENT="$(command -v python3)"
export LIBSEAT_BACKEND=builtin
if [ -r /etc/aurora/drm-demo.env ]; then
    . /etc/aurora/drm-demo.env
fi
MODE="${AURORA_DRM_MODE:-1280x768@60}"
SOCKET="wayland-vm"

/usr/local/bin/aurora-comp \
    --backend drm \
    --drm-mode "$MODE" \
    --spawn-demo \
    --socket "$SOCKET" &
COMP=$!

# The shell needs the compositor's socket; the compositor also spawns its
# demo terminal, so both appear on the KMS output.
i=0
while [ ! -S "$XDG_RUNTIME_DIR/$SOCKET" ] && [ "$i" -lt 100 ]; do
    i=$((i + 1))
    sleep 0.1
done
WAYLAND_DISPLAY="$SOCKET" /usr/local/bin/aurora-shell &
SHELL_PID=$!

cleanup() {
    kill "$SHELL_PID" "$COMP" 2>/dev/null || true
}
trap cleanup TERM INT
wait "$COMP" || true
kill "$SHELL_PID" 2>/dev/null || true