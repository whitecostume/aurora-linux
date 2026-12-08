# Aurora / 极光 Linux

Aurora 是一款实验性的 Linux 桌面发行版，基于 **Fedora Linux 44 bootc**。桌面使用 Rust 和 Smithay 构建，围绕流畅的动效、清晰的排版和应用权限设计。

[下载发行版](https://github.com/whitecostume/aurora-linux/releases) · [安装指南](docs/install.md) · [开发指南](docs/developing.md) · [Wiki](https://github.com/whitecostume/aurora-linux/wiki)

## 桌面截图

<img src="docs/screenshots/files-dark.png" alt="Aurora 文件管理器，深色主题" width="800">

<img src="docs/screenshots/files-light.png" alt="Aurora 文件管理器，浅色主题" width="800">

## 从源码开发

推荐 Ubuntu 24.04 或 Ubuntu 24.04 WSL2。准备依赖后，`just check` 会运行格式检查、Clippy 和工作区单元测试。

```bash
bash scripts/setup-dev.sh
just check
just headless
```

镜像和 Live ISO 的构建步骤见 [开发指南](docs/developing.md)。系统安全边界与更新流程见 [安全模型](docs/security-model.md)。

## 许可证

Aurora 自有源码按 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE) 双许可提供。字体和其他上游组件的来源及许可证见 [第三方声明](THIRD_PARTY_NOTICES.md)。
