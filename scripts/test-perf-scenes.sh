#!/usr/bin/env bash
# Debug comparison workloads. DRM measurements remain in perf-hw.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
export AURORA_PERF_OSD=0 AURORA_PORTAL_AUTO_APPROVE=1
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
export AURORA_ASSET_DIR="$PWD/resources/assets" RUST_LOG=aurora_comp=info
unset DISPLAY WAYLAND_DISPLAY AURORA_XWAYLAND_DISPLAY_FILE
cargo build --quiet --locked -p aurora-comp -p aurora-portal -p aurora-test-client -p aurora-shell
tmp=$(mktemp -d /tmp/aurora-perf-scenes.XXXXXX)
trap 'rm -rf -- "$tmp"' EXIT
stage_scene_binaries "$tmp/bin" aurora-comp aurora-portal aurora-test-client aurora-shell
cc -O2 -Wall -Wextra -o "$tmp/bin/x11-paint" scripts/perf-x11.c -lX11
out="out/perf-scenes/$(date -u +%Y%m%dT%H%M%SZ)-$$"
mkdir -p "$out"
echo "Reports: $out"
export XDG_RUNTIME_DIR="$tmp"
dbus-run-session -- python3 scripts/perf-scenes.py "$tmp" "$out"
