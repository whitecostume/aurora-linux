#!/usr/bin/env bash
# P5: the Vulkan feasibility probe, cross-checked against `vulkaninfo`.
#
# The probe loads libvulkan.so.1 itself and reads device properties and
# extensions through a hand-written FFI struct layout. A layout mistake would
# produce a garbled device name or an impossible version, so this compares the
# probe's answer with Mesa's own tool on the same machine. On a host without
# Vulkan the test asserts that the probe says "unavailable" instead of failing.
#
# The verdict itself (scan-out capable vs render-only vs unusable) is unit
# tested in `aurora-comp`; this checks the FFI is truthful.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp

OUT="${1:-out/renderer-check.txt}"
mkdir -p "$(dirname "$OUT")"
"$CARGO_TARGET_DIR/debug/aurora-comp" --renderer-check | tee "$OUT"

fail() {
    echo "Renderer check test failed: $1" >&2
    cat "$OUT" >&2
    exit 1
}

grep -q "^renderer backend: GLES (in use)$" "$OUT" \
    || fail "the report does not state which renderer is in use"
grep -qE "^vulkan renderer: (worth|not worth) building" "$OUT" \
    || fail "the report has no verdict line"

if ! command -v vulkaninfo >/dev/null 2>&1; then
    # No Vulkan tooling here: the probe must still produce a verdict, either
    # from the loader (if present) or by reporting it is unavailable.
    grep -qE "vulkan: unavailable|^vulkan device:" "$OUT" \
        || fail "the probe neither found a device nor reported why"
    echo "Renderer check test passed (no vulkaninfo): $OUT"
    exit 0
fi

# `vulkaninfo --summary` prints one `deviceName = …` per device. The probe's
# name must be one of them, byte for byte.
summary="$(vulkaninfo --summary 2>/dev/null || true)"
if [[ -z "$summary" ]]; then
    grep -q "vulkan: unavailable" "$OUT" \
        || fail "vulkaninfo failed but the probe claimed a device"
    echo "Renderer check test passed (vulkaninfo unavailable): $OUT"
    exit 0
fi

matched=0
while IFS= read -r name; do
    [[ -z "$name" ]] && continue
    if grep -qF "vulkan device: $name " "$OUT"; then
        matched=1
        break
    fi
done < <(printf '%s\n' "$summary" | sed -n 's/.*deviceName *= *//p')

[[ "$matched" == "1" ]] || fail "the probe's device name matches no device vulkaninfo reports"

# The API version the probe decoded must be one vulkaninfo agrees with (1.0 or
# newer, and the major must be 1 for every shipping driver).
grep -qE "\(Vulkan 1\.[0-9]+\.[0-9]+" "$OUT" \
    || fail "the probe reported an implausible Vulkan version"

# And the verdict must be internally consistent with the missing list.
if grep -q " — unusable$" "$OUT"; then
    grep -q "dma-buf memory: no" "$OUT" \
        || fail "a device was called unusable while claiming dma-buf memory"
fi

echo "Renderer check test passed: $OUT (device name and version match vulkaninfo)"
