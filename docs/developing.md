# 开发 Aurora

在 Linux 上构建。当前开发与 CI 验证环境是 Ubuntu 24.04；Windows 开发者可以使用 Ubuntu 24.04 WSL2。发行镜像的底座是 `quay.io/fedora/fedora-bootc:44`。

```bash
git clone https://github.com/whitecostume/aurora-linux.git
cd aurora-linux
bash scripts/setup-dev.sh
export LIBCLANG_PATH=/usr/lib/llvm-18/lib
just check
```

在 WSL 中可以用 `scripts/wsl-run.sh check` 运行同一套检查。`just headless` 启动无显示服务器的开发实例，`just run` 在现有桌面上打开嵌套实例。使用 `just --list` 查看针对不同组件的测试。`just verify` 运行日常回归，`just verify-all` 运行完整场景集。

## 构建镜像

```bash
sudo apt install podman skopeo grub-pc-bin grub-efi-amd64-bin \
  xorriso squashfs-tools mtools dosfstools
just image
podman save -o /tmp/aurora-image.tar ghcr.io/whitecostume/aurora:dev
sudo podman load -i /tmp/aurora-image.tar
sudo ./scripts/build-live-iso.sh
```

本地构建使用仓库内随系统打包的资源和 Fedora/Flathub 上游软件源。官方签名凭据只在发行流程中使用。Live ISO 输出到 `out/iso/aurora-live.iso`。镜像布局、Flatpak 和构建工具的细节见 [镜像文档](../image/README.md)。

## 项目结构与贡献

- `crates/aurora-comp` 是 Smithay 合成器，`crates/aurora-shell` 和桌面应用以独立 Wayland 客户端运行。
- `crates/aurora-common` 定义共享设置、主题和 IPC，`crates/aurora-text` 提供文本绘制。
- `image/` 定义 bootc 镜像和安装流程，`scripts/` 包含构建和回归入口。
- 提交改动前执行 `just check` 及相关场景测试。改动权限、门户或更新逻辑前阅读 [安全模型](security-model.md)。架构决策和当前进度分别记录在 [ADR](adr/) 和 [状态文档](status.md)。
