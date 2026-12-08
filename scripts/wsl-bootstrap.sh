#!/usr/bin/env bash
# Bootstrap the Aurora build inside a freshly imported Ubuntu 24.04 WSL distro.
#
# Run as root (the default WSL user after `wsl --import`):
#   bash <checkout>/scripts/wsl-bootstrap.sh
#
# It keeps the repository where it is checked out (a /mnt drive is fine for
# incremental builds) but points CARGO_TARGET_DIR at the WSL filesystem,
# because a debug target on a 9p/DrvFs mount is an order of magnitude slower.
set -euo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="${AURORA_WSL_TARGET:-$HOME/aurora-target}"

if [[ "$(id -u)" -ne 0 ]]; then
    echo "run as root (the imported distro defaults to root)" >&2
    exit 1
fi

# Rootfs archives have no /etc/resolv.conf or hosts file; WSL normally writes
# them, but a manually imported rootfs needs this once.
if [[ ! -s /etc/resolv.conf ]]; then
    echo "nameserver 1.1.1.1" >/etc/resolv.conf
fi

# archive.ubuntu.com is slow or unreachable from mainland China and apt hangs
# on the index download instead of failing. Use a mirror when asked; CU and
# TUNA are the usual choices.
if [[ "${AURORA_APT_MIRROR:-}" != "" ]]; then
    cat >/etc/apt/sources.list.d/ubuntu.sources <<EOF
Types: deb
URIs: $AURORA_APT_MIRROR
Suites: noble noble-updates noble-backports
Components: main restricted universe multiverse
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg

Types: deb
URIs: $AURORA_APT_MIRROR
Suites: noble-security
Components: main restricted universe multiverse
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
EOF
    rm -rf /var/lib/apt/lists/*
fi

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends \
    sudo less nano vim-tiny ca-certificates curl git

cd "$REPO"
chmod +x scripts/*.sh scripts/vm/*.sh || true
./scripts/setup-dev.sh

# Rustup can also be pointed at a mirror; the default (static.rust-lang.org)
# is reachable but slow here.
if ! command -v rustc >/dev/null 2>&1; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
        sh -s -- -y --default-toolchain stable --profile minimal -c rustfmt -c clippy
fi

# The measured rust build needs a filesystem Cargo can lock/write cheaply.
mkdir -p "$TARGET"
grep -q "AURORA_WSL_TARGET" "$HOME/.bashrc" 2>/dev/null ||
    printf '\nexport CARGO_TARGET_DIR=%s # AURORA_WSL_TARGET\n' "$TARGET" >>"$HOME/.bashrc"
printf 'export CARGO_TARGET_DIR=%s\n' "$TARGET" >/etc/profile.d/aurora-cargo.sh

echo "bootstrap done; try: export CARGO_TARGET_DIR=$TARGET && just check"
