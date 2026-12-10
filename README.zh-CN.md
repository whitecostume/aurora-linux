# 极光 Linux

[English](README.md) · [下载发行版](https://github.com/whitecostume/aurora-linux/releases) · [中文 Wiki](https://github.com/whitecostume/aurora-linux/wiki/Home-zh-CN)

极光（Aurora）是一款实验性的 Linux 桌面发行版，基于 **Fedora Linux 44 bootc**。Wayland 合成器使用 Rust 和 Smithay 构建，桌面 Shell 与应用各自在独立进程中运行。

- **安静、键盘优先的桌面。** 顶部工作区栏、左侧 Dock 和统一启动器让应用、文件与设置随手可达。清晰的排版与可打断的动效让界面变化易于跟随，也可在设置中减少动效和透明度。
- **权限明确。** 沙箱应用通过桌面门户请求访问文件和系统能力。极光助手会先展示受支持的系统操作计划，获得批准后再执行，并记录结果。
- **可回滚的系统更新。** 极光校验系统镜像的签名，通过 bootc 暂存更新，重启后切换到新版本，也能回滚至上一个部署。

## 桌面截图

<picture>
  <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/whitecostume/aurora-linux/c296c794f50b80d6dd0b44643ab18291e72cd0cf/docs/screenshots/desktop-light.png">
  <img src="https://raw.githubusercontent.com/whitecostume/aurora-linux/c296c794f50b80d6dd0b44643ab18291e72cd0cf/docs/screenshots/desktop-dark.png" alt="极光桌面，显示工作区栏、Dock、文件管理器和终端" width="900">
</picture>

[深色主题](https://raw.githubusercontent.com/whitecostume/aurora-linux/c296c794f50b80d6dd0b44643ab18291e72cd0cf/docs/screenshots/desktop-dark.png) · [浅色主题](https://raw.githubusercontent.com/whitecostume/aurora-linux/c296c794f50b80d6dd0b44643ab18291e72cd0cf/docs/screenshots/desktop-light.png)

## 快速开始

- **体验极光。** 安装指南涵盖 x86-64 Live ISO 下载与校验、虚拟机与实机安装，以及系统回滚。 [安装指南](docs/install.zh-CN.md)
- **从源码开发。** 开发者指南涵盖 Ubuntu 24.04 与 WSL2 环境、运行测试和构建镜像。可用 `just demo-session` 在嵌套会话中体验桌面。 [开发者指南](docs/developing.zh-CN.md)

## 鸣谢

感谢 whitecostume 创作 Aurora Studio 的图标与壁纸，也感谢每一位贡献代码、测试极光和反馈问题的人。 [whitecostume](https://github.com/whitecostume) · [贡献者](https://github.com/whitecostume/aurora-linux/graphs/contributors)

## 许可证

极光自有源码采用 **Apache-2.0**。随附字体、素材和第三方组件按各自的许可证分发。 [Apache License 2.0](LICENSE) · [第三方许可与鸣谢](THIRD_PARTY_NOTICES.zh-CN.md)

版权所有 © 2026 Aurora contributors。
