#!/usr/bin/env bash
# Shared helper to prepare and export the verified libaurora-skia.so.<N>
# dynamic-link environment for workspace builds and integration tests.
aurora_skia_env() {
    local root="${1:?pass workspace root}"
    local shared="${AURORA_SKIA_SHARED_DIR:-$root/out/skia-shared}"
    bash "$root/scripts/skia.sh" ensure-shared
    shared="$(cd "$shared" && pwd)"
    export AURORA_SKIA_SHARED_DIR="$shared"
    export SKIA_BINARIES_URL="file://$shared/skia-binaries-stub.tar.gz"
}

# The greeter uses aurora-lock. Keep the list independent of the manifest
# so omitting a graphical binary from the image also fails staging.
aurora_check_skia_clients() {
    local bin_dir="${1:?pass binary directory}" soname="${2:?pass Skia SONAME}"
    local mode="${3:?pass debug or release}" binary dynamic
    for binary in aurora-{comp,shell,settings,files,store,term,editor,calendar,lock,polkit-agent,installer,firstrun,app-installer,picker}; do
        dynamic=$(LC_ALL=C readelf -d "$bin_dir/$binary") || return 1
        if ! grep -Fq "Shared library: [$soname]" <<<"$dynamic"; then
            echo "$binary does not link $soname" >&2
            return 1
        fi
        # Debug binaries have the development library directory in RUNPATH.
        if [[ "$mode" == release ]] && ! grep -Fq 'Library runpath: [$ORIGIN/../lib/aurora]' <<<"$dynamic"; then
            echo "$binary has unexpected RUNPATH" >&2
            grep -E 'RUNPATH|RPATH' <<<"$dynamic" >&2 || true
            return 1
        fi
    done
}
