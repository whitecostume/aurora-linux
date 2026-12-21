#!/usr/bin/env bash
# Environment verification + build driver. Run inside the WSL distro.
set -uo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/aurora-target}"
REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=scripts/lib-skia.sh
source "$REPO/scripts/lib-skia.sh"

case "${1:-env}" in
env)
    echo "=== rust ==="
    cargo --version
    rustc --version
    cargo fmt --version 2>/dev/null || echo "no rustfmt"
    cargo clippy --version 2>/dev/null || echo "no clippy"
    echo "=== packages ==="
    for p in libwayland-dev libegl1-mesa-dev libdrm-dev libpam0g-dev libseat-dev \
        libinput-dev libxkbcommon-dev libgbm-dev just imagemagick xwayland gcc; do
        if dpkg -s "$p" 2>/dev/null | grep -q '^Status: install ok installed'; then
            echo "$p OK"
        else
            echo "$p MISSING"
        fi
    done
    echo "=== pkg-config ==="
    for m in wayland-client egl glesv2 libdrm gbm libseat libinput xkbcommon libudev; do
        v=$(pkg-config --modversion "$m" 2>/dev/null)
        echo "$m ${v:-(missing)}"
    done
    ;;
check)
    aurora_skia_env "$REPO"
    cd "$REPO"
    echo "=== cargo check (workspace, all targets) ==="
    cargo check --workspace --all-targets 2>&1 | tail -80
    ;;
check-comp)
    cd "$REPO"
    cargo check -p aurora-comp --all-targets 2>&1 | tail -80
    ;;
clippy)
    aurora_skia_env "$REPO"
    cd "$REPO"
    cargo clippy --workspace --all-targets -- -D warnings 2>&1 | tail -80
    ;;
test)
    aurora_skia_env "$REPO"
    cd "$REPO"
    cargo test --workspace 2>&1 | tail -60
    ;;
just)
    shift
    cd "$REPO"
    just "$@" 2>&1 | tail -80
    ;;
*)
    echo "usage: $0 {env|check|check-comp|clippy|test|just <recipe>}" >&2
    exit 2
    ;;
esac
