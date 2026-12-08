# 第三方组件与鸣谢

Aurora 基于 Fedora Linux 44 的 [Fedora bootc 镜像](https://quay.io/repository/fedora/fedora-bootc)，使用 [bootc](https://bootc.dev/) 管理系统部署，并通过 [Sigstore cosign](https://github.com/sigstore/cosign) 验证发布镜像。Aurora 是独立项目。Fedora 是 Red Hat, Inc. 的商标。 [Fedora 商标指南](https://docs.fedoraproject.org/en-US/legal/trademarks/)

桌面使用 [Smithay](https://github.com/Smithay/smithay)、[Wayland](https://wayland.freedesktop.org/)、[PipeWire](https://pipewire.org/) 和 [XDG Desktop Portal](https://flatpak.github.io/xdg-desktop-portal/)。应用安装使用 [Flatpak](https://flatpak.org/) 和 [Flathub](https://flathub.org/)。感谢这些项目及所有 [Rust 依赖](Cargo.lock) 的维护者。

| 随附字体 | 上游 | 许可证 |
| --- | --- | --- |
| Inter | [rsms/inter](https://github.com/rsms/inter) | [SIL OFL 1.1](resources/assets/fonts/OFL-Inter.txt) |
| Noto Sans SC | [Google Noto](https://github.com/notofonts/noto-cjk) | [SIL OFL 1.1](resources/assets/fonts/OFL-NotoSansSC.txt) |
| JetBrains Mono | [JetBrains](https://github.com/JetBrains/JetBrainsMono) | [SIL OFL 1.1](resources/assets/fonts/OFL-JetBrainsMono.txt) |

随 Aurora 分发的图标和壁纸由 whitecostume 使用生成式 AI 辅助创作，按 CC BY 4.0 提供。 [素材许可与署名](resources/assets/ARTWORK-LICENSE.md)

发行镜像中的 Fedora RPM、Flatpak 应用和运行时各自适用上游许可证。构建入口见 [Containerfile](image/Containerfile) 和 [Flatpak 预装脚本](scripts/build-local-flatpak-repo.sh)。
