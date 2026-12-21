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

version=159.0.8154.112
sha=698e182d4e1144476a76e1453057a7cd8b4a5532270ff8813942df620b02a802
probe_cache="$PWD/out/reference/skia-probe-$version/chrome-headless-shell-linux64.zip"
out="$PWD/out/reference/skia-launcher-$version"
mkdir -p "$out" "$(dirname "$probe_cache")"
tmp=$(mktemp -d /tmp/aurora-launcher-ref.XXXXXX)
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

[[ -f out/skia-launcher/dark.png && -f out/skia-launcher/dark-scene.json ]] || {
    echo "Run 'just skia-launcher' first to generate out/skia-launcher/*" >&2
    exit 1
}

python3 scripts/compare-launcher.py "$DESIGN" "$fonts_dir" "$chrome" "$out" "$PWD/out/skia-launcher"
