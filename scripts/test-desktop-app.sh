#!/usr/bin/env bash
# Desktop-entry discovery test: a .desktop application is found through the
# launcher search and launched inside its app-space sandbox.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-appd

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-desktop-app.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

HOME_DIR="$(mktemp -d /tmp/aurora-desktop-home.XXXXXX)"
export XDG_DATA_HOME="$HOME_DIR/.local/share"
APPS_DIR="$HOME_DIR/.local/share/applications"
mkdir -p "$APPS_DIR"
cat >"$APPS_DIR/org.example.Zeta.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=Zeta Runner
Exec=/usr/bin/touch /app/home/desktop-launched
NoDisplay=false
DESKTOP

SOCKET="wayland-desktop-app-$$"
COMP_LOG="$(mktemp)"
SHELL_LOG="$(mktemp)"
COMP_PID=""
SHELL_PID=""

cleanup() {
    if [[ -n "$SHELL_PID" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG" "$SHELL_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 140 \
    --exit-after-frames 260 \
    --test-click 45,98 \
    --test-search-text zeta \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
HOME="$HOME_DIR" WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-shell" >"$SHELL_LOG" 2>&1 &
SHELL_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Desktop app test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi
if ! grep -q "launching desktop app Zeta Runner" "$SHELL_LOG"; then
    echo "Desktop app test failed: launcher did not launch the desktop entry" >&2
    cat "$SHELL_LOG" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

LAUNCHED="$HOME_DIR/.local/share/aurora/apps/org.example.Zeta/home/desktop-launched"
if [[ ! -e "$LAUNCHED" ]]; then
    echo "Desktop app test failed: sandboxed command did not create $LAUNCHED" >&2
    cat "$SHELL_LOG" >&2
    exit 1
fi

echo "Desktop app test passed: $OUT (launched $LAUNCHED)"
