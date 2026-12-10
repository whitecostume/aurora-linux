# 用户安装指南

[English](install.md)

Aurora 是基于 Fedora Linux 44 bootc 的实验性桌面系统。Live ISO 面向 x86-64（Intel 或 AMD 64 位）。首次体验建议使用 UEFI 虚拟机和空白虚拟磁盘。实机安装前请备份目标磁盘上的数据。

## 下载和校验

1. 在 GitHub Releases 选择已发布的版本。日常使用请选择正式版。若列表为空，或只有源码归档，请等待提供 ISO 下载指令和校验文件的发行版。 [GitHub Releases](https://github.com/whitecostume/aurora-linux/releases)
2. 安装 ORAS，在下载目录执行发行说明中带完整 `@sha256:…` 的 `oras pull` 命令。它会将 `.iso` 文件保存到当前目录。 [ORAS 安装说明](https://oras.land/docs/installation/)
3. 将该版本的 `SHA256SUMS.txt` 保存到同一目录，然后按下方命令校验。在 PowerShell 中把 `实际文件名.iso` 替换成下载的文件名，将输出的 `Hash` 与校验文件中对应的值比较。校验失败时请重新下载，校验通过后再启动安装。

Linux 或 WSL

```bash
sha256sum -c SHA256SUMS.txt
```

Windows PowerShell

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath '.\实际文件名.iso'
Get-Content -LiteralPath '.\SHA256SUMS.txt'
```

## 启动和安装

1. 按安装环境选择启动方式。
   - **虚拟机**。新建 x86-64 Linux 虚拟机，添加空白虚拟硬盘，挂载 ISO 并由虚拟光驱启动。已有 VirtualBox 验收使用 4 vCPU、6 GiB 内存和约 27 GB 虚拟磁盘，可作为配置参考。
   - **实机**。用镜像写入工具将 ISO 写入 U 盘，从固件启动菜单选择该 U 盘。写入镜像会清空 U 盘。
2. 启动 Aurora 安装器后，核对目标磁盘的型号和容量，按向导设置账户。**确认安装会清空所选目标磁盘上的分区和数据。**
3. 安装完成后，卸载虚拟光盘或拔出 U 盘，再从安装后的磁盘启动。

## 更新和回滚

在系统设置的「更新」页检查系统更新。有新版本时下载更新，保存工作后选择应用并重启。也可以在终端执行以下命令，等待下载完成后再应用。

```bash
aurora-update check
aurora-update download
aurora-update apply
```

下载、应用与回滚需要管理员授权。系统通过已安装通道拉取经签名的 bootc 镜像并复用已有 OCI 层。正式版跟踪 `ghcr.io/whitecostume/aurora:latest`，Beta 版跟踪 `ghcr.io/whitecostume/aurora:beta` 并启用开发模式。

有上一份系统部署时，可在设置中选择回滚，或保存工作后运行 `aurora-update rollback`。系统会重启到上一份部署。回滚切换的是系统部署，个人文件应使用自己的备份恢复。

## 获取帮助

遇到问题时，请提供 Aurora 版本、ISO 文件名、虚拟机或硬件型号、固件启动模式以及完整的错误信息。 [提交 Issue](https://github.com/whitecostume/aurora-linux/issues)
