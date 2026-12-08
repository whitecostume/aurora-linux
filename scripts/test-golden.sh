#!/usr/bin/env bash
# Render the deterministic SSD scene and compare it with the golden baseline.
#
# The baseline is renderer-specific (llvmpipe here); regenerate it with
# `AURORA_GOLDEN_UPDATE=1 scripts/test-golden.sh`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BASELINE="tests/golden/frame-ssd.png"
ACTUAL="out/golden-actual.png"
mkdir -p tests/golden

"$ROOT/scripts/test-ssd.sh" "$ACTUAL"

if [[ ! -f "$BASELINE" || "${AURORA_GOLDEN_UPDATE:-0}" == "1" ]]; then
    cp "$ACTUAL" "$BASELINE"
    echo "Golden baseline written: $BASELINE"
    exit 0
fi

if command -v compare >/dev/null 2>&1; then
    set +e
    DIFF=$(compare -metric AE "$ACTUAL" "$BASELINE" null: 2>&1)
    STATUS=$?
    set -e
    if [[ "$STATUS" -ne 0 || "$DIFF" != "0" ]]; then
        echo "Golden mismatch: $DIFF pixels differ" >&2
        echo "actual:   $ACTUAL" >&2
        echo "baseline: $BASELINE" >&2
        exit 1
    fi
else
    if ! cmp -s "$ACTUAL" "$BASELINE"; then
        echo "Golden mismatch (install imagemagick for pixel metrics)" >&2
        exit 1
    fi
fi

echo "Golden test passed: $BASELINE"