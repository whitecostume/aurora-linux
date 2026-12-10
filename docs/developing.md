# Developer guide

[简体中文](developing.zh-CN.md)

## Set up the development environment

Use Ubuntu 24.04. On Windows, run `wsl -d Ubuntu-24.04` in PowerShell, then run the commands below in WSL2 Bash. Keep the source and Cargo build directories on the WSL Linux filesystem to reduce cross-filesystem I/O.

```bash
git clone https://github.com/whitecostume/aurora-linux.git
cd aurora-linux
bash scripts/setup-dev.sh
source "$HOME/.cargo/env"
export LIBCLANG_PATH=/usr/lib/llvm-18/lib
just check
```

Aurora uses stable Rust with the 2024 edition. If you already have a Rust toolchain, make sure it includes `rustfmt` and `clippy`. Set `LIBCLANG_PATH` for each new terminal session. To store build artifacts outside the source tree, run `export CARGO_TARGET_DIR="$HOME/aurora-target"`.

## Run and test

| Command | Purpose |
| --- | --- |
| `just headless` | Render one frame to `out/frame-headless.png` and exit without a display server. |
| `just run` | Run the compositor in a window on an existing desktop or under WSLg. |
| `just demo-session` | Start the compositor and shell with the launcher in a nested desktop session. |
| `just check` | Check LF line endings, Rust formatting and Clippy warnings, then run the workspace tests. |
| `just shell`, `just files`, `just update` | Run scene tests by feature. See `just --list` for all recipes. |
| `just verify`, `just verify-all` | Run the everyday regression suite or the full pre-release suite, respectively. |

On WSL, run `bash scripts/wsl-test.sh shell` for a single scene in an isolated environment. The `bash scripts/wsl-run.sh check` helper runs `cargo check --workspace --all-targets`. Verify DRM, physical input devices, and GPU-specific rendering on a suitable Linux machine or VM. [Test recipes](https://github.com/whitecostume/aurora-linux/blob/main/justfile) · [CI configuration](https://github.com/whitecostume/aurora-linux/blob/main/.github/workflows/ci.yml)

## Build the OCI image and Live ISO

The OCI image uses `quay.io/fedora/fedora-bootc:44` as its base. After setting up Ubuntu 24.04 for development, install the container and ISO tools. The ISO builder runs as root, so load the image you built as a regular user into root's Podman storage first.

```bash
sudo apt install podman skopeo grub-pc-bin grub-efi-amd64-bin \
  xorriso squashfs-tools mtools dosfstools
just image
podman save -o /tmp/aurora-image.tar ghcr.io/whitecostume/aurora:dev
sudo podman load -i /tmp/aurora-image.tar
sudo ./scripts/build-live-iso.sh
```

The Live ISO is written to `out/iso/aurora-live.iso`. Local builds use packaging assets from the repository and upstream packages from Fedora and Flathub. The official signing credentials are used for releases. [Image build documentation](https://github.com/whitecostume/aurora-linux/blob/main/image/README.md) · [Release guide](https://github.com/whitecostume/aurora-linux/blob/main/docs/release.md)

## Repository layout and contributions

| Path | Responsibility |
| --- | --- |
| `crates/aurora-comp` | Smithay compositor for Wayland outputs, input, and windows. |
| `crates/aurora-shell` and app crates | Separate Wayland clients that draw the shell and app interfaces. |
| `crates/aurora-common`, `crates/aurora-text` | Shared settings, themes, IPC types, and text rendering. |
| `crates/aurora-appd`, `crates/aurora-portal`, `crates/aurora-updated` | App isolation, desktop portals, and system updates. |
| `image/`, `resources/`, `scripts/` | Image and session integration, packaged assets, and build and regression scripts. |

Before opening a pull request, run `just check` and the relevant scene tests and include the results. Read the security model before changing permissions, app isolation, portals, or system updates. For desktop UI changes, check the design references at their reference sizes and include the relevant references and before-and-after screenshots in the pull request. [Security model](https://github.com/whitecostume/aurora-linux/blob/main/docs/security-model.md) · [UI redesign plan](https://github.com/whitecostume/aurora-linux/blob/main/docs/ui-redesign-plan.md) · [Architecture decisions](https://github.com/whitecostume/aurora-linux/tree/main/docs/adr) · [Project status](https://github.com/whitecostume/aurora-linux/blob/main/docs/status.md)

Installation and development docs are reviewed alongside the source and published through the separate GitHub Wiki repository. [Wiki publishing guide](https://github.com/whitecostume/aurora-linux/blob/main/docs/wiki/README.md)
