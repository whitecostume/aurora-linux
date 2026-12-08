#!/usr/bin/env bash
# GUI-in-sandbox test: a Wayland client copied into its app space must connect
# through the single bind-mounted socket, map a window and render.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-test-client -p aurora-appd

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-sandbox-gui.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

APP_ID="org.aurora.SandboxClient"
HOME_DIR="$(mktemp -d /tmp/aurora-sandbox-gui.XXXXXX)"
SOCKET="wayland-sandbox-gui-$$"
COMP_LOG="$(mktemp)"
APP_LOG="$(mktemp)"
COMP_PID=""
APP_PID=""

cleanup() {
    if [[ -n "$APP_PID" ]]; then
        kill "$APP_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$HOME_DIR"
    rm -f "$COMP_LOG" "$APP_LOG"
}
trap cleanup EXIT

SPACE="$HOME_DIR/.local/share/aurora/apps/$APP_ID/home"
mkdir -p "$SPACE"
cp "$CARGO_TARGET_DIR/debug/aurora-test-client" "$SPACE/aurora-test-client"
chmod +x "$SPACE/aurora-test-client"

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 150 \
    --exit-after-frames 240 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
env -u XDG_DATA_HOME HOME="$HOME_DIR" \
    WAYLAND_DISPLAY="$SOCKET" \
    "$CARGO_TARGET_DIR/debug/aurora-appd" run --id "$APP_ID" -- \
    /app/home/aurora-test-client --color 3B82F6 \
    >"$APP_LOG" 2>&1 &
APP_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$APP_PID" 2>/dev/null || true
wait "$APP_PID" 2>/dev/null || true
APP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Sandbox GUI test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$APP_LOG" >&2
    exit 1
fi
if ! grep -q "new toplevel" "$COMP_LOG"; then
    echo "Sandbox GUI test failed: sandboxed client did not map" >&2
    cat "$COMP_LOG" >&2
    cat "$APP_LOG" >&2
    exit 1
fi

read -r r g b <<<"$(convert "$OUT" -format '%[fx:int(255*p{500,350}.r)] %[fx:int(255*p{500,350}.g)] %[fx:int(255*p{500,350}.b)]' info:)"
if (( b < 150 || b <= r + 30 )); then
    echo "Sandbox GUI test failed: centre pixel $r,$g,$b is not the client pattern" >&2
    exit 1
fi
non_background="$(convert "$OUT" -format %c histogram:info:- \
    | grep -vi '0E1014' \
    | awk '{ gsub(":", "", $1); total += $1 } END { print total + 0 }')"
if (( non_background < 100000 )); then
    echo "Sandbox GUI test failed: only $non_background client pixels" >&2
    exit 1
fi

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- compositor ---"
    cat "$COMP_LOG"
    echo "--- app ---"
    cat "$APP_LOG"
fi

echo "Sandbox GUI test passed: $OUT (centre=$r,$g,$b non-background=$non_background)"