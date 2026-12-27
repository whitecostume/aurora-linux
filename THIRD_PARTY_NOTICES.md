# Third-party notices and acknowledgments

[简体中文](THIRD_PARTY_NOTICES.zh-CN.md)

Thank you to the projects and maintainers listed below. Aurora is an independent project. Fedora is a trademark of Red Hat, Inc. [Fedora trademark guidelines](https://docs.fedoraproject.org/en-US/legal/trademarks/)

## System and desktop components

| Purpose | Upstream projects |
| --- | --- |
| Fedora Linux 44 base, OCI deployments and rollback | [Fedora bootc image](https://quay.io/repository/fedora/fedora-bootc), [bootc](https://bootc.dev/) |
| System image signature verification and Live ISO distribution as an OCI artifact | [Sigstore Cosign](https://github.com/sigstore/cosign), [ORAS](https://oras.land/) |
| Desktop protocols, X11 application compatibility, and GPU rendering | [Wayland](https://wayland.freedesktop.org/), [Xwayland](https://gitlab.freedesktop.org/xorg/xserver), [Mesa](https://mesa3d.org/) |
| Audio and video, including session management | [PipeWire](https://pipewire.org/), [WirePlumber](https://pipewire.pages.freedesktop.org/wireplumber/) |
| App distribution, sandboxing, and desktop portals | [Flatpak](https://flatpak.org/), [Flathub](https://flathub.org/), [bubblewrap](https://github.com/containers/bubblewrap), [XDG Desktop Portal](https://flatpak.github.io/xdg-desktop-portal/) |
| Chinese input method | [Fcitx 5](https://fcitx-im.org/), [Fcitx 5 Chinese Addons](https://github.com/fcitx/fcitx5-chinese-addons) |

Fedora RPMs, Flatpak apps, and runtimes are distributed under their respective upstream licenses. The Cosign binary in the release image is covered by the license of the bundled Cosign release. [Image package configuration](image/Containerfile) · [Flatpak preinstallation script](scripts/build-local-flatpak-repo.sh) · [Cosign v3.1.6 license](https://github.com/sigstore/cosign/blob/v3.1.6/LICENSE)

The image bundles Rime Ice schemas, dictionaries and Lua scripts (GPL-3.0-only) and the Wanxiang LTS Simplified Chinese Octagram model by amzxyz (CC BY 4.0). The asset fetcher records the exact upstream inputs. [Rime Ice source and license](https://github.com/iDvel/rime-ice/tree/6810e8916d160498620a16fef2135956fecbd485) · [Wanxiang model and license](https://github.com/amzxyz/rime-wanxiang-data) · [Asset fetcher](scripts/fetch-rime-assets.sh)

## Main Rust dependencies

| Dependency | Use in Aurora | License |
| --- | --- | --- |
| [Smithay](https://github.com/Smithay/smithay) | Wayland compositor framework | [MIT](https://crates.io/crates/smithay/0.7.0) |
| [Smithay Client Toolkit](https://github.com/Smithay/client-toolkit) and [wayland-rs](https://github.com/Smithay/wayland-rs) | Wayland client tools and protocol bindings for the shell and apps | [MIT](https://crates.io/crates/smithay-client-toolkit/0.19.2) · [MIT](https://crates.io/crates/wayland-client/0.31.15) |
| [Skia](https://skia.org/) and [rust-skia](https://github.com/rust-skia/rust-skia) | Shared 2D graphics and text layout engine (`libaurora-skia.so.159`) for the shell and client scene tree | [BSD-3-Clause](https://github.com/google/skia/blob/main/LICENSE) · [MIT](https://crates.io/crates/skia-safe/0.159.0) |
| [Alacritty Terminal](https://github.com/alacritty/alacritty) | Terminal emulation for Aurora Terminal | [Apache-2.0](https://crates.io/crates/alacritty_terminal/0.26.0) |
| [PipeWire Rust bindings](https://gitlab.freedesktop.org/pipewire/pipewire-rs) | PipeWire integration | [MIT](https://crates.io/crates/pipewire/0.10.1) |

The Cargo lockfile records workspace dependency versions and sources. [Cargo.lock](Cargo.lock)

## Bundled fonts and artwork

| Bundled font | Upstream project | License |
| --- | --- | --- |
| Inter | [rsms/inter](https://github.com/rsms/inter) | [SIL OFL 1.1](resources/assets/fonts/OFL-Inter.txt) |
| Noto Sans SC | [Google Noto](https://github.com/notofonts/noto-cjk) | [SIL OFL 1.1](resources/assets/fonts/OFL-NotoSansSC.txt) |
| JetBrains Mono | [JetBrains](https://github.com/JetBrains/JetBrainsMono) | [SIL OFL 1.1](resources/assets/fonts/OFL-JetBrainsMono.txt) |

The icons and wallpapers distributed with Aurora are credited as **Aurora Design — whitecostume (CC BY 4.0)**. whitecostume created them with generative AI assistance. The artwork license describes which assets it covers. [Artwork license and attribution](resources/assets/ARTWORK-LICENSE.md)
