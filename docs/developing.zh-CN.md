# 开发者指南

[English](developing.md)

## 准备环境

在 Ubuntu 24.04 上开发。Windows 用户在 PowerShell 运行 `wsl -d Ubuntu-24.04` 后，在 WSL2 的 Bash 中执行下面的命令。把源码和 Cargo 构建目录放在 WSL 的 Linux 文件系统中可以减少跨文件系统 I/O。

```bash
git clone https://github.com/whitecostume/aurora-linux.git
cd aurora-linux
bash scripts/setup-dev.sh
source "$HOME/.cargo/env"
export LIBCLANG_PATH=/usr/lib/llvm-18/lib
just check
```

Rust 使用稳定工具链和 2024 edition。如果已有 Rust 工具链，请确认已安装 `rustfmt` 和 `clippy`。每次开启新终端时，为当前 shell 设置 `LIBCLANG_PATH`。可以用 `export CARGO_TARGET_DIR="$HOME/aurora-target"` 将构建产物移出源码目录。

## 运行与测试

| 命令 | 用途 |
| --- | --- |
| `just headless` | 无需显示服务器，渲染一帧到 `out/frame-headless.png` 后退出 |
| `just run` | 在现有桌面或 WSLg 中运行嵌套合成器 |
| `just demo-session` | 启动合成器、Shell 与启动器，体验完整的嵌套桌面 |
| `just check` | 检查 LF 换行、Rust 格式、Clippy 警告和工作区测试 |
| `just shell`、`just files`、`just update` | 按功能运行场景测试，完整命令列表见 `just --list` |
| `just verify`、`just verify-all` | 分别运行日常回归和完整的发版前测试集 |

WSL 下可用 `bash scripts/wsl-test.sh shell` 运行单项场景，由脚本准备隔离环境。`bash scripts/wsl-run.sh check` 只执行 `cargo check --workspace --all-targets`。涉及 DRM、真实输入设备或不同 GPU 渲染结果的改动，请在相应的 Linux 主机或虚拟机验收。 [测试入口 justfile](https://github.com/whitecostume/aurora-linux/blob/main/justfile) · [CI 配置](https://github.com/whitecostume/aurora-linux/blob/main/.github/workflows/ci.yml)

## 构建 OCI 镜像与 Live ISO

OCI 镜像基于 `quay.io/fedora/fedora-bootc:44`。在已完成环境准备的 Ubuntu 24.04 中安装容器与 ISO 工具，再构建 Live ISO。ISO 脚本需要 root 权限，因此先将普通用户构建的镜像导入 root 的 Podman 存储。

```bash
sudo apt install podman skopeo grub-pc-bin grub-efi-amd64-bin \
  xorriso squashfs-tools mtools dosfstools
just image
podman save -o /tmp/aurora-image.tar ghcr.io/whitecostume/aurora:dev
sudo podman load -i /tmp/aurora-image.tar
sudo ./scripts/build-live-iso.sh
```

Live ISO 输出到 `out/iso/aurora-live.iso`。本地构建使用仓库内的打包资源和 Fedora、Flathub 上游软件源。官方签名凭据仅用于发布流程。 [镜像文档](https://github.com/whitecostume/aurora-linux/blob/main/image/README.md) · [中文发布手册](https://github.com/whitecostume/aurora-linux/blob/main/docs/release-zh.md)

## 项目结构与贡献

| 路径 | 职责 |
| --- | --- |
| `crates/aurora-comp` | Smithay 合成器，管理 Wayland 输出、输入与窗口 |
| `crates/aurora-shell` 和各应用 crate | 独立 Wayland 客户端，绘制 Shell 与应用界面 |
| `crates/aurora-common`、`crates/aurora-text` | 共享设置、主题、IPC 类型和文本绘制 |
| `crates/aurora-appd`、`crates/aurora-portal`、`crates/aurora-updated` | 应用隔离、桌面门户与系统更新服务 |
| `image/`、`resources/`、`scripts/` | 镜像与会话集成、打包资源、构建及回归脚本 |

提交 PR 前运行 `just check` 和相关场景测试，并附上验证结果。改动权限、应用隔离、门户或系统更新前，先阅读安全模型。改动桌面界面时，按设计交付核对参考尺寸和场景测试，在 PR 中附对应的设计引用及改动前后截图。 [安全模型](https://github.com/whitecostume/aurora-linux/blob/main/docs/security-model.md) · [UI 重制计划](https://github.com/whitecostume/aurora-linux/blob/main/docs/ui-redesign-plan.md) · [架构决策](https://github.com/whitecostume/aurora-linux/tree/main/docs/adr) · [项目状态](https://github.com/whitecostume/aurora-linux/blob/main/docs/status.md)

安装和开发文档随源码审阅，通过独立的 GitHub Wiki 仓库发布。 [Wiki 发布说明](https://github.com/whitecostume/aurora-linux/blob/main/docs/wiki/README.md#发布-github-wiki)
