#!/usr/bin/env bash
# Headless comparison workloads (debug or release via AURORA_PERF_PROFILE).
# Real GPU / DRM measurements remain in perf-hw.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export AURORA_PERF_OSD=0 AURORA_PORTAL_AUTO_APPROVE=1
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
export AURORA_ASSET_DIR="$PWD/resources/assets" RUST_LOG=aurora_comp=info
unset DISPLAY WAYLAND_DISPLAY AURORA_XWAYLAND_DISPLAY_FILE
profile="${AURORA_PERF_PROFILE:-debug}"
build_flags=(--quiet --locked -p aurora-comp --features aurora-comp/test-hooks -p aurora-portal -p aurora-test-client -p aurora-shell)
case "$profile" in
    debug) profile_dir="$CARGO_TARGET_DIR/debug" ;;
    perf)
        build_flags+=(--profile perf -p aurora-appd)
        profile_dir="$CARGO_TARGET_DIR/perf"
        ;;
    release)
        build_flags+=(--release)
        profile_dir="$CARGO_TARGET_DIR/release"
        ;;
    *) echo "Expected AURORA_PERF_PROFILE=debug|perf|release, got '$profile'" >&2; exit 2 ;;
esac
cargo build "${build_flags[@]}"
tmp=$(mktemp -d /tmp/aurora-perf-scenes.XXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
mkdir "$tmp/bin"
for program in aurora-comp aurora-portal aurora-test-client aurora-shell; do
    ln "$profile_dir/$program" "$tmp/bin/$program" 2>/dev/null ||
        cp --reflink=auto "$profile_dir/$program" "$tmp/bin/$program"
done
if [[ "$profile" == perf ]]; then
    # Enforce real Ed25519 manifest verification with a disposable key in the
    # private temp dir (production --release builds only read /etc/aurora).
    mkdir "$tmp/trust"
    od -An -N32 -tx1 /dev/urandom | tr -d ' \n' > "$tmp/trust.seed"
    for name in aurora-shell aurora-portal; do
        "$profile_dir/aurora-appd" sign-trust --key "$tmp/trust.seed" \
            --binary "$tmp/bin/$name" --name "$name" \
            --out "$tmp/trust/$name.trust" \
            --public "$tmp/trust/trust.pub" >/dev/null
    done
    export AURORA_TRUST_REQUIRE=1
    export AURORA_TRUST_DIR="$tmp/trust"
    export AURORA_TRUST_PUBKEY="$tmp/trust/trust.pub"
fi
cc -O2 -Wall -Wextra -o "$tmp/bin/x11-paint" scripts/perf-x11.c -lX11
out="out/perf-scenes/$(date -u +%Y%m%dT%H%M%SZ)-$$"
mkdir -p "$out"
echo "Reports: $out (profile=$profile)"
export XDG_RUNTIME_DIR="$tmp"
export AURORA_PERF_PROFILE="$profile"
dbus-run-session -- python3 scripts/perf-scenes.py "$tmp" "$out"
