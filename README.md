# Aurora / 极光 Linux

Aurora 是一款实验性的 Linux 桌面发行版，基于 **Fedora Linux 44 bootc**。桌面使用 Rust 和 Smithay 构建，围绕流畅的动效、清晰的排版和应用权限设计。

[下载发行版](https://github.com/whitecostume/aurora-linux/releases) · [GitHub Wiki](https://github.com/whitecostume/aurora-linux/wiki)

- **用户安装**涵盖 Live ISO 下载、校验、虚拟机与实机安装，以及更新和回滚。 [仓库文档](docs/install.md) · [Wiki 页面](https://github.com/whitecostume/aurora-linux/wiki/安装指南)
- **开发者指南**涵盖 Ubuntu 与 WSL2 环境、运行测试、构建镜像和参与贡献。 [仓库文档](docs/developing.md) · [Wiki 页面](https://github.com/whitecostume/aurora-linux/wiki/开发指南)

## 桌面截图

<img src="docs/screenshots/files-dark.png" alt="Aurora 文件管理器，深色主题" width="800">

<img src="docs/screenshots/files-light.png" alt="Aurora 文件管理器，浅色主题" width="800">

## 从源码开发

在 Ubuntu 24.04 或 Ubuntu 24.04 WSL2 中，从仓库根目录运行以下命令。

```bash
bash scripts/setup-dev.sh
source "$HOME/.cargo/env"
export LIBCLANG_PATH=/usr/lib/llvm-18/lib
just check
just headless
```

镜像和 Live ISO 的构建步骤见 [开发者指南](docs/developing.md)。系统安全边界与更新流程见 [安全模型](docs/security-model.md)。

## 第三方项目与鸣谢

感谢 Fedora 和 bootc 社区提供系统底座及原子更新，感谢 Smithay 和 Wayland 社区提供桌面协议与合成器基础，也感谢 Mesa、PipeWire、Flatpak 和 Flathub 社区维护图形、多媒体和应用分发组件。 [Fedora bootc](https://quay.io/repository/fedora/fedora-bootc) · [bootc](https://bootc.dev/) · [Smithay](https://github.com/Smithay/smithay) · [Wayland](https://wayland.freedesktop.org/) · [Mesa](https://mesa3d.org/) · [PipeWire](https://pipewire.org/) · [Flatpak](https://flatpak.org/) · [Flathub](https://flathub.org/)

## 许可证

Aurora 自有源码按 MIT 或 Apache-2.0 双许可提供。随附字体、素材和第三方组件依各自许可证分发。 [MIT](LICENSE-MIT) · [Apache-2.0](LICENSE-APACHE) · [第三方来源及许可声明](THIRD_PARTY_NOTICES.md)
