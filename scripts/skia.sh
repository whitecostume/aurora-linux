#!/usr/bin/env bash
# Only the fetch step needs network access. Check the cache on every use,
# including restored CI caches and builds with a warm Cargo target directory.
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-unknown-linux-gnu
version=0.159.0
soname_ver="${version#*.}"
soname_ver="${soname_ver%%.*}"
soname="libaurora-skia.so.${soname_ver}"
archive=skia-binaries-3efd44b091e3bab76a56-x86_64-unknown-linux-gnu-egl-ganesh-gl-jpegd-jpege-pdf-svg-textlayout-wayland-x11.tar.gz
digest=133efb864f0ff0e30c489c65b5f665ff2ff0a33d395ba4eebfeac52835567ce7
dir="${AURORA_SKIA_CACHE:-$PWD/out/skia}"
shared_dir="${AURORA_SKIA_SHARED_DIR:-$PWD/out/skia-shared}"

if [[ "${1:-}" == soname ]]; then
    printf '%s\n' "$soname"
    exit 0
fi

[[ $(rustc -vV | sed -n 's/^host: //p') == "$target" ]] || {
    echo "The pinned Skia archive requires $target" >&2
    exit 1
}
mkdir -p "$dir"
file="$(cd "$dir" && pwd)/$archive"
verify() {
    printf '%s  %s\n' "$digest" "$1" | sha256sum --check - >&2
}

build_shared_artifacts() {
    local force="${1:-0}"
    mkdir -p "$shared_dir"
    shared_dir="$(cd "$shared_dir" && pwd)"
    local promote_sha stamp
    promote_sha="$(sha256sum scripts/skia-promote-exports.py | awk '{print $1}')"
    stamp="$digest $promote_sha $soname"
    if [[ $force != 1 && -f "$shared_dir/.stamp" && "$(cat "$shared_dir/.stamp")" == "$stamp" \
        && -f "$shared_dir/$soname" && -L "$shared_dir/libaurora-skia.so" \
        && -f "$shared_dir/skia-binaries-stub.tar.gz" && -f "$shared_dir/LICENSE_SKIA" ]]; then
        return 0
    fi

    # The upstream static archives overlap on third-party harfbuzz objects and
    # mark C++ Skia symbols STV_HIDDEN. Promote only the symbols declared in
    # bindings.rs in temporary unpacked copies and link with -Wl,-Bsymbolic so
    # internal PC-relative calls stay local while Rust clients resolve both C_*
    # and direct C++ Skia entry points dynamically.
    local tmp d so
    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' RETURN
    tar -xzf "$file" -C "$tmp"
    d="$tmp/skia-binaries"
    python3 scripts/skia-promote-exports.py "$d" "$tmp/undef.rsp" >&2
    so="$tmp/$soname"
    g++ -shared -Wl,-z,defs -Wl,-Bsymbolic "-Wl,-soname,$soname" -o "$so" \
        "@$tmp/undef.rsp" \
        -Wl,--whole-archive "$d/libskia-bindings.a" -Wl,--no-whole-archive \
        -Wl,--start-group "$d"/lib{skia,skparagraph,skresources,skshaper,skunicode_core,skunicode_icu,svg}.a -Wl,--end-group \
        -lfontconfig -lfreetype -lEGL -lGL -lwayland-client -lX11 -ldl -pthread -lz
    readelf -d "$so" | grep -q "Library soname: \[$soname\]"
    ldd -r "$so" >"$tmp/dependencies.txt" 2>&1
    if grep -E 'undefined symbol|not found' "$tmp/dependencies.txt"; then exit 1; fi
    nm -D --defined-only "$so" >"$tmp/exports.txt"
    grep -w C_SkSurfaces_WrapPixels "$tmp/exports.txt" >/dev/null
    grep -w C_SkFontMgr_NewCustomEmpty "$tmp/exports.txt" >/dev/null
    grep -q '_ZN8SkCanvas8drawRectERK6SkRectRK7SkPaint' "$tmp/exports.txt"

    # Build a stub archive tarball (exact bindings.rs + empty .a stubs) so
    # Cargo links real Rust binaries dynamically against libaurora-skia.so.159
    # without bundling static Skia archives into libskia_bindings.rlib.
    mkdir -p "$tmp/stub/skia-binaries"
    cp "$d/bindings.rs" "$d/key.txt" "$d/tag.txt" "$d/LICENSE_SKIA" "$tmp/stub/skia-binaries/"
    for a in "$d"/*.a; do
        ar crs "$tmp/stub/skia-binaries/$(basename "$a")"
    done
    tar -czf "$tmp/skia-binaries-stub.tar.gz" -C "$tmp/stub" skia-binaries

    cp "$so" "$tmp/dependencies.txt" "$tmp/exports.txt" "$d/LICENSE_SKIA" "$tmp/skia-binaries-stub.tar.gz" "$shared_dir/"
    ln -sf "$soname" "$shared_dir/libaurora-skia.so"
    printf '%s\n' "$stamp" >"$shared_dir/.stamp"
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
    ensure-shared|check|perf|present|shared|clock|ribbon|launcher|shell) ;;
    *) echo "usage: $0 soname|fetch|ensure-shared|check|perf|present|shared|clock|ribbon|launcher|shell" >&2; exit 2 ;;
esac
[[ -f $file ]] || { echo "Run just skia-fetch first" >&2; exit 1; }
verify "$file"
unset SKIA_SOURCE_DIR SKIA_LIBRARY_SEARCH_PATH FORCE_SKIA_BUILD FORCE_SKIA_BINARIES_DOWNLOAD AURORA_SKIA_STATIC

if [[ $1 == ensure-shared ]]; then
    build_shared_artifacts 0
    exit 0
fi

if [[ $1 == shared ]]; then
    build_shared_artifacts 1
    out_dir="$shared_dir"
    tmp=$(mktemp -d)
    trap 'rm -rf -- "$tmp"' EXIT

    # Verify C-level dynamic linking, SONAME matching and runtime symbol call.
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
    gcc -O2 "$tmp/probe.c" -L"$out_dir" -laurora-skia -ldl "-Wl,-rpath,$out_dir" -o "$tmp/skia-dyn-probe"
    readelf -d "$tmp/skia-dyn-probe" | grep -q "Shared library: \[$soname\]"
    "$tmp/skia-dyn-probe" | tee "$out_dir/runtime.txt"
    grep -q 'dynamic-skia ok' "$out_dir/runtime.txt"

    export AURORA_SKIA_SHARED_DIR="$out_dir"
    export SKIA_BINARIES_URL="file://$out_dir/skia-binaries-stub.tar.gz"
    cargo test --frozen --release --target "$target" -p aurora-scene --features skia --lib
    cargo build --frozen --release --target "$target" -p aurora-shell
    dyn_shell="${CARGO_TARGET_DIR:-$PWD/target}/$target/release/aurora-shell"
    readelf -d "$dyn_shell" | grep -q "Shared library: \[$soname\]"
    ldd -r "$dyn_shell" >"$tmp/shell-dyn-deps.txt" 2>&1
    if grep -E 'undefined symbol|not found' "$tmp/shell-dyn-deps.txt"; then
        cat "$tmp/shell-dyn-deps.txt" >&2
        exit 1
    fi
    cp "$dyn_shell" "$out_dir/aurora-shell"
    mkdir -p out/skia-shell
    cp "$dyn_shell" out/skia-shell/

    # Build a static-Skia aurora-shell in an isolated target dir for an exact
    # stripped image-size comparison matching scripts/build-image.sh.
    static_target="${CARGO_TARGET_DIR:-$PWD/target}-skia-static"
    (
        export CARGO_TARGET_DIR="$static_target"
        export AURORA_SKIA_STATIC=1
        export SKIA_BINARIES_URL="file://$file"
        cargo build --frozen --release --target "$target" -p aurora-shell
    )
    static_shell="$static_target/$target/release/aurora-shell"
    if readelf -d "$static_shell" | grep -q "Shared library: \[$soname\]"; then
        echo "static comparison binary unexpectedly linked $soname" >&2
        exit 1
    fi

    strip --strip-all "$static_shell" -o "$tmp/shell.static.stripped"
    strip --strip-all "$dyn_shell" -o "$tmp/shell.dyn.stripped"
    strip --strip-unneeded "$out_dir/$soname" -o "$tmp/skia.so.stripped"

    python3 - "$out_dir/size-report.json" "$soname" \
        "$static_shell" "$tmp/shell.static.stripped" \
        "$dyn_shell" "$tmp/shell.dyn.stripped" \
        "$out_dir/$soname" "$tmp/skia.so.stripped" \
        "$(wc -l < "$out_dir/exports.txt")" <<'PY'
import json, os, sys
(
    out_path, soname,
    static_u, static_s,
    dyn_u, dyn_s,
    so_u, so_s,
    exports_n,
) = sys.argv[1:]
ss, ds, sos = map(os.path.getsize, (static_s, dyn_s, so_s))
saved_per_bin = ss - ds
ui_bins = 14
static_extra_14 = saved_per_bin * ui_bins
shared_total_14 = sos
report = {
    "soname": soname,
    "exported_symbols": int(exports_n),
    "unstripped_bytes": {
        "aurora_shell_static_skia": os.path.getsize(static_u),
        "aurora_shell_dynamic_skia": os.path.getsize(dyn_u),
        "libaurora_skia_so": os.path.getsize(so_u),
    },
    "stripped_bytes": {
        "aurora_shell_static_skia": ss,
        "aurora_shell_dynamic_skia": ds,
        "libaurora_skia_so": sos,
    },
    "per_binary_stripped_savings_bytes": saved_per_bin,
    "break_even_binaries": round(sos / saved_per_bin, 2),
    "projected_14_ui_binaries_stripped_skia_bytes": {
        "static_skia_duplicated": static_extra_14,
        "shared_libaurora_skia": shared_total_14,
        "savings_bytes": static_extra_14 - shared_total_14,
        "savings_pct": round((static_extra_14 - shared_total_14) * 100.0 / static_extra_14, 1),
    },
}
with open(out_path, "w", encoding="utf-8") as f:
    json.dump(report, f, indent=2)
    f.write("\n")
print(json.dumps(report, indent=2))
PY
    stat -c '%n %s bytes' "$out_dir/$soname"
    exit 0
fi

build_shared_artifacts 0
export AURORA_SKIA_SHARED_DIR="$shared_dir"
export SKIA_BINARIES_URL="file://$shared_dir/skia-binaries-stub.tar.gz"
args=(--frozen --release --target "$target" -p aurora-scene)

if [[ $1 == shell ]]; then
    shell_args=(--frozen --release --target "$target" -p aurora-shell)
    cargo clippy "${shell_args[@]}" --all-targets -- -D warnings
    cargo build "${shell_args[@]}"
    built="${CARGO_TARGET_DIR:-$PWD/target}/$target/release/aurora-shell"
    readelf -d "$built" | grep -q "Shared library: \[$soname\]"
    # Keep the non-fixture binary available after the ribbon scene rebuilds.
    mkdir -p out/skia-shell
    cp "$built" out/skia-shell/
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
        cargo build --frozen -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-ime -p aurora-test-client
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
