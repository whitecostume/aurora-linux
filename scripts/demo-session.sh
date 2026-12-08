#!/usr/bin/env bash
# Launch the current Aurora desktop as a nested WSLg/X11 window so it can be
# tried interactively: compositor + shell panel + one demo terminal.
#
#   just demo-session
#
# The compositor window is the desktop. Super opens the launcher, Super+Left/
# Right snaps, three-finger touch gestures are only available on touch
# hardware; the panel, window animations, Mica and titlebar text are all live.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-term -p aurora-settings -p aurora-files -p aurora-lock

if [[ -z "${XDG_RUNTIME_DIR:-}" || ! -d "${XDG_RUNTIME_DIR}" ]]; then
    echo "demo-session needs a graphical session (XDG_RUNTIME_DIR + DISPLAY/WAYLAND_DISPLAY)" >&2
    exit 1
fi
if [[ -z "${WAYLAND_DISPLAY:-}" && -z "${DISPLAY:-}" ]]; then
    echo "demo-session needs WSLg or an X11/Wayland display" >&2
    exit 1
fi

mkdir -p out
SOCKET="wayland-aurora-demo-$$"
COMP_LOG="out/demo-compositor.log"
SHELL_LOG="out/demo-shell.log"
rm -f "$COMP_LOG" "$SHELL_LOG"

nohup "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --spawn-demo \
    --socket "$SOCKET" \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!
echo "compositor: pid=$COMP_PID socket=$SOCKET log=$COMP_LOG"

# Wait for the Wayland socket before starting the shell.
for _ in $(seq 1 100); do
    if [[ -S "$XDG_RUNTIME_DIR/$SOCKET" ]]; then
        break
    fi
    if ! kill -0 "$COMP_PID" 2>/dev/null; then
        echo "compositor exited during startup; see $COMP_LOG" >&2
        exit 1
    fi
    sleep 0.1
done

WAYLAND_DISPLAY="$SOCKET" nohup "$CARGO_TARGET_DIR/debug/aurora-shell" \
    >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!
echo "shell:      pid=$SHELL_PID log=$SHELL_LOG"

cat >out/demo-session.env <<EOF
WAYLAND_DISPLAY=$SOCKET
XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR
EOF

echo "Aurora demo is running in the nested window. Close it or run:"
echo "  kill $COMP_PID $SHELL_PID"
echo "Clients can join with: source out/demo-session.env"