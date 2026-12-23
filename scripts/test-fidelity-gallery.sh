#!/usr/bin/env bash
# Stage 2.7 Component Gallery + Settings/States in-place Chromium reference
# fidelity suite (development-plan.md §4 / Round 4).
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-design.sh
source scripts/lib-skia.sh

DESIGN="$(design_dir)" || {
    design_dir_hint
    exit 1
}

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
aurora_skia_env "$PWD"

version=159.0.8154.112
sha=698e182d4e1144476a76e1453057a7cd8b4a5532270ff8813942df620b02a802
probe_cache="$PWD/out/reference/skia-probe-$version/chrome-headless-shell-linux64.zip"
out="$PWD/out/reference/fidelity-gallery-$version"
mkdir -p "$out" "$(dirname "$probe_cache")"
tmp=$(mktemp -d /tmp/aurora-fidelity-gallery.XXXXXX)
trap 'rm -rf -- "$tmp"' EXIT

verify() { printf '%s  %s\n' "$sha" "$1" | sha256sum -c -; }
if [[ ! -f $probe_cache ]]; then
    curl --proto '=https' -fLsS --retry 3 -o "$tmp/shell.zip" \
        "https://storage.googleapis.com/chrome-for-testing-public/$version/linux64/chrome-headless-shell-linux64.zip"
    verify "$tmp/shell.zip"
    mv "$tmp/shell.zip" "$probe_cache"
fi
verify "$probe_cache"
unzip -q "$probe_cache" -d "$tmp"
chrome="$tmp/chrome-headless-shell-linux64/chrome-headless-shell"
"$chrome" --version | tee "$out/version.txt"

bash scripts/install-assets.sh --destdir "$tmp" --only fonts >/dev/null
fonts_dir="$tmp/usr/share/fonts/aurora"

cargo build --quiet -p aurora-scene --features skia --example fidelity-gallery
"$CARGO_TARGET_DIR/debug/examples/fidelity-gallery" "$fonts_dir" "$out"

python3 scripts/fidelity-gallery.py "$DESIGN" "$fonts_dir" "$chrome" "$out"
echo "Fidelity gallery passed: 10/10 components across dark/light x 1x/1.25x/1.5x/2x"
