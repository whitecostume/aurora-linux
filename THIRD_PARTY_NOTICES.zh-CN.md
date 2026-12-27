# 第三方组件与鸣谢

[English](THIRD_PARTY_NOTICES.md)

感谢以下项目及其维护者。Aurora 是独立项目。Fedora 是 Red Hat, Inc. 的商标。 [Fedora 商标指南](https://docs.fedoraproject.org/en-US/legal/trademarks/)

## 系统与桌面组件

| 用途 | 上游 |
| --- | --- |
| Fedora Linux 44 系统底座、OCI 部署与回滚 | [Fedora bootc 镜像](https://quay.io/repository/fedora/fedora-bootc)、[bootc](https://bootc.dev/) |
| 系统镜像签名验证、Live ISO 的 OCI 分发 | [Sigstore Cosign](https://github.com/sigstore/cosign)、[ORAS](https://oras.land/) |
| 桌面协议、X11 应用兼容和 GPU 渲染 | [Wayland](https://wayland.freedesktop.org/)、[Xwayland](https://gitlab.freedesktop.org/xorg/xserver)、[Mesa](https://mesa3d.org/) |
| 音视频与会话管理 | [PipeWire](https://pipewire.org/)、[WirePlumber](https://pipewire.pages.freedesktop.org/wireplumber/) |
| 应用分发、沙箱与桌面门户 | [Flatpak](https://flatpak.org/)、[Flathub](https://flathub.org/)、[bubblewrap](https://github.com/containers/bubblewrap)、[XDG Desktop Portal](https://flatpak.github.io/xdg-desktop-portal/) |
| 中文输入法 | [Fcitx 5](https://fcitx-im.org/)、[Fcitx 5 Chinese Addons](https://github.com/fcitx/fcitx5-chinese-addons) |

Fedora RPM、Flatpak 应用和运行时各自适用上游许可证。发行镜像中的 Cosign 二进制见对应发行版的上游许可。 [镜像包配置](image/Containerfile) · [Flatpak 预装脚本](scripts/build-local-flatpak-repo.sh) · [Cosign v3.1.6 许可](https://github.com/sigstore/cosign/blob/v3.1.6/LICENSE)

镜像随附雾凇拼音方案、词库与 Lua 脚本（GPL-3.0-only），以及 amzxyz 的万象 LTS 简体中文八股文语法模型（CC BY 4.0）。素材下载脚本记录了所用的上游版本。 [雾凇拼音源码与许可](https://github.com/iDvel/rime-ice/tree/6810e8916d160498620a16fef2135956fecbd485) · [万象模型与许可](https://github.com/amzxyz/rime-wanxiang-data) · [素材下载脚本](scripts/fetch-rime-assets.sh)

## 主要 Rust 依赖

| 依赖 | 在 Aurora 中的用途 | 许可证 |
| --- | --- | --- |
| [Smithay](https://github.com/Smithay/smithay) | Wayland 合成器框架 | [MIT](https://crates.io/crates/smithay/0.7.0) |
| [Smithay Client Toolkit](https://github.com/Smithay/client-toolkit) 和 [wayland-rs](https://github.com/Smithay/wayland-rs) | Shell 与应用使用的 Wayland 客户端工具及协议绑定 | [MIT](https://crates.io/crates/smithay-client-toolkit/0.19.2) · [MIT](https://crates.io/crates/wayland-client/0.31.15) |
| [Skia](https://skia.org/) 与 [rust-skia](https://github.com/rust-skia/rust-skia) | Shell 与客户端场景树共用的二维图形与文字排版引擎（`libaurora-skia.so.159`） | [BSD-3-Clause](https://github.com/google/skia/blob/main/LICENSE) · [MIT](https://crates.io/crates/skia-safe/0.159.0) |
| [Alacritty Terminal](https://github.com/alacritty/alacritty) | Aurora Terminal 的终端仿真 | [Apache-2.0](https://crates.io/crates/alacritty_terminal/0.26.0) |
| [PipeWire Rust 绑定](https://gitlab.freedesktop.org/pipewire/pipewire-rs) | 与 PipeWire 集成 | [MIT](https://crates.io/crates/pipewire/0.10.1) |

工作区依赖的版本和来源记录在 [Cargo.lock](Cargo.lock)。

## 随附字体与素材

| 随附字体 | 上游 | 许可证 |
| --- | --- | --- |
| Inter | [rsms/inter](https://github.com/rsms/inter) | [SIL OFL 1.1](resources/assets/fonts/OFL-Inter.txt) |
| Noto Sans SC | [Google Noto](https://github.com/notofonts/noto-cjk) | [SIL OFL 1.1](resources/assets/fonts/OFL-NotoSansSC.txt) |
| JetBrains Mono | [JetBrains](https://github.com/JetBrains/JetBrainsMono) | [SIL OFL 1.1](resources/assets/fonts/OFL-JetBrainsMono.txt) |

随 Aurora 分发的图标和壁纸署名 **Aurora Design — whitecostume (CC BY 4.0)**，由 whitecostume 使用生成式 AI 辅助创作。许可范围详见素材声明。 [素材许可与署名](resources/assets/ARTWORK-LICENSE.md)
