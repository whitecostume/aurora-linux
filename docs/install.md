# Installation guide

[简体中文](install.zh-CN.md)

Aurora is an experimental Linux desktop distribution based on Fedora Linux 44 bootc. The Live ISO targets x86-64 (64-bit Intel and AMD). For a first installation, use a UEFI virtual machine with an empty virtual disk. Back up the target disk before installing on hardware.

## Download and verify

1. Choose a version on GitHub Releases. For everyday use, choose a stable release. If only source archives are available, wait for a release with ISO download instructions and checksums. [GitHub Releases](https://github.com/whitecostume/aurora-linux/releases)
2. Install ORAS. In your download directory, run the `oras pull` command from the release notes with its full `@sha256:…` digest. ORAS saves the ISO to the current directory. [ORAS installation](https://oras.land/docs/installation/)
3. Save the release's `SHA256SUMS.txt` in the same directory and check the ISO using the commands below. In PowerShell, substitute the downloaded ISO's actual name and compare the output's `Hash` with the matching entry in the checksum file. Download the ISO again if verification fails. Boot the installer after verification succeeds.

On Linux or WSL

```bash
sha256sum -c SHA256SUMS.txt
```

On Windows PowerShell

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath '.\actual-file-name.iso'
Get-Content -LiteralPath '.\SHA256SUMS.txt'
```

## Boot and install

1. Boot the installer for your environment.
   - **Virtual machine.** Create an x86-64 Linux VM with an empty virtual disk, attach the ISO and boot from the virtual optical drive. A tested VirtualBox configuration used 4 vCPUs, 6 GiB of memory, and a virtual disk of about 27 GB.
   - **Physical machine.** Write the ISO to a USB drive with an image-writing tool and select the drive from the firmware boot menu. Writing the ISO erases the USB drive.
2. In the Aurora installer, check the target disk's model and capacity, then follow the prompts to set up an account. **Confirming installation erases all partitions and data on the selected target disk.**
3. When installation finishes, eject the virtual disc or remove the USB drive, then boot from the installed disk.

The Live installer asks how much storage to allocate after you choose a disk. bootc creates the GPT layout, the firmware boot partition, a separate `/boot`, and an XFS root. You can use all available space or leave space unallocated by choosing a 32 GiB system partition on a disk of at least 40 GiB. Both layouts erase the selected disk. The disk list hides the installer medium, mounted disks, active swap, disks held by a device mapper or RAID, and read-only disks. If an otherwise eligible disk goes missing or changes after you select it, boot the installer again and verify its model and capacity.

## Update and roll back

Open **Updates** in System Settings and check for updates. Download an available update, save your work and choose to apply it and restart. You can also use the terminal. Wait for the download to finish before applying the update.

```bash
aurora-update check
aurora-update download
aurora-update apply
```

Downloading, applying, and rolling back updates require administrator authorization. Aurora downloads a signed bootc image from the installed update channel and reuses existing OCI layers. Stable tracks `ghcr.io/whitecostume/aurora:latest`. Beta tracks `ghcr.io/whitecostume/aurora:beta` and enables development mode.

If a previous deployment is available, save your work, then choose rollback in Settings or run `aurora-update rollback`. The system restarts into the previous deployment. Restore personal files from your own backups.

## Recover a system that fails to boot

Choose **Startup recovery** in the Live installer's sidebar for a read-only inventory of disks, firmware mode, recognized system partitions and UEFI entries. Press **F8** to open the same page from the keyboard. Use **Scan again** after reconnecting a disk. In a terminal on rescue media with Aurora's tools, `aurora-installer --diagnose-boot` prints the detailed report as JSON.

1. If the firmware reaches GRUB, press **Esc** as GRUB starts and select the earlier deployment. While booted into that deployment, use `bootc status` and `journalctl --list-boots` to confirm the running deployment and identify the failed boot. The previous deployment has its own snapshot of `/etc`. Recent accounts or system configuration may be missing even though the data under `/var` is still present.
2. If Aurora boots and the login screen is unavailable, press **Ctrl+Alt+F6** and sign in with a local administrator account. Check the boot log and login unit with `sudo journalctl -b -p warning` and `sudo journalctl -b -u aurora-login@tty1.service`. Inspect the local bootloader with `sudo bootupctl status` and `sudo bootupctl validate`.
3. If UEFI cannot find the installed system, boot a Linux rescue medium in UEFI mode. Run `lsblk -o PATH,TYPE,MODEL,SIZE,FSTYPE,PARTTYPE,PARTUUID,MOUNTPOINTS` to identify the installed disk and its EFI System Partition. `sudo efibootmgr -v` lists the existing firmware entries. Mount the confirmed EFI partition read-only and inspect its `EFI` directory. If it contains the Fedora shim at `EFI/fedora/shimx64.efi`, select that file directly in the firmware's boot menu or add it with the firmware's **Add Boot Option** feature. For another loader path, use the EFI entry that belongs to the installed Aurora disk.
4. If the disk has no usable loader or deployment, copy your files to a separate disk before reinstalling. From rescue Linux, identify the XFS root partition by disk identity and its GPT type and mount it read-only with `-o ro,norecovery`. In Aurora's bootc layout, local home directories are under `ostree/deploy/<stateroot>/var/home` on that partition. If the filesystem cannot mount without log replay, preserve an image of the disk before attempting repair.

If the firmware cannot add a boot option, use `efibootmgr` from the UEFI rescue system after confirming the disk, EFI partition number and shim path. In the example, `DISK_DEVICE` is the installed whole-disk path such as `/dev/nvme0n1`, `ESP_NUMBER` is the partition's numeric suffix, and `BOOT_NUMBER` is the four-digit hexadecimal number of the new Aurora entry printed by `efibootmgr -v`.

```bash
sudo efibootmgr --create-only --disk DISK_DEVICE --part ESP_NUMBER \
  --label Aurora --loader '\EFI\fedora\shimx64.efi'
sudo efibootmgr -v
sudo efibootmgr --bootnext BOOT_NUMBER
```

This sets one test boot without altering the saved boot order. Once Aurora starts, select its new entry as the preferred boot option in firmware.

## Get help

Include the Aurora version, ISO filename, virtual machine or hardware model, firmware boot mode, and full error message when reporting a problem. [Open an issue](https://github.com/whitecostume/aurora-linux/issues)
