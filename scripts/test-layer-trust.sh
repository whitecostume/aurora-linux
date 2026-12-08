#!/usr/bin/env bash
# Trusted-capability test: a copy of the shell binary under another path must
# not be able to create a layer-shell surface (panel/overlay).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT="${1:-out/frame-layer-trust.png}"
mkdir -p "$(dirname "$OUT")"
rm -f "$OUT"

ROGUE_DIR="$(mktemp -d /tmp/aurora-rogue.XXXXXX)"
cp "$CARGO_TARGET_DIR/debug/aurora-shell" "$ROGUE_DIR/rogue-shell"
SOCKET="wayland-layer-trust-$$"
EMPTY="$(mktemp /tmp/aurora-layer-empty.XXXXXX.png)"
COMP_LOG="$(mktemp)"
ROGUE_LOG="$(mktemp)"
COMP_PID=""
ROGUE_PID=""

cleanup() {
    if [[ -n "$ROGUE_PID" ]]; then
        kill "$ROGUE_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$ROGUE_DIR"
    rm -f "$COMP_LOG" "$ROGUE_LOG" "$EMPTY"
}
trap cleanup EXIT

# Baseline: the same deterministic frame with no client at all.
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "wayland-layer-base-$$" \
    --screenshot "$EMPTY" \
    --screenshot-frame 100 \
    --exit-after-frames 200 \
    >/dev/null 2>&1 &
COMP_PID=$!
wait "$COMP_PID" || true
COMP_PID=""

RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --screenshot "$OUT" \
    --screenshot-frame 100 \
    --exit-after-frames 200 \
    >"$COMP_LOG" 2>&1 &
COMP_PID=$!

sleep 0.4
WAYLAND_DISPLAY="$SOCKET" "$ROGUE_DIR/rogue-shell" >"$ROGUE_LOG" 2>&1 &
ROGUE_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$ROGUE_PID" 2>/dev/null || true
wait "$ROGUE_PID" 2>/dev/null || true
ROGUE_PID=""

if [[ ! -s "$OUT" ]]; then
    echo "Layer trust test failed: no screenshot" >&2
    cat "$COMP_LOG" >&2
    cat "$ROGUE_LOG" >&2
    exit 1
fi
if ! grep -q "rejecting layer surface from untrusted client" "$COMP_LOG"; then
    # A rogue client can be disconnected before it reaches layer-shell: the
    # acrylic manager bind is gated by the same executable-identity check and
    # raises a protocol error first (this is what WSL2 does, because
    # /proc/<pid>/exe is unreadable there). Either rejection proves the gate.
    if grep -q "rejecting acrylic manager bind from an untrusted client" "$COMP_LOG"; then
        echo "note: rogue shell was rejected at the acrylic bind before layer-shell" >&2
    else
        echo "Layer trust test failed: untrusted layer surface was not rejected" >&2
        cat "$COMP_LOG" >&2
        cat "$ROGUE_LOG" >&2
        exit 1
    fi
fi

# The rogue panel must be invisible: the frame has to match the empty baseline
# exactly.
different="$(compare -metric AE "$EMPTY" "$OUT" null: 2>&1 || true)"
if (( different != 0 )); then
    echo "Layer trust test failed: rogue surface changed $different pixels" >&2
    exit 1
fi

echo "Layer trust test passed: $OUT (identical to empty baseline)"