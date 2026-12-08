#!/usr/bin/env bash
# DRM backend diagnostics on a machine without /dev/dri (WSL2, CI).
#
# The compositor must exit with a clear error instead of panicking, and the
# device lister must report that no KMS device exists. On a machine with DRM
# devices this test defers to `just drm-host`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp

if [[ -d /dev/dri ]] && compgen -G "/dev/dri/card*" >/dev/null; then
    echo "DRM diagnostics test skipped: KMS device present (run 'just drm-host')"
    exit 0
fi

LOG="$(mktemp)"
trap 'rm -f "$LOG"' EXIT

timeout 10s "$CARGO_TARGET_DIR/debug/aurora-comp" --backend drm --list-devices >"$LOG" 2>&1 \
    || {
        echo "DRM diagnostics test failed: --list-devices exited non-zero" >&2
        cat "$LOG" >&2
        exit 1
    }
if ! grep -qi "no DRM devices found" "$LOG"; then
    echo "DRM diagnostics test failed: unexpected device list" >&2
    cat "$LOG" >&2
    exit 1
fi

set +e
timeout 10s "$CARGO_TARGET_DIR/debug/aurora-comp" --backend drm >"$LOG" 2>&1
STATUS=$?
set -e
if [[ "$STATUS" -eq 0 ]]; then
    echo "DRM diagnostics test failed: backend started without a KMS device" >&2
    cat "$LOG" >&2
    exit 1
fi
if [[ "$STATUS" -eq 124 ]]; then
    echo "DRM diagnostics test failed: backend hung without a KMS device" >&2
    cat "$LOG" >&2
    exit 1
fi
if grep -qi "panicked\|abort" "$LOG"; then
    echo "DRM diagnostics test failed: backend crashed instead of reporting an error" >&2
    cat "$LOG" >&2
    exit 1
fi
if ! grep -qi "no DRM device\|libseat\|no connected DRM connector\|EGL" "$LOG"; then
    echo "DRM diagnostics test failed: error message is not actionable" >&2
    cat "$LOG" >&2
    exit 1
fi

echo "DRM diagnostics test passed: graceful failure without /dev/dri"
cat "$LOG"