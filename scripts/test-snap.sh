#!/usr/bin/env bash
# Snap-layout test: drag the deterministic client to the left edge, release,
# and verify the compositor applied the left-half snap.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-test-client

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-snap-left.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

SOCKET="wayland-snap-$$"
COMP_LOG="$(mktemp)"
CLIENT_LOG="$(mktemp)"
COMP_PID=""

cleanup() {
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -f "$COMP_LOG" "$CLIENT_LOG"
}
trap cleanup EXIT

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 240 \
    --test-snap left \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4

set +e
WAYLAND_DISPLAY="$SOCKET" timeout 12s \
    "$CARGO_TARGET_DIR/debug/aurora-test-client" --color 3B82F6 \
    >"$CLIENT_LOG" 2>&1
set -e

wait "$COMP_PID" || true
COMP_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Snap test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if ! grep -q "snapping window" "$COMP_LOG"; then
    echo "Snap test failed: compositor did not apply a snap" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

if grep -q "unknown snap zone" "$COMP_LOG"; then
    echo "Snap test failed: invalid snap zone" >&2
    cat "$COMP_LOG" >&2
    exit 1
fi

# The snapped frame must differ from the unsnapped golden scene.
if [[ -f "out/frame-ssd.png" ]] && command -v compare >/dev/null 2>&1; then
    set +e
    DIFF=$(compare -metric AE "$OUT" out/frame-ssd.png null: 2>&1)
    set -e
    if [[ "$DIFF" == "0" ]]; then
        echo "Snap test failed: screenshot is identical to unsnapped frame" >&2
        exit 1
    fi
fi

echo "Snap test passed: $OUT"