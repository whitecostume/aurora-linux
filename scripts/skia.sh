#!/usr/bin/env bash
# Only the fetch step needs network access. Check the cache on every use,
# including restored CI caches and builds with a warm Cargo target directory.
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-unknown-linux-gnu
version=0.159.0
archive=skia-binaries-3efd44b091e3bab76a56-x86_64-unknown-linux-gnu-egl-ganesh-gl-jpegd-jpege-pdf-svg-textlayout-wayland-x11.tar.gz
digest=133efb864f0ff0e30c489c65b5f665ff2ff0a33d395ba4eebfeac52835567ce7
dir="${AURORA_SKIA_CACHE:-$PWD/out/skia}"
[[ $(rustc -vV | sed -n 's/^host: //p') == "$target" ]] || {
    echo "The pinned Skia archive requires $target" >&2
    exit 1
}
mkdir -p "$dir"
file="$(cd "$dir" && pwd)/$archive"
verify() {
    printf '%s  %s\n' "$digest" "$1" | sha256sum --check -
}
case "${1:-}" in
    fetch)
        if [[ ! -f $file ]]; then
            tmp=$(mktemp "$dir/.download.XXXXXX")
            trap 'rm -f -- "$tmp"' EXIT
            curl --fail --location --proto '=https' --retry 3 \
                "https://github.com/rust-skia/skia-binaries/releases/download/$version/$archive" -o "$tmp"
            verify "$tmp"
            mv "$tmp" "$file"
        fi
        verify "$file"
        cargo fetch --locked --target "$target"
        exit 0 ;;
    check|perf) ;;
    *) echo "usage: $0 fetch|check|perf" >&2; exit 2 ;;
esac
[[ -f $file ]] || { echo "Run just skia-fetch first" >&2; exit 1; }
verify "$file"
unset SKIA_SOURCE_DIR SKIA_LIBRARY_SEARCH_PATH FORCE_SKIA_BUILD FORCE_SKIA_BINARIES_DOWNLOAD
export SKIA_BINARIES_URL="file://$file"
args=(--frozen --release --target "$target" -p aurora-scene --features skia)
if [[ $1 == perf ]]; then
    cargo run "${args[@]}" --example raster-perf
else
    cargo clippy "${args[@]}" --all-targets -- -D warnings
    cargo test "${args[@]}"
fi
