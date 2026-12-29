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
- **日常使用。** 使用指南涵盖截图与录屏工具栏、桌面快捷键与常用功能说明。 [使用指南](docs/usage.zh-CN.md)
- **从源码开发。** 开发者指南涵盖 Ubuntu 24.04 与 WSL2 环境、运行测试和构建镜像。可用 `just demo-session` 在嵌套会话中体验桌面。 [开发者指南](docs/developing.zh-CN.md)

### 选择 Live ISO

| 你的显卡或运行环境 | 选择的镜像 | 内置显卡驱动 |
| --- | --- | --- |
| Intel 或 AMD 显卡、虚拟机，或不确定显卡型号 | `generic`（通用版） | Fedora 内核驱动和 Mesa，含适用于 NVIDIA 显卡的 Nouveau |
| NVIDIA Pascal，如 GeForce GTX 10 系列的 GTX 1080 Ti | `nvidia-580` | NVIDIA R580 闭源驱动，由 RPM Fusion 打包 |
| NVIDIA Turing 及更新架构，如 GeForce GTX 16 或 RTX 20 系列 | `nvidia-open` | NVIDIA 开源内核模块和用户态驱动 |

两种 NVIDIA 镜像的 Live ISO 和安装后的系统均内置对应驱动。启动这两种 NVIDIA 镜像前需关闭 Secure Boot。 [下载发行版](https://github.com/whitecostume/aurora-linux/releases) · [镜像版本说明](image/README.md#nvidia-image-variants)

## 鸣谢

感谢 whitecostume 创作 Aurora Studio 的图标与壁纸，也感谢每一位贡献代码、测试极光和反馈问题的人。 [whitecostume](https://github.com/whitecostume) · [贡献者](https://github.com/whitecostume/aurora-linux/graphs/contributors)

感谢 NVIDIA 提供 Linux 显卡驱动，以及 RPM Fusion 维护者为 Fedora 打包和维护 R580 驱动。 [NVIDIA Unix 驱动](https://www.nvidia.com/en-us/drivers/unix/) · [RPM Fusion](https://rpmfusion.org/)

## 许可证

极光自有源码采用 **Apache-2.0**。随附字体、素材和第三方组件按各自的许可证分发。 [Apache License 2.0](LICENSE) · [第三方许可与鸣谢](THIRD_PARTY_NOTICES.zh-CN.md)

版权所有 © 2026 Aurora contributors。
