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
