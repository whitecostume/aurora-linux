# Aurora Linux

[简体中文](README.zh-CN.md) · [Releases](https://github.com/whitecostume/aurora-linux/releases) · [Wiki](https://github.com/whitecostume/aurora-linux/wiki)

Aurora is an experimental Linux desktop distribution built on **Fedora Linux 44 bootc**. Its Wayland compositor is written in Rust with Smithay, and the desktop shell and apps run as separate processes.

- **A quiet, keyboard-first desktop.** A slim workspace bar, a left-side Dock, and a unified launcher keep apps, files, and settings within reach. Clear typography and interruptible animations help you follow changes as you work. Aurora includes reduced motion and reduced transparency settings.
- **Explicit permissions.** Sandboxed apps use desktop portals to request access to files and capabilities. Aurora's assistant presents a plan for supported system actions, asks for approval before making changes, and records the outcome.
- **Recoverable system updates.** Aurora verifies signed system images and uses bootc to stage updates, switch to them on reboot, and roll back to the previous deployment.

## Screenshots

<picture>
  <source media="(prefers-color-scheme: light)" srcset="https://raw.githubusercontent.com/whitecostume/aurora-linux/c296c794f50b80d6dd0b44643ab18291e72cd0cf/docs/screenshots/desktop-light.png">
  <img src="https://raw.githubusercontent.com/whitecostume/aurora-linux/c296c794f50b80d6dd0b44643ab18291e72cd0cf/docs/screenshots/desktop-dark.png" alt="Aurora desktop with the workspace bar, Dock, Files, and Terminal" width="900">
</picture>

[Dark theme](https://raw.githubusercontent.com/whitecostume/aurora-linux/c296c794f50b80d6dd0b44643ab18291e72cd0cf/docs/screenshots/desktop-dark.png) · [Light theme](https://raw.githubusercontent.com/whitecostume/aurora-linux/c296c794f50b80d6dd0b44643ab18291e72cd0cf/docs/screenshots/desktop-light.png)

## Get started

- **Try Aurora.** The installation guide covers the x86-64 Live ISO, verification, VM and hardware installation, and rollback. [Installation guide](docs/install.md)
- **Use Aurora.** The user guide covers native screenshots and screen recording, desktop shortcuts, and everyday features. [User guide](docs/usage.md)
- **Build from source.** The developer guide covers Ubuntu 24.04 and WSL2, local testing, and image builds. Use `just demo-session` to try the desktop in a nested session. [Developer guide](docs/developing.md)

### Choose a Live ISO

| Your graphics hardware | Image | Included graphics drivers |
| --- | --- | --- |
| Intel or AMD graphics, a virtual machine, or an unknown GPU model | `generic` (default) | Fedora kernel drivers and Mesa, including Nouveau for NVIDIA GPUs |
| NVIDIA Pascal, including the GeForce GTX 10 series such as the GTX 1080 Ti | `nvidia-580` | NVIDIA's proprietary R580 driver, packaged by RPM Fusion |
| NVIDIA Turing or newer, including the GeForce GTX 16 and RTX 20 series | `nvidia-open` | NVIDIA's open kernel modules and userspace driver |

Both NVIDIA variants include the driver in the Live ISO and the installed system. Disable Secure Boot before booting either NVIDIA variant. [Releases](https://github.com/whitecostume/aurora-linux/releases) · [Image variants](image/README.md#nvidia-image-variants)

## Acknowledgments

Thanks to whitecostume for the Aurora Studio icons and wallpapers, and to everyone who contributed code, tested Aurora, or shared feedback. [whitecostume](https://github.com/whitecostume) · [Contributors](https://github.com/whitecostume/aurora-linux/graphs/contributors)

Thanks to NVIDIA for its Linux graphics drivers and to the RPM Fusion maintainers for packaging and maintaining the R580 driver for Fedora. [NVIDIA Unix drivers](https://www.nvidia.com/en-us/drivers/unix/) · [RPM Fusion](https://rpmfusion.org/)

## License

Aurora's source code is licensed under **Apache-2.0**. Bundled fonts, artwork, and third-party components are distributed under their respective licenses. [Apache License 2.0](LICENSE) · [Third-party notices and acknowledgments](THIRD_PARTY_NOTICES.md)

Copyright © 2026 Aurora contributors.
