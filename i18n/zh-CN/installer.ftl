# Aurora application installer messages (AppImage and Flatpak).

installer-eyebrow = 本地应用 · { $kind }
installer-phase-metadata = 读取应用信息
installer-phase-register = 登记应用
installer-progress-copied = 已复制 { $percent }% · 正在安装到当前账户

installer-checking-title = 正在检查文件
installer-checking-description = 正在读取文件类型和大小，不会运行应用。
installer-checking-status = 读取本地文件
installer-checking-detail = 完成检查后，你可以确认是否安装。
installer-checking-secondary = 取消
installer-checking-primary = 检查中

installer-confirm-title = 安装此应用？
installer-confirm-description = 请仅安装你信任来源的应用。安装过程不会启动此应用。
installer-confirm-status = 仅安装到当前账户
installer-confirm-detail = 应用将加入启动器，联网和文件访问仍由系统权限管理。
installer-confirm-secondary = 取消
installer-confirm-primary = 安装

installer-replace-title = 替换已有应用？
installer-replace-description = 此文件名对应的应用已安装。确认后替换，失败时保留原版本。
installer-replace-status = 仅替换这一应用
installer-replace-detail = 其他已安装应用和下载的原文件保持不变。
installer-replace-secondary = 取消
installer-replace-primary = 替换安装

installer-installing-title = 正在安装应用
installer-installing-description = 正在准备本地副本，请保持此窗口打开。
installer-installing-status = 复制应用文件
installer-installing-secondary = 取消
installer-installing-primary = 安装中

installer-success-title = 安装完成
installer-success-description = 应用已加入启动器。下载的原文件保持不变。
installer-success-status = 已准备就绪
installer-success-detail = 首次启动仍按系统权限策略运行。
installer-success-secondary = 关闭
installer-success-primary = 立即打开

installer-error-title = 安装失败
installer-error-description = 未能完成安装，原有应用保持不变。
installer-error-status = 检查文件后重试
installer-error-detail = 文件无效或无法读取，或安装目录无法写入。
installer-error-secondary = 关闭
installer-error-primary = 重试

installer-cancel-confirm-title = 取消安装？
installer-cancel-confirm-description = 本次安装将停止，已安装的版本不会被更改。
installer-cancel-confirm-status = 安装已暂停
installer-cancel-confirm-detail = 继续安装，或取消并清理本次临时文件。
installer-cancel-confirm-secondary = 继续安装
installer-cancel-confirm-primary = 取消安装

installer-cancelled-title = 已取消安装
installer-cancelled-description = 本次临时文件已清理，原有应用保持不变。
installer-cancelled-status = 没有安装新应用
installer-cancelled-detail = 你可以重新安装，或关闭此窗口。
installer-cancelled-secondary = 关闭
installer-cancelled-primary = 重新安装

installer-flatpak-title = 应用安装器
installer-flatpak-runtime = 运行时
installer-flatpak-permissions = 请求的权限
installer-flatpak-unknown = 权限由远程软件包决定。
installer-flatpak-none = 预览中未列出权限。
installer-flatpak-replace = 已安装同一应用和分支。确认后更新当前账户的安装。
installer-flatpak-installing = 正在安装 Flatpak 应用及所需的运行时。
installer-flatpak-resolve = 正在查找依赖
installer-flatpak-download = 正在下载
installer-flatpak-deploy = 正在部署
installer-flatpak-scope = 仅安装到当前账户
installer-flatpak-cancel-description = 应用可能正在部署。确认后将向 Flatpak 请求取消。
installer-flatpak-cancel-detail = 取消后仍可能保留已完成的依赖项。
installer-flatpak-cancel-status = 取消安装
installer-flatpak-cancelled = Flatpak 已停止本次安装。
installer-flatpak-cancelled-status = 安装已停止
installer-flatpak-cancelled-detail = 你可以重新安装，或关闭窗口。
installer-flatpak-failed = Flatpak 未完成安装。
installer-flatpak-error = 检查安装详情后重试
installer-flatpak-error-detail = 无法安装选定的软件包。
installer-flatpak-runtime-success = 运行时已经安装完成。
installer-perm-network = 联网
installer-perm-home = 完整访问主目录
installer-perm-wayland = Wayland 显示

installer-blocked-title = 无法安装此应用
installer-blocked-description = 请选择与这台电脑兼容的完整安装包，并确保磁盘空间充足。
installer-blocked-status = 安装前需要解决以下问题
installer-blocked-architecture = 架构不兼容。安装包为 { $pkg }，本机为 { $host }。
installer-blocked-damaged = 安装包不完整或已损坏，请重新下载。
installer-blocked-space = 磁盘空间不足，请释放空间后重试。
