#!/usr/bin/env bash
# Idempotent development setup for Ubuntu 24.04 (WSL2 or a VM).
set -euo pipefail

if [[ "$(id -u)" -eq 0 ]]; then
    SUDO=""
else
    SUDO="sudo"
fi

$SUDO apt-get update -qq
DEBIAN_FRONTEND=noninteractive $SUDO apt-get install -y -qq \
    build-essential pkg-config cmake clang libclang-dev llvm-dev git curl wget unzip jq just \
    libwayland-dev wayland-protocols libxkbcommon-dev libxkbcommon-x11-dev \
    libdrm-dev libgbm-dev libegl1-mesa-dev libgles2-mesa-dev libgl1-mesa-dev mesa-utils \
    libinput-dev libudev-dev libseat-dev libpixman-1-dev libsystemd-dev \
    libpipewire-0.3-dev libspa-0.2-dev \
    libfontconfig1-dev libfreetype-dev libharfbuzz-dev libxml2-dev \
    libx11-dev libxext-dev libpng-dev libxcb1-dev libxrandr-dev libxi-dev libxcursor-dev \
    libdbus-1-dev libpolkit-gobject-1-dev libglib2.0-dev libsqlite3-dev libflatpak-dev \
    libpam0g-dev \
    libvulkan1 mesa-vulkan-drivers vulkan-tools imagemagick \
    weston foot seatd xwayland x11-apps x11-utils xclip bubblewrap squashfs-tools flatpak gnupg fcitx5 fcitx5-pinyin \
    python3-dbus python3-gi python3-fonttools python3-pil \
    dbus polkitd woff2 shared-mime-info desktop-file-utils xdg-desktop-portal libglib2.0-bin \
    fonts-inter fonts-noto-cjk fonts-noto-color-emoji fonts-jetbrains-mono

if ! command -v rustc >/dev/null 2>&1; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
        sh -s -- -y --default-toolchain stable --profile minimal -c rustfmt -c clippy
fi

# shellcheck disable=SC1091
source "$HOME/.cargo/env"
rustc --version
cargo --version
just --version

printf '\nAurora dev environment ready. Try: just check && just demo\n'
