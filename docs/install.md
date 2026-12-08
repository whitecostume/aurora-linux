# 安装 Aurora

Aurora 是基于 Fedora Linux 44 bootc 的实验性桌面系统。Live ISO 当前面向 x86-64。建议先用虚拟机试用，安装前备份目标磁盘上的数据。

## 下载和校验

1. 打开 [GitHub Releases](https://github.com/whitecostume/aurora-linux/releases)，选择正式发行版。
2. 安装 [ORAS](https://oras.land/docs/installation/)，复制发行页的 `oras pull` 命令，将完整 ISO 下载到本地。
3. 将发行页附件 `SHA256SUMS.txt` 保存到同一目录。在 Linux 或 WSL 中运行 `sha256sum -c SHA256SUMS.txt`。在 Windows PowerShell 中也可以使用 `Get-FileHash -Algorithm SHA256 -LiteralPath .\aurora-<版本>-x86_64.iso`，将实际文件名替换进去，并与发行页列出的 SHA-256 对照。

## 启动和安装

- **虚拟机**。新建 x86-64 Linux 虚拟机，挂载 ISO 并由光驱启动。给虚拟机添加一块用于安装的虚拟硬盘。
- **实机**。用镜像写入工具将 ISO 写入 U 盘，从固件启动菜单选择该 U 盘。写入会清空 U 盘；安装会清空安装器中选中的目标磁盘。
- 在 Aurora 安装器里确认目标盘、账户和安装选项。安装结束后，卸载虚拟光盘或拔出 U 盘，再从目标磁盘启动。

## 更新和回滚

打开系统设置的「更新」，或在终端依次运行 `aurora-update check`、`aurora-update download`、`aurora-update apply`。应用系统更新需要管理员授权，应用后重启进入新的部署。需要恢复上一个部署时，使用设置中的回滚操作或 `aurora-update rollback`。

在线更新从 GHCR 拉取经签名的 bootc 镜像，并复用已有 OCI 层。Live ISO 用于安装或恢复。

正式版镜像关闭开发模式，安装后跟踪 `ghcr.io/whitecostume/aurora:latest`。Beta 镜像开启开发模式，安装后跟踪 `ghcr.io/whitecostume/aurora:beta`。两种安装的更新服务会验证安装源和镜像签名上的通道，当前安装的通道在构建镜像时确定。
