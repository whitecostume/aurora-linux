#!/usr/bin/env bash
# CSD test: client-side-decorated windows are also rounded by the compositor.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-csd.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-csd-$$"
TMP="$(mktemp -d)"
export XDG_CONFIG_HOME="$TMP/config" AURORA_SESSION_FILE="$TMP/session"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
COMP_PID=""

cleanup() {
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$CLIENT_LOG"
    rm -rf "$TMP"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --size 1440x900 \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
set +e
WAYLAND_DISPLAY="$SOCKET" timeout 12s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --csd --csd-shadow --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1
set -e

wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "CSD test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$CLIENT_LOG" >&2
    exit 1
fi
if ! grep -q "decoration=Client" "$CLIENT_LOG"; then
    echo "CSD test failed: client decoration was not negotiated" >&2
    cat "$CLIENT_LOG" >&2
    exit 1
fi

# The window starts at 96,96 with an 800x520 content area. Two pixels inside
# the bottom-left corner are outside the 12px rounded mask, so the wallpaper
# must show through instead of the blue client pattern.
read -r r g b <<<"$(convert "$OUT" -format '%[fx:int(255*p{97,614}.r)] %[fx:int(255*p{97,614}.g)] %[fx:int(255*p{97,614}.b)]' info:)"
if (( b > 120 )); then
    echo "CSD test failed: corner pixel $r,$g,$b was not clipped" >&2
    exit 1
fi

# The magenta test shadow must never appear, including at the inside edge of
# the top of the buffer, which lies outside xdg_surface.window_geometry.
for point in 111,111 500,113 880,600 905,300; do
    sample="$(convert "$OUT" -format "%[pixel:p{$point}]" info:)"
    if [[ "$sample" == *"255,0,255"* ]]; then
        echo "CSD test failed: client shadow leaked at $point" >&2
        exit 1
    fi
done

echo "CSD test passed: $OUT (corner=$r,$g,$b)"
