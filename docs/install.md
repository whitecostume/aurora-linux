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

## Update and roll back

Open **Updates** in System Settings and check for updates. Download an available update, save your work and choose to apply it and restart. You can also use the terminal. Wait for the download to finish before applying the update.

```bash
aurora-update check
aurora-update download
aurora-update apply
```

Downloading, applying, and rolling back updates require administrator authorization. Aurora downloads a signed bootc image from the installed update channel and reuses existing OCI layers. Stable tracks `ghcr.io/whitecostume/aurora:latest`. Beta tracks `ghcr.io/whitecostume/aurora:beta` and enables development mode.

If a previous deployment is available, save your work, then choose rollback in Settings or run `aurora-update rollback`. The system restarts into the previous deployment. Restore personal files from your own backups.

## Get help

Include the Aurora version, ISO filename, virtual machine or hardware model, firmware boot mode, and full error message when reporting a problem. [Open an issue](https://github.com/whitecostume/aurora-linux/issues)
