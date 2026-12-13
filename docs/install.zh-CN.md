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

选择磁盘后，Live 安装器会询问分区布局。bootc 创建 GPT 分区表、固件启动分区、独立的 `/boot` 和 XFS 根分区。可以使用全部可用空间，也可在至少 40 GiB 的磁盘上创建 32 GiB 的系统分区，保留剩余空间为未分配。两种方案都会清空所选磁盘。磁盘列表隐藏安装介质、已挂载磁盘、正在使用的交换分区所在磁盘、被设备映射或 RAID 占用的磁盘，以及只读磁盘。如果选中的磁盘断开或发生变化，请重新从安装介质启动并核对型号和容量。

## 更新和回滚

在系统设置的「更新」页检查系统更新。有新版本时下载更新，保存工作后选择应用并重启。也可以在终端执行以下命令，等待下载完成后再应用。

```bash
aurora-update check
aurora-update download
aurora-update apply
```

下载、应用与回滚需要管理员授权。系统通过已安装通道拉取经签名的 bootc 镜像并复用已有 OCI 层。正式版跟踪 `ghcr.io/whitecostume/aurora:latest`，Beta 版跟踪 `ghcr.io/whitecostume/aurora:beta` 并启用开发模式。

有上一份系统部署时，可在设置中选择回滚，或保存工作后运行 `aurora-update rollback`。系统会重启到上一份部署。回滚切换的是系统部署，个人文件应使用自己的备份恢复。

## 启动故障恢复

从 Live 安装器左栏打开「启动恢复」，或按 **F8**。该页以只读方式检查磁盘、固件模式、可识别的系统分区和 UEFI 引导项。重新接入磁盘后点击「重新扫描」。在带有 Aurora 工具的救援终端中，运行 `aurora-installer --diagnose-boot` 可取得 JSON 格式的诊断结果。

1. 如果固件能进入 GRUB，在 GRUB 启动时按 **Esc** 打开菜单，选择上一份部署。启动后运行 `bootc status` 确认当前部署，用 `journalctl --list-boots` 找到启动失败的那一次。旧部署有自己的一份 `/etc`。最近添加的账户和系统配置可能暂时不可用，`/var` 中的数据仍然保留。
2. 如果系统能启动但登录界面未出现，按 **Ctrl+Alt+F6**，用本机管理员账户登录。运行 `sudo journalctl -b -p warning` 查看本次启动的警告，用 `sudo journalctl -b -u aurora-login@tty1.service` 查看登录服务日志。运行 `sudo bootupctl status` 和 `sudo bootupctl validate` 检查启动加载器。
3. 如果 UEFI 找不到已安装的系统，以 UEFI 模式启动 Linux 救援介质。运行 `lsblk -o PATH,TYPE,MODEL,SIZE,FSTYPE,PARTTYPE,PARTUUID,MOUNTPOINTS` 按型号与容量确认系统磁盘及其 EFI 系统分区，用 `sudo efibootmgr -v` 查看现有固件引导项。以只读方式挂载确认过的 EFI 分区并查看 `EFI` 目录。若存在 Fedora 的 `EFI/fedora/shimx64.efi`，可以在固件菜单里直接选择该文件启动，或通过「添加启动项」建立入口。其他布局应选用系统磁盘上现有的 Aurora 引导文件。
4. 如果磁盘已没有可用的引导加载器或系统部署，先把个人文件复制到另一块磁盘，再重装。从 Linux 救援系统按磁盘身份及 GPT 分区类型确认 XFS 根分区，用 `-o ro,norecovery` 只读挂载。个人目录在该分区的 `ostree/deploy/<stateroot>/var/home` 下。如果文件系统必须重放日志才能挂载，先备份整盘镜像再尝试修复。

如果固件没有添加启动项的功能，可在以 UEFI 模式启动的救援系统中使用 `efibootmgr`。先确认磁盘、EFI 分区编号及 shim 文件路径。将下列命令中的 `DISK_DEVICE` 替换成已安装系统所在的整盘路径，例如 `/dev/nvme0n1`。将 `ESP_NUMBER` 替换成 EFI 分区编号，将 `BOOT_NUMBER` 替换成 `efibootmgr -v` 显示的新 Aurora 引导项的四位十六进制编号。

```bash
sudo efibootmgr --create-only --disk DISK_DEVICE --part ESP_NUMBER \
  --label Aurora --loader '\EFI\fedora\shimx64.efi'
sudo efibootmgr -v
sudo efibootmgr --bootnext BOOT_NUMBER
```

这会设置一次测试启动，原有启动顺序保持不变。确认 Aurora 能启动后，可在固件设置中将新引导项选为首选项。

在 Aurora 安装介质中，也可以在启动恢复页选中磁盘，打开「Recovery options」，再选择「Repair boot entry」。安装器会确认 Aurora 的部署与 EFI 加载器位于所选磁盘。确认后复用匹配的固件引导项，或建立一个新引导项，然后设置一次测试启动。它保留原有启动顺序和磁盘文件。如果已有另一个待执行的一次性启动，先在固件里处理该任务再重试。

「Factory reset」适用于使用标准分区布局安装的 Aurora。它清空**所选整块磁盘**上的文件、账户、设置和分区，并用当前介质重装。先备份到另一块磁盘，再确认操作、填写新账户，最后输入选定的盘名开始清盘。安装时若采用 32 GiB 系统分区的预留空间方案，重装后仍保留未分配空间。带额外分区的磁盘不提供该恢复选项。

## 获取帮助

遇到问题时，请提供 Aurora 版本、ISO 文件名、虚拟机或硬件型号、固件启动模式以及完整的错误信息。 [提交 Issue](https://github.com/whitecostume/aurora-linux/issues)
