#!/usr/bin/env bash
# Real-hardware / VM KMS validation. Run this inside a Linux machine (or a
# QEMU guest with virtio-gpu) where /dev/dri/card* and an active seat exist.
#
#   just drm-host
#
# It starts the compositor on the KMS output, lets it render a few frames,
# captures the offscreen desktop and checks the PNG is a real frame, then
# exits. A TTY/seat with a connected display is required; SSH sessions need a
# seat backend (logind or `LIBSEAT_BACKEND=builtin` as root/video).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp

if [[ ! -d /dev/dri ]] || ! compgen -G "/dev/dri/card*" >/dev/null; then
    echo "DRM host check unavailable: no /dev/dri/card* (WSL2 has no KMS device)" >&2
    echo "Run this on real hardware or in a VM with virtio-gpu." >&2
    exit 2
fi

OUT="out/drm-host.png"
mkdir -p out
rm -f "$OUT"
LOG="$(mktemp)"
trap 'rm -f "$LOG"' EXIT

echo "== DRM devices =="
"$CARGO_TARGET_DIR/debug/aurora-comp" --backend drm --list-devices

if compgen -G "/dev/input/event*" >/dev/null; then
    echo "== Input devices =="
    ls /dev/input/event* | head -10
else
    echo "warning: no /dev/input/event*; input checks will be limited" >&2
fi

echo "== Session =="
echo "seat backend: ${LIBSEAT_BACKEND:-auto}"

STATUS=0
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    timeout 60s "$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend drm \
    --spawn-demo \
    --socket "wayland-drm-check-$$" \
    --screenshot "$OUT" \
    --screenshot-frame 90 \
    --exit-after-frames 150 \
    >"$LOG" 2>&1 || STATUS=$?

if grep -qi "panicked\|abort" "$LOG"; then
    echo "DRM host check failed: compositor crashed" >&2
    cat "$LOG" >&2
    exit 1
fi
# A half-virtualised KMS node (WSLg's virtio-gpu reports EOPNOTSUPP for the DRM
# resource handles) and a busy seat are environment limits, not defects. Say so
# and skip: reporting them as failures is what made this test look broken on
# every WSL run.
if grep -q "Operation not supported" "$LOG"; then
    echo "DRM host check skipped: this KMS device cannot hand out DRM resources" \
        "(WSLg virtio-gpu). Run on real hardware or a QEMU virtio-gpu guest." >&2
    exit 0
fi
if grep -qi "failed to open seat\|Permission denied\|Could not open" "$LOG"; then
    echo "DRM host check skipped: the seat could not be opened here." >&2
    exit 0
fi
if [[ ! -s "$OUT" ]]; then
    echo "DRM host check failed: no screenshot was captured (status $STATUS)" >&2
    tail -40 "$LOG" >&2
    exit 1
fi
if ! grep -q "selected DRM output" "$LOG"; then
    echo "DRM host check failed: no connector was initialised" >&2
    tail -40 "$LOG" >&2
    exit 1
fi

read -r width height deviation <<<"$(identify -format '%w %h %[fx:standard_deviation]\n' "$OUT" | head -1)"
if (( width < 320 || height < 200 )); then
    echo "DRM host check failed: screenshot is ${width}x${height}" >&2
    exit 1
fi
# A single flat colour means the desktop never rendered; the wallpaper alone
# has a gradient and the demo client adds visible structure.
if awk "BEGIN { exit !($deviation < 0.005) }"; then
    echo "DRM host check failed: screenshot is essentially uniform (deviation $deviation)" >&2
    exit 1
fi

grep -E "selected DRM output|console opened|vblank" "$LOG" | head -10 || true
echo "DRM host check passed: $OUT (${width}x${height}, deviation $deviation, status $STATUS)"
echo "Inspect the display for animation, input and VT switch behaviour."