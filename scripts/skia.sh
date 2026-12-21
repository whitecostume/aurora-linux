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
    printf '%s  %s\n' "$digest" "$1" | sha256sum --check - >&2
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
    check|perf|present|shared|clock|ribbon|launcher|shell) ;;
    *) echo "usage: $0 fetch|check|perf|present|shared|clock|ribbon|launcher|shell" >&2; exit 2 ;;
esac
[[ -f $file ]] || { echo "Run just skia-fetch first" >&2; exit 1; }
verify "$file"
unset SKIA_SOURCE_DIR SKIA_LIBRARY_SEARCH_PATH FORCE_SKIA_BUILD FORCE_SKIA_BINARIES_DOWNLOAD
export SKIA_BINARIES_URL="file://$file"
args=(--frozen --release --target "$target" -p aurora-scene)
if [[ $1 == shell ]]; then
    shell_args=(--frozen --release --target "$target" -p aurora-shell --features skia-ribbon)
    cargo clippy "${shell_args[@]}" --all-targets -- -D warnings
    cargo build "${shell_args[@]}"
    # Keep the non-fixture binary available after the ribbon scene rebuilds.
    mkdir -p out/skia-shell
    cp "${CARGO_TARGET_DIR:-$PWD/target}/$target/release/aurora-shell" out/skia-shell/
elif [[ $1 == clock || $1 == ribbon || $1 == launcher ]]; then
    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT
    bash scripts/install-assets.sh --destdir "$tmp" --only fonts
    export AURORA_TEST_FONT_DIR="$tmp/usr/share/fonts/aurora"
    export AURORA_CLOCK_REPORT="$PWD/out/skia-clock"
    clock_args=(--frozen --release --target "$target" -p aurora-shell --features skia-clock-test)
    cargo clippy "${clock_args[@]}" --tests -- -D warnings
    if [[ $1 == clock ]]; then
        cargo test "${clock_args[@]}" skia_clock_migration -- --nocapture
    else
        cargo build --frozen -p aurora-comp -p aurora-shell -p aurora-ime -p aurora-test-client
        cargo build "${clock_args[@]}"
        # Cargo may relink the same target with the production feature set
        # while the scene stages its assets. Pin the tested executable now.
        cp "${CARGO_TARGET_DIR:-$PWD/target}/$target/release/aurora-shell" "$tmp/aurora-shell"
        if [[ ${AURORA_SKIA_FCITX:-0} == 1 ]]; then
            cargo build --frozen -p aurora-appd
        fi
        if [[ $1 == launcher ]]; then
            bash scripts/test-skia-launcher.sh "$tmp/aurora-shell"
        else
            bash scripts/test-skia-ribbon.sh "$tmp/aurora-shell"
        fi
    fi
elif [[ $1 == shared ]]; then
    # The archives contain overlapping third-party objects. Export all
    # binding entry points but let the linker select their dependencies.
    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT
    tar -xzf "$file" -C "$tmp"
    d="$tmp/skia-binaries"
    so="$tmp/libaurora-skia.so.159"
    g++ -shared -Wl,-z,defs -Wl,-soname,libaurora-skia.so.159 -o "$so" \
        -Wl,--whole-archive "$d/libskia-bindings.a" -Wl,--no-whole-archive \
        -Wl,--start-group "$d"/lib{skia,skparagraph,skresources,skshaper,skunicode_core,skunicode_icu,svg}.a -Wl,--end-group \
        -lfontconfig -lfreetype -lEGL -lGL -lwayland-client -lX11 -ldl -pthread -lz
    ldd -r "$so" >"$tmp/dependencies.txt" 2>&1
    if grep -E 'undefined symbol|not found' "$tmp/dependencies.txt"; then exit 1; fi
    nm -D --defined-only "$so" >"$tmp/exports.txt"
    grep -w C_SkSurfaces_WrapPixels "$tmp/exports.txt"
    grep -w C_SkFontMgr_NewCustomEmpty "$tmp/exports.txt"
    # Verify real dynamic linking, SONAME matching and runtime symbol execution.
    ln -sf libaurora-skia.so.159 "$tmp/libaurora-skia.so"
    cat >"$tmp/probe.c" <<'EOF'
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdint.h>
extern void *C_SkFontMgr_NewCustomEmpty(void);
extern void C_SkRefCntBase_unref(const void *);
int main(void) {
    void *mgr = C_SkFontMgr_NewCustomEmpty();
    if (!mgr) { fprintf(stderr, "null SkFontMgr\n"); return 1; }
    C_SkRefCntBase_unref(mgr);
    Dl_info info;
    if (!dladdr((void *)C_SkFontMgr_NewCustomEmpty, &info) || !info.dli_fname) {
        fprintf(stderr, "dladdr failed\n");
        return 2;
    }
    printf("dynamic-skia ok soname=%s\n", info.dli_fname);
    return 0;
}
EOF
    gcc -O2 "$tmp/probe.c" -L"$tmp" -laurora-skia -ldl -Wl,-rpath,'$ORIGIN' -o "$tmp/skia-dyn-probe"
    readelf -d "$tmp/skia-dyn-probe" | grep -q 'Shared library: \[libaurora-skia\.so\.159\]'
    "$tmp/skia-dyn-probe" | tee "$tmp/runtime.txt"
    grep -q 'dynamic-skia ok' "$tmp/runtime.txt"
    mkdir -p out/skia-shared
    cp "$so" "$tmp/dependencies.txt" "$tmp/exports.txt" "$tmp/runtime.txt" out/skia-shared/
    stat -c '%n %s bytes' out/skia-shared/libaurora-skia.so.159
elif [[ $1 == present ]]; then
    cargo build "${args[@]}" --features present --bin aurora-skia-probe
    bash scripts/test-skia-present.sh
elif [[ $1 == perf ]]; then
    rounds="${AURORA_PERF_ROUNDS:-5}"
    [[ $rounds =~ ^[1-9][0-9]?$|^100$ ]] || { echo "Expected 1..100 rounds" >&2; exit 2; }
    out="out/perf-skia/$(date -u +%Y%m%dT%H%M%SZ)-$$"
    mkdir -p "$out"
    echo "Reports: $out" >&2
    for ((i=1; i<=rounds; ++i)); do
        cargo run "${args[@]}" --features skia --example raster-perf >"$out/$i.json"
    done
    jq -s '
        def median: sort | length as $n
            | (.[($n / 2 | floor)] + .[(($n - 1) / 2 | floor)]) / 2;
        {backend: .[0].backend, rounds: length, warmup: .[0].warmup,
         medians: ([.[].samples[]] | group_by(.scale_120, .scene)
            | map({scale_120: .[0].scale_120, scene: .[0].scene, frames: .[0].frames,
                   render_ms: {p50: (map(.render_ms.p50) | median),
                               p95: (map(.render_ms.p95) | median),
                               p99: (map(.render_ms.p99) | median)}}))}
    ' "$out"/[0-9]*.json | tee "$out/results.json"
else
    cargo clippy "${args[@]}" --features present --all-targets -- -D warnings
    cargo test "${args[@]}" --features present
fi
