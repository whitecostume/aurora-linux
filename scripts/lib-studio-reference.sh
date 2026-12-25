#!/usr/bin/env bash
# Source after setting reference to a stable name for this capture.
version=159.0.8154.112
sha=698e182d4e1144476a76e1453057a7cd8b4a5532270ff8813942df620b02a802
probe_cache="$PWD/out/reference/skia-probe-$version/chrome-headless-shell-linux64.zip"
out="$PWD/out/reference/$reference-$version"
mkdir -p "$out" "$(dirname "$probe_cache")"
tmp=$(mktemp -d /tmp/aurora-studio-ref.XXXXXX)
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
