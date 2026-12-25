#!/usr/bin/env bash
# Capture Linux Chromium reference PNGs and DOM bounding boxes directly from
# the in-place Aurora Studio design checkout (never copied into the repo) and
# compare geometry + CIEDE2000 color delta against `out/skia-launcher/`.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-design.sh

DESIGN="$(design_dir)" || {
    design_dir_hint
    exit 1
}

reference=skia-launcher
source scripts/lib-studio-reference.sh

[[ -f out/skia-launcher/dark.png && -f out/skia-launcher/dark-scene.json ]] || {
    echo "Run 'just skia-launcher' first to generate out/skia-launcher/*" >&2
    exit 1
}

python3 scripts/compare-launcher.py "$DESIGN" "$fonts_dir" "$chrome" "$out" "$PWD/out/skia-launcher"
