# 极光安全模型概览

[English technical reference](security-model.md)

## 应用隔离

原生第三方应用和 AppImage 由 `aurora-appd` 启动，通过独立的应用空间保存文件、配置和缓存。系统文件只读，宿主用户目录与临时目录不会直接挂载进沙箱。Flatpak 应用沿用自己的文件系统沙箱，其联网等权限由极光的启动策略传递。 [应用空间](security-model.md#app-space-aurora-appd) · [Flatpak 应用](security-model.md#flatpak-applications)

## 权限与审计

应用可通过桌面门户请求访问用户选定的文件、摄像头或屏幕共享等功能。输入法、屏幕捕获和虚拟键盘等底层 Wayland 权限只授予受信任的系统组件。可在系统设置的「权限」页查看应用空间和联网策略，应用启动及策略变更会写入审计日志。 [策略与审计](security-model.md#policies-and-audit) · [受信任的 Wayland 权限](security-model.md#trusted-only-wayland-capabilities)

## 系统更新

`aurora-updated` 通过 polkit 检查管理员授权，并在启用更新前验证 bootc 镜像的签名和摘要。系统重启后进入已暂存的部署，也可选择回滚到上一份部署。 [更新机制](security-model.md#updates)
