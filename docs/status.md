# Aurora progress and environment state

## 显示与语言设置大字号与键盘（2026-12-11）

- 「显示」「语言」随系统字号即时重排。侧栏和正文独立滚动，语言九行均可聚焦，选择后立即保存。
- 分辨率菜单从当前模式开始，方向键、Home／End 移动，Esc 返回触发按钮。显示器缩放预设和应用按钮也可用键盘操作。
- `just settings-accessibility` 验证键盘、滚轮、字号热更新、语言持久化、分辨率及缩放请求。设计基线在 `screens/settings-accessibility/`，原生截图在 `out/settings-accessibility/`。

## 锁屏大字号与键盘（2026-12-10）

- 锁屏读取已保存的 125%／150% 字号。密码框扩大到 48／57 px，800×600
  会收紧时钟，保留错误、Caps Lock 和媒体卡。高对比使用不透明卡片与正文色焦点环。
- 可用键盘提交密码、操作电源和媒体。重新启动与关机确认默认聚焦取消，关闭后回到
  触发按钮。锁屏保持原有 PAM 验证，媒体控制按播放器能力显示和遍历。
- `just lock-accessibility` 覆盖两种尺寸和键盘操作。设计基线在
  `screens/lock-accessibility/`，原生截图在 `out/lock-accessibility/`。

## 智能中心 AI 面板大字号与键盘（2026-12-10）

- AI 面板即时跟随 125%／150% 字号。抽屉保持 402 px，页眉和历史按钮固定，
  正文独立滚动。历史默认显示三条，可展开到八条。长提示词随光标滚动。
- 键盘可操作发送、建议、进度、撤销、上下文和历史按钮。800×600 下焦点跟随
  正文滚动。授权弹窗默认聚焦取消，关闭后回到触发控件。Esc 关闭抽屉并交还应用焦点。
- `just ai-accessibility` 在 1440×900 与 800×600 驱动真实 Wayland 输入并验证布局。
  设计基线在 `screens/ai-accessibility/`，原生截图在 `out/ai-accessibility/`。
  接下来覆盖其余设置页和第一方应用。

## 通知中心大字号与键盘（2026-12-10）

- 通知中心支持即时 125%／150% 字号重排。勿扰行、通知和底部操作同步调整，
  大字号允许通知标题与正文各占两行，800×600 下列表随键盘焦点独立滚动。
- Super+N 打开通知。键盘可切换勿扰、标记已读、逐条移除和全部清除，移除后保留
  可继续操作的焦点。通知标签使用未读徽标。Esc 关闭后焦点交回原应用。
- `just notification-accessibility` 验收两种分辨率和历史持久化。
  设计基线位于 `screens/notification-accessibility/`，原生逐图对照位于
  `out/notification-accessibility/comparison/`。

## 快捷设置大字号与键盘（2026-12-10）

- 快捷设置即时跟随系统 125%／150% 字号。抽屉保留 402 px 宽，在 800×600
  固定页眉和页脚，中部内容随焦点滚动，播放与连接文案按可用宽度省略。
- Super+A 打开快捷设置。Tab／Shift+Tab 和方向键移动焦点，键盘可操作开关、
  音量、亮度和媒体。关闭后焦点返回原应用。高对比下保留滑块轮廓和播放键内圈。
- `just quick-accessibility` 覆盖 1440×900、800×600 和辅助显示变体。
  设计基线位于 `screens/quick-accessibility/`，逐图对照位于
  `out/quick-accessibility/comparison/`。

## 启动器与统一搜索大字号（2026-12-10）

- 启动器和应用操作菜单跟随 125%／150% 字号，搜索框、分类、最近卡片、
  应用瓦片和分组结果同步重排。800×600 大字号下，网格从六列变为四列，
  搜索结果按整行滚动，焦点保持在可见区域。
- `just launcher-accessibility` 覆盖实时字号、正反向 Tab、方向键、Home／End、
  Shift+F10 菜单、Escape 焦点恢复、末项打开文件及 AI 空结果入口。
- 其余设置页与第一方应用的字号重排和键盘验收仍待补齐。

## DRM 启动显卡选择（2026-12-10）

- DRM 后端优先尝试系统首选显卡。显卡没有接通可用输出，或 DRM、GBM/EGL、
  输出初始化失败时，依次尝试同一席位的其他显卡。日志记录每张失败卡的原因和最终选中的设备。
- `--drm-device` 可强制指定一张显卡。双卡真机应验证主卡无接屏时副卡出画面，
  以及两张卡都能出画面时优先使用主卡。

## 丝带日历大字号（2026-12-10）

- 丝带日历支持实时 125%／150% 字号重排。Super+Alt+D 开关弹层，支持 Tab 遍历、
  方向键跨月和滚动日程，Esc 恢复原应用焦点。1440×900 和 800×600 走 `just calendar`。

## 独立日历与剪贴板历史大字号（2026-12-10）

- 独立日历和剪贴板历史跟随系统 125%／150% 字号实时重排。
  `just calendar-app` 验证日期导航、窄屏日程、表单循环及焦点恢复。
  `just clipboard` 验证长列表中焦点随键盘滚动、实时字号切换及 Escape 退出。
- 其他 Shell 面板、锁屏、设置页和原生应用的字号重排及键盘流程仍需逐界面验收。

## 无障碍设置与共享高对比主题（2026-12-09）

- 系统设置新增可搜索的「无障碍」页，保存 100%／125%／150% 字号及高对比偏好，
  同页可调整减少动效和减少透明度。文字、行高、控件和滚动范围按字号重新布局。
- 深浅高对比颜色进入共享主题。合成器窗口框、Shell 系统面板、设置和独立日历
  使用共享颜色。高对比时系统面板使用不透明底色，保留原有减少透明度偏好。
- 设置页可用 Tab／Shift+Tab 遍历控件，Enter／Space 激活；字号菜单用方向键选择，
  Esc 关闭菜单并返回字号控件。其他原生界面的字号重排及键盘逐页验收仍待补齐。

## 独立日历（2026-12-09）

- 应用列表和顶栏日历的「打开日历」进入原生 `aurora-calendar`。月视图固定六周，
  窄屏将当日日程移到下方。方向键可跨月，表单支持 Tab 循环与 Esc 返回。
- 支持新建、编辑全天和定时日程，以及按日、周、月、年重复和编辑整个系列。
  定时系列保留所选时区的墙上时间，不存在的月末或闰日跳过。
- 独立应用和顶栏共用日程来源。旧设置中的事件可继续查看和编辑，保存在
  `$XDG_DATA_HOME/aurora/calendar` 的外部 ICS 作为只读来源显示。
  可编辑日程通过共享设置的锁与原子替换写入，防止并行设置写入覆盖日程。

## 公开文档与 Wiki（2026-12-09）

- README 补充第三方项目鸣谢和随附素材许可。用户安装和开发者指南分别在源码与 GitHub Wiki 提供，维护者按 `docs/wiki/README.md` 同步页面。

## 开源与发行准备（2026-12-08）

- Aurora 源码、打包资源、测试与安装文档迁至公开仓库 `whitecostume/aurora-linux`。源码快照在 Ubuntu 24.04 WSL 通过 `just check`，742 个测试通过。
- 私有发版工作流按源代码提交构建并签名 bootc 镜像，将完整 Live ISO 打包为 `ghcr.io/whitecostume/aurora-iso` 的 OCI 制品，并在 GitHub Releases 提供下载命令和 SHA-256。现有 3.1 GiB ISO 已通过本地 ORAS 单层往返校验。
- 发布脚本按标签构建两种镜像。正式版关闭开发模式并跟踪 `latest`，Beta 开启开发模式并跟踪 `beta`。系统服务核对安装源，并在下载前及启用暂存部署前验证签名中的通道。
- 针对 GitHub Actions 发布 runner 磁盘耗尽的问题，构建在二进制签名后释放 Cargo 编译产物，在镜像上传验签后释放构建用容器层。Live ISO 通过流式导出解包系统，并直接在输出目录生成最终镜像。
- 待验收为首次正式发布、公开下载和两个通道各自的虚拟机安装与在线升级。

Last updated: 2026-12-08（应用管理、镜像回归与桌面交互）。

### 1207 应用兼容性跟进（2026-12-08）

- 默认商店仍以 Flathub 热门榜为探索首页。搜索追加 Flathub 的在线结果，离线时继续查本地目录。用「QQ音乐」在官网搜索接口确认 `com.qq.QQmusic`，并用独立场景检查搜索、详情和安装入口共用同一应用记录。
- 商店按账户级和系统级已安装应用的来源分别检查更新。1207 镜像的系统级 Fedora OCI 源没有已安装应用时不会参与检查。使用中的来源失败时仍显示错误，并保留其他来源返回的更新。
- 应用通过 appd 或由 Shell 直接启动后，桌面可显示致命信号引起的退出。弹窗在主屏显示，点击「确定」关闭。`just app-crash` 验证位置和尺寸、外观变体、正常退出与致命信号，以及点击关闭。
- 崩溃弹窗支持展开、滚动、鼠标选择、全选和复制堆栈。1207 客户机以普通用户验证可按 `COREDUMP_USER_UNIT` 从日志读取测试进程的真实堆栈。没有系统堆栈时显示信号和缺失说明。
- 在 1207 复现 VLC 首次启动对话框被主窗口遮挡，以及 Krita 的 X11 标题栏缺少按钮。合成器同步 X11 与 Wayland 两侧的堆叠顺序，并复用窗口控制。`just x11-popups` 验证重叠区域点击送达对话框及窗口按钮操作。1207 当前安装镜像尚未部署这两项修复。
- `just image --development=true` 启用启动器的「以开发模式打开」。终端实时显示启动进程的 stdout 和 stderr，应用退出后保留。发布显式使用 `false`。`just developer-launch` 验证两种构建的菜单差异及终端的生命周期。
- 1207 的 VirtualBox 主机已设置双向剪贴板。来宾有 `/dev/vboxguest` 基础驱动节点，缺少 Fedora 的 `virtualbox-guest-additions` 和会话级 `VBoxClient`。双向剪贴板仍待客户机组件和受信任的 Aurora Wayland 接入联调。已用 VirtualBox 键盘事件直接输入诊断命令。
- 从 1207 VDI 只读复制 WPS Flatpak，在 WSL 用相同提交的 Freedesktop 25.08 运行时和 1207 的 Fontconfig 缓存验证。Writer 新建文档后的字体列表包含宿主字体。脱离镜像缓存时可重现宿主字体缺失，运行时字体仍可见。运行中的虚拟机所报的整张列表为空尚未复现。

### 1207 体验镜像反馈（2026-12-08）

- Files 回收站显示自己的位置，去掉新建与目录路径。启动器翻页共用绘制使用的页容量，
  支持箭头和双向滚轮。商店「任务队列」显示等待卸载与正在卸载，保留排队和取消。
- 文件选择器按独立原型支持选择与确认、返回上一级、大小列、滚动及保存名称输入。
  `.ttf` 从 Files 进入字体安装器，先预览再为当前账户安装。Fontconfig 已在宿主、
  appd 沙盒和 Loupe 的 Flatpak 运行时通过验收。PhotoCraft 和 LibreOffice 的字体菜单尚待实际应用验收。
- 1207 VirtualBox VM 用临时 appd 验证微信登录窗口、WPS 首次启动许可窗口、Zoom 欢迎页。
  Zoom 服务区仍报错。PPSSPP 越过 X11 初始化后要求 OpenGL 2.0，改用 Vulkan 后显示主界面。
  appd 对 VirtualBox 上的该 Flatpak 默认传入 Vulkan，保留用户显式指定的渲染参数。
  QQ 音乐 1.1.8 的 AppImage 内置 Electron 8.2.1／Chromium 80，二进制直接依赖 X11。
  从 1207 VDI 只读提取原包后，在独立的 WSL Aurora 会话对照验证：默认 AppImage 沙盒
  只提供 Wayland，应用报 GTK `cannot open display`。仅接入独立测试 XWayland 的 socket 后，
  合成器记录到 `qqmusic` 的 X11 窗口。测试进程保持离线，窗口内容为白屏，日志出现
  `ERR_INTERNET_DISCONNECTED`。旧包的发行版兼容方式及联网、播放仍待验证。
- 虚拟机原有系统二进制保留。已用临时测试二进制验证，发行镜像未重建。

### 应用管理、镜像回归与桌面交互（2026-12-08）

- 商店「已安装」读取 AppImage 登记以及账户级和系统级 Flatpak。当前账户安装的应用提供卸载，以实际 AppImage 文件名或完整 Flatpak ref 为目标，保留应用数据。启动器右键打开同一卸载确认页。
- Chromium 下载历史点击 AppImage 通过系统 MIME 关联进入 Aurora 安装器。Aurora Portal 提供原生「打开方式」和文件夹选择。原生宿主应用经系统 Portal 接收所选路径，Flatpak 由系统 Portal 导出权限，Aurora appd 使用自己的文件交付机制。
- Fedora 44 虚拟机中，VS Code 1.149.0 的宿主构建和 Flathub 版均使用 Aurora 选择器打开文件和文件夹。Flathub 版由 `aurora-appd` 正常启动并打开测试文件。「检查更新」的无更新提示由 VS Code 调用 Electron 的消息框。测试配置设为 `"window.dialogStyle": "custom"` 后由 VS Code 工作台绘制该提示。
- GNOME Text Editor 从预装清单和离线仓库移除。文本与 Markdown 默认使用 Aurora Editor。已有系统迁移预装的 Flathub 系统版，保留账户级部署和应用数据。
- 指定 Live ISO 内微信因缺少 libatomic.so.1 无法启动。镜像加入 libatomic。将新版安装到虚拟硬盘后，以原 AppImage 在 appd 沙箱中启动，授予联网权限后显示登录二维码。未使用个人账号扫码。
- 修复字体扩展的导出目录，journal 保留 Flatpak 原始错误。虚拟硬盘全新启动时安装了字体扩展，`aurora-flatpak-fonts.service` 正常退出，系统以 SELinux enforcing 模式解锁并进入桌面。
- ISO 已包含 Fcitx 5 的全拼与双拼引擎。搜狗 4.2.1.145 依赖 Fcitx 4，还安装 X11 会话和自启动项。下一步优先验证已有双拼、离线词库与 Rime。隔离引擎的宿主接入需覆盖崩溃回退、卸载、回滚和密码字段，在这些路径验证前继续使用镜像中的受信任输入法服务。
- 本地验收镜像为 `out/iso/desktop-followup-final/aurora-live.iso`。在 QEMU 中从 UEFI 进入图形安装器，安装到空白虚拟硬盘，移除镜像后重启并解锁，终端中 `systemctl --failed` 为零项。旧系统原地升级尚未验证。

### 第三阶段多屏与设计交付（2026-12-08）

- 每个输出建立独立丝带、Dock、命中区与滚动状态。副屏 Dock 的菜单和启动器
  在本屏打开。拔掉虚拟输出后移除对应的 Shell 表面，重新接入可恢复。
- 拖动窗口松手时按指针所在输出定位，在目标屏为丝带和 Dock 保留空间。
  Wayland 的全屏控制条绑定窗口和输出，指针需到该屏上边缘才唤出。
  即使主屏另一窗口有焦点，点击控制条仍退出副屏窗口的全屏并恢复原几何。
- 独立日历、高对比与 125%／150% 大字号的原型和 PNG 在设计仓库。
  原生日历、系统级无障碍、独立工作区和物理 DRM 验收仍待开发或验证。

### Alt+Tab 和剪贴板历史（2026-12-08）

- Alt+Tab 在当前输出和工作区按最近聚焦顺序列出窗口，复用合成器的窗口纹理。
  Tab 循环、Shift 反向、松开确认，Esc 取消。最小化窗口可恢复，同一应用的窗口独立列出。
- `Super+V` 启用后记录普通文本、链接和 PNG，锁屏暂停采集，敏感选区跳过。
  点击、数字 1–4 和键盘焦点均能恢复历史条目，通过 WLR data-control 重新拥有真实选区。
  写入处理完成后关闭弹层，成功提示不携带条目内容；清空历史保留系统选区。
- 保存采用同目录的私有临时文件与原子替换。每条文本 256 KiB、PNG 8 MiB，合计 32 MiB，
  50 条或 7 天。原有文本文件可读取，升级后的历史记录需显式启用。
- WSL2 通过 `just check`、`just clipboard`、`just switcher`、`just desktop-interaction`、
  `just capability-gate`、`just lock` 和 `just i18n`。剪贴板由独立 Wayland 客户端回读文本与 PNG；
  切换器覆盖最小化恢复、退出全屏、深浅主题、四强调色及减少动效、减少透明度。

### 应用会话、商店安装与全屏恢复（2026-12-07）

- XWayland 就绪后，Aurora 把实际的 `DISPLAY` 注册到 D-Bus 和 systemd 的用户会话。
  Shell 只共享 X11 socket 目录，appd 将实际显示号交给 Flatpak，根据应用已有权限连接。
- 商店的安装、排队和取消由用户会话服务管理。关窗口后继续安装，重开时有活跃安装会直接显示队列。
- Wayland 窗口退出全屏恢复原坐标、尺寸及最大化状态，旧尺寸缓冲区不会抢占窗口恢复布局。
  Wayland 和 X11 的非全屏窗口位置受所在显示器的丝带下边缘约束。

### 第三方应用启动与桌面操作（2026-12-07）

- 微信 4.1.13 的 AppImage 外壳会调用 `pkexec` 安装到 `/opt`。Aurora 识别这类包后，
  在原有 appd 沙箱内校验并解包应用载荷，直接运行微信。已安装的包仍可启动，WSL2 用用户提供的包验证到登录页。
- Flathub VS Code 的命令行启动器默认在拉起窗口后退出。启动参数加入 `--wait`，让 Flatpak
  应用和联网授权监督器跟随实际窗口的生命周期。真实 1.149.0 用无调试参数的启动路径复测。
- Dock 的运行应用菜单新增「强制关闭」。合成器优先终止匹配窗口的应用 scope，无 scope 时
  通过 pidfd 终止窗口进程。标题栏的普通关闭继续走应用的关闭请求。
- Files 单击选择，双击打开。Ctrl 切换单项、Shift 连续多选，列表和网格都支持从空白处拖框。
  无默认应用时显示「打开方式」，无候选时显示提示。下载的安装包仍可通过双击进入系统安装器。
- PhotoCraft 在旧体验虚拟机的窗口位置为屏幕左上角，客户端自绘标题栏被丝带遮盖。
  Wayland 窗口恢复时按所在显示器的可用区定位，拖放后保持标题栏可达。

### 快捷设置与文件管理器「最近／星标」

- 快捷设置通过 NetworkManager 切换 Wi-Fi、通过 BlueZ 切换蓝牙适配器、通过
  TuneD 的 Power Profiles 接口切换节能。离开节能时恢复切入前的模式。状态以
  服务返回为准，D-Bus 操作在绘制线程之外，缺少对应设备或服务时禁用磁贴。
- 「投屏」在检测到可用的 Wi-Fi Direct 设备时打开镜像中的 GNOME Network Displays。
  无线显示器由发送端选择，开始共享仍走 Aurora 的 ScreenCast 同意卡。Portal 支持
  带指针的单显示器视频，发送端使用 OpenH264。真实电视配对、延迟和音频待硬件验证。
- Files 的「最近」合并 Aurora 打开的本地文件和桌面 XBEL 记录，按可用的访问时间排序。
  「星标」通过右键添加或取消，支持文件和文件夹。两个位置都保留回退／前进与实际路径，
  设置文件原子保存这些条目，普通设置写入能保留已更新的收藏和历史。
- WSL2 已通过 `just check`、`just files-collections`、`just files`、`just files-ops`、
  `just quick-switches`、`just open-with` 与 `just screencast`。Fedora 44 仓库确认有
  Network Displays、tuned-ppd 及 OpenH264。`just image-layout` 使用已有的本地 Flatpak
  离线仓库进行暂存时发现该仓库复制后的配置与对象为组／全局可写，尚未完成镜像验收。

### 应用启动、输入与下载定位（2026-12-07）

- Flathub VS Code 在 Aurora 的 Wayland 会话中默认选择 Wayland 后端。
  AppImage 启动保留包内 AppRun 的 Electron 选项，旧安装也可读取对应元数据。
  已用真实 QQ、ZCode 和 Flathub VS Code 验证窗口启动。
- AppImage 登记保存 `StartupWMClass`，旧清单可按应用名匹配。Dock 和应用列表复用
  该匹配，ZCode 在未固定时显示包图标，从应用列表选择会激活现有窗口。
- DRM 和嵌套后端转发滚轮，Wayland 与 XWayland 窗口共用四角缩放命中和光标。
  新版商店沿用其侧栏与列表展现安装队列，Dock 底部去掉头像。
- 浏览器通过 `FileManager1` 打开 Files 并选中下载项。安装器在确认前读取
  AppImage 和 Flatpak 捆绑包的本地图标，沿用现有的图标槽。

### 默认应用、窗口切换与输入回归（2026-12-07）

- 镜像和 Live ISO 验证 Chromium、Loupe、Showtime、Decibels、GNOME Text Editor 的
  系统部署、Flathub 来源和桌面入口。应用列表与 Dock 优先读取应用导出的品牌图标，
  支持 Chromium 的 PNG 和四款 GNOME 应用的 SVG。Files、Terminal 和 Settings 随镜像提供桌面入口。
- 应用列表与 Dock 共用窗口激活逻辑，匹配 desktop ID、Flatpak ID、`StartupWMClass`
  和旧版 Aurora ID。激活现有窗口会切换工作区、恢复最小化并调整层叠顺序。
  固定顺序保存在 `settings.json`，取消固定后仍运行的应用会保留到窗口关闭。
  右键菜单采用 `prototype.html` 的 `.app-menu`，点击启动器空白关闭应用列表。
- Settings portal 提供窗口按钮布局，真实 Chromium 的原生标签栏显示最小化、最大化和关闭。
  Wayland 客户端的最小化请求走现有窗口动画，从 Dock 可恢复。终端将 fcitx5 提交的文字送入
  PTY，商店搜索支持中文输入与焦点光标，编辑器按实际字形宽度放置光标和候选窗。
- 智能中心的全屏遮罩按 `.veil` 只压暗，`.drawer` 本身的模糊与面板一起移动和淡出。
  `just smart-centre` 检查 402 px 边界及关闭中的遮罩亮度。原型菜单及 28 张基准图
  在设计仓库的 `aurora-studio/screens/app-menus/`。

### 通用应用安装器（2026-12-07）

- `aurora-app-installer` 识别 `.AppImage`、`.flatpakref` 和 `.flatpak`。
  Files 和两种系统 MIME 入口共用同一 Wayland 窗口与八态操作。
  `aurora-appimage install/list/remove` 与 `aurora-flatpak --describe` 继续可用。
- `aurora-app-installer` 的后端接口处理检查、安装、进度和启动目标。
  AppImage 继续使用原有的私有暂存与回滚。Flatpak 按用户安装处理依赖、进度和取消，
  确认替换以 ID、架构和分支为准。「立即打开」经 appd 进入刚安装的分支。
- Flatpak 的取消以事务结果为准，已部署的依赖可能保留。系统包格式可接入独立后端，
  其权限与系统部署仍遵循 bootc 边界。
- WSL2 Ubuntu 24.04 通过 `just check`、`just flatpak-installer`、`just appimage`、
  `just appimage-ui`、`just flatpak`、`just open-with` 与 `just image-layout`。
  Flatpak 场景使用本地签名仓库实测两种文件、运行时依赖、替换、取消及 appd 的启动参数。

### 本地 AppImage 与 Flatpak 安装入口（2026-12-07，早期实现）

- Files 双击 `.AppImage`、`.flatpakref` 或 `.flatpak` 经 `aurora-open` 启动镜像中的固定安装器。
  这条路径支持大小写扩展名，不要求用户先设置 MIME 默认应用。
- 捆绑包用 libflatpak 读取应用分支、运行时和内嵌权限，引用文件明确提示权限由远程包决定。
  确认后调用 `flatpak --user install`，由 Flatpak 解析引用和运行时来源。
  进度支持真实 CLI 输出中的多步骤百分比，安装错误会显示 Flatpak 的错误信息。
- `just flatpak-installer` 使用隔离的本地签名仓库，验证双击确认、捆绑包权限预览、
  两种 Flatpak 文件的实际用户安装以及引用文件的运行时依赖。

### AppImage 图形安装器（2026-12-07）

- 用户授权补齐设计并开发后，在 `Aurora_Design/aurora-studio/appimage-installer.html`
  与 `docs/appimage-installer.md` 交付八状态、尺寸、九语言文案与 35 张基线。
  设计原型和截图仍在设计仓库，未复制进发行版资源目录。
- `aurora-appimage FILE.AppImage` 打开原生确认窗口；文件管理器双击经 `aurora-open`
  直接启动同目录的固定系统安装器，不再把安装器放进普通应用的沙盒内。
  用户自建的同名 desktop 文件不能借此绕过沙盒；显式 Open With 只信任镜像中的固定项。
- 窗口检查、确认、替换确认、复制进度、成功、失败、取消确认和已取消均已实现。
  默认操作为取消，点击安装后才写入；已有安装单独确认替换，成功后可经 appd 打开。
  按 Tab/Enter 操作按钮，Esc 与标题栏关闭在安装中先确认取消。
- Type 2 AppImage 不需要先加执行权限。安装器固定已检查的文件描述符，复制到私有
  临时目录，调用系统 `unsquashfs` 仅读 desktop/PNG 数据，不执行下载文件的 runtime。
  解包设超时和资源上限，拒绝越界路径/符号链接，写入时序列化并保留回滚备份。
  取消和失败保留旧版本及原下载；Wayland 断连时停止后台任务。
- 构建镜像、开发依赖和 CI 增加 `squashfs-tools`。保留 install/list/remove 命令行入口；
  Type 1 与伪装成 AppImage 的脚本会被拒绝，不作为可运行代码读取元数据。
- 验证：`just check`、`just appimage`、`just appimage-ui`、`just open-with` 和
  `just image-layout` 通过。安装器与打开入口共 16 个针对性单元测试通过；原生场景
  覆盖取消/继续、窗口断连、伪装脚本、替换确认和“立即打开”的 appd 路由。
  设计原型 35 张基线的资源、溢出、交互和 SHA-256 清单检查通过。
  使用 AppImageKit 官方发布的真实 `appimagetool.AppImage` 补验数据读取、安装、列表、移除，
  读出名称和 PNG 图标；下载 SHA-256 为
  `b90f4a8b18967545fda78a445b27680a1642f1ef9488ced28b65398f2be7add2`。
  本轮未重建 ISO，也未对不同 AppImage 自身的运行依赖作全面兼容性验收。

### 密码输入光标与浏览器窗口协议（2026-12-07）

- 锁屏密码栏补齐输入光标与 `.lock-input:focus-within` 描边，空密码也显示输入位置。
  输入后光标随圆点前移；减少动效时常亮，电源确认获得焦点时隐藏。
  `just lock` 在 1440×900 检查空密码、已输入、深浅主题、四强调色、减少动效和减少透明。
- Wayland toplevel 现在声明最大化、最小化和全屏能力。先前能力集合为空，
  Chromium 等自行绘制标题栏的客户端会据此隐藏窗口按钮。
- xdg-popup 接入 positioner、重新定位、键盘/指针 grab、独立于父窗口的绘制与命中，
  并发送帧回调。菜单不会被父窗口圆角纹理裁掉；锁屏前解除菜单 grab。
  `just xdg-popups` 检查能力声明、位置、越界菜单绘制、帧回调、点击、外部关闭，
  以及菜单打开时锁屏仍可接收密码并解锁。
- 本次排查时 AppImage 仅有无窗口的命令行入口。后续用户授权补齐设计与实现，
  现状见上方“AppImage 图形安装器”，普通第三方应用仍经 appd 启动。
- 验证：WSL Ubuntu-24.04 的 `just check`、`just lock` 与 `just xdg-popups` 通过。
  `just csd`、`just double-click` 与 `just minimize` 也通过；旧点击钩子改为等待窗口
  开场动画稳定后再点击，避免在映射第一帧点到尚未移入目标位置的标题栏。
  当前 WSL 没有安装 Chromium，真实 Flathub Chromium 的菜单与窗口按钮仍需镜像内复验。

### 桌面验收回归（2026-12-07）

- 镜像使用官方 Flathub 安装 Chromium 和四个默认应用。构建时读取应用实际依赖，通过
  `flatpak create-usb` 打包签名提交。首启优先 sideload，缺少离线仓库时联网安装，
  安装来源保留为 Flathub，便于以后更新。启动器打开时刷新应用注册表，Dock 启动前
  重新查找导出项。Chromium 注册为 HTTP、HTTPS 和 HTML 的系统默认应用。
- 商店默认读取 Flathub 官方热门应用。发起安装前确认用户级 Flathub remote 已注册。
  桌面会话通过 `xdg-user-dirs-update` 为已装系统的现有账户和新账户初始化下载、
  图片、文稿等标准目录。
- 桌面锁屏从会话进程启动，开机和桌面锁屏都可以让 PAM 调用系统密码校验助手。
  锁屏渲染光标，密码栏箭头提交密码。右上角头像菜单新增睡眠、重启、关机入口。
  重启和关机经过可取消的 30 秒确认。Dock 高亮、提示和点击共用应用项标识。
- 单屏 DRM 的输出覆盖原生尺寸场景时，直接交给呈现器，省去一轮全屏清屏和拷贝。
  已有 `Aurora-Live` 日志显示 VMSVGA 3D 启用，Windows 宿主回退到 Hyper-V/NEM。
  新版 VirtualBox 来宾帧率及来宾实际 EGL 驱动需要在新镜像上测量。

### 安装镜像与桌面交互复验（2026-12-07）

- 安装镜像默认必须包含 Flathub 签名的 Chromium 离线引用。修复了
  Flatpak 运行时检查中的无效参数，下载或验证失败会中止构建。Live 安装环境
  将离线仓库保留在内嵌的安装载荷中，镜像采用 ISO 9660 Level 3。
- 首次引导语言列表在页脚上方滚动，鼠标可完成四步设置。日历按设计对齐
  324px 面板，日期选择有独立描边，点击桌面或其他窗口会关闭日历。
- 商店首页有独立深浅参考，安装按钮靠近应用详情。默认推荐来自 Flathub。
  用户安装采用官方稳定引用，启动时不再并行刷新 Flatpak 元数据。
- 动画中的窗口用实际绘制位置命中，已记住的最大化窗口可回到普通尺寸。
  桌面电源操作由活动登录会话调用 logind，锁屏也提供睡眠、重启、关机。

### 第三方应用启动复验（2026-12-07）

- 系统服务管理的 Shell 显式继承用户 D-Bus 会话地址。断网虚拟机中已验证从 Dock
  点击离线安装的 Chromium 可以打开新标签页。
- AppImage 启动按 ID 找到已安装的文件，只读挂载该文件后在原有沙盒中解包并运行。
  真实 QQ AppImage 可安装并读出应用名称，旧版启动路径在沙盒中报找不到文件。
  QQ 的包内桌面入口声明 `--no-sandbox`。在断网虚拟机的 Aurora 沙盒内，手动传入
  该参数和 `--ozone-platform=wayland` 后验证 QQ 窗口，默认启动器维持现有参数。

### 安装进度、默认应用与商店安装队列（2026-12-07）

- 安装器使用安装脚本的阶段信号与目标磁盘写入计数。没有真实百分比时显示活动段和
  已用时间，不根据日志行数估算百分比。减少动效时活动段保持固定。
- 制作 bootc 镜像时用签名缓存预装 Chromium 和四个默认应用。首次部署直接带入
  `/var/lib/flatpak`，本地归档只在构建阶段挂载。已用断网的 `bootc install` 实测，
  目标磁盘第一次启动前已有 Chromium 的安装记录和桌面入口，更新来源仍是 Flathub。
- 商店两条安装事务并行，多出的请求按提交顺序排队。队列页可单独取消等待项或停止
  正在安装的任务。卸载独占事务，用户级 Flathub 注册只在初始化时串行。
- VirtualBox 里的 Firefox 运行审计确认 `network=false`。早期会话曾在策略文件
  缺失时为 Firefox 和 Chromium 写入联网许可。

### 应用首次联网授权（2026-12-07）

- 系统会话不再预写浏览器许可。Aurora 启动的第三方应用没有已配置策略时，
  首次发出 IPv4 网络请求会触发系统弹窗。允许前数据留在隔离环境，允许后
  应用能在本次运行中重试。Flatpak 的宿主 Portal 创建的子沙盒仍是离线状态。
- 「仅本次」随进程结束失效，「始终允许」和「不允许」写入现有每应用策略。
  旧策略继续优先，已安装的系统不会自动改写既有配置。

### 窗口阴影、中文输入与摄像头授权

- Wayland 客户端提交的窗口几何会排除 Firefox 等应用自带的阴影边缘。
  Aurora 对可见窗口画现有系统阴影，并让指针和输入法位置继续对应原始表面坐标。
- 系统镜像打包 Fcitx5 和拼音组件，输入法服务首次启动时生成默认拼音分组。
  Aurora 文本编辑器通过 text-input-v3 接收提交，测试在真实 Fcitx5 下输入「你好」。
- 摄像头使用 XDG Desktop Portal 的 Access 请求。Aurora 渲染系统卡片，
  门户保存明确的允许或拒绝。直接访问设备与麦克风套接字仍按各自的权限工作。

## Environment

| Item | State |
|---|---|
| Host | Windows 10 22H2 (19045), 6 cores / 24 GB, home edition |
| WSL2 | **Working**: features enabled, kernel 6.18, WSL 2.9.13 MSI installed |
| WSL distro | `Ubuntu-24.04` imported from Canonical's Noble rootfs, version 2 |
| Linux toolchain | Rust 1.100.1 + rustfmt + clippy; all `setup-dev.sh` packages installed (wayland/EGL/GLES/drm/gbm/libseat/libinput/xkbcommon/libpam/libclang/just/imagemagick) |
| Windows Rust | rustup + stable 1.100.1 + MSVC 2022 (kept for cross-checks) |
| QEMU | Not installed (VM harness scripts exist but are unverified) |
| VirtualBox | 7.2.8; `Aurora-Live` displays the installer with VMSVGA + 3D |
| Git | `main` tracks `https://github.com/whitecostume/linux_ai` (private) |
| Network | Direct GitHub is blocked; the working proxy is `127.0.0.1:7993`. Ubuntu's official archive hangs, so apt uses the Aliyun mirror |

### Reproducing the build

```bash
# from Windows
wsl -d Ubuntu-24.04
# inside
export CARGO_TARGET_DIR="$HOME/aurora-target" LIBCLANG_PATH=/usr/lib/llvm-18/lib
cd /path/to/aurora-linux
just check          # fmt + clippy + unit tests
just verify         # check + 18 smoke scenes
```

Environment helpers added for WSL:

| Script | Purpose |
|---|---|
| `scripts/wsl-bootstrap.sh` | install everything in a fresh imported rootfs (mirror-aware, `AURORA_APT_MIRROR`) |
| `scripts/wsl-run.sh` | `env` / `check` / `clippy` / `test` wrappers with the right paths |
| `scripts/wsl-test.sh` | run one `just` recipe with software rendering and an isolated `XDG_RUNTIME_DIR` |
| `scripts/wsl-suite.sh` | run several recipes and print PASS/FAIL |
| `scripts/wsl-script.sh` | run a `scripts/test-*.sh` directly with the toolchain env |
| `scripts/wsl-as-user.sh` | run a recipe as an unprivileged user (the sandbox test needs uid != 0) |

WSL quirks worth remembering:

- `/proc/<pid>/exe` is unreadable for root, so executable-identity checks take
  the "untrusted" path; the trusted-capability tests must accept a rejection at
  any gated bind (see `layer-trust`).
- There is no systemd user manager: `AURORA_APPD_NO_CGROUP=1` skips the cgroup
  assertions, and the sandbox test must run as a normal user.
- WSLg's `XDG_RUNTIME_DIR` is owned by uid 1000; running as root requires a
  private dir or `dbus-run-session` fails.

## Milestone state

| Milestone | State | Notes |
|---|---|---|
| M0 | done | workspace, motion tests, type specimen, three compositor backends |
| M1 | done | DRM/libseat/libinput/GBM, xdg-shell, SSD/CSD, frame clock, multi-output, fractional scale, linux-dmabuf, runtime display configuration, **DRM connector hotplug**, **xdg_toplevel fullscreen**; libinput gestures stay in M2 |
| M2 | done | spring animations, Win11 snapping, Mica, Acrylic, touch and touchpad swipes, pinch/hold forwarding, velocity handoff (physical-touchpad validation still pending) |
| M3 | done | shell, launcher, workspaces, overview, notifications, settings, terminal, IME, document portal |
| M4 | done | lock screen, OSD + control centre, file manager MVP, session restore, XWayland, Network/Sound settings, **Display settings with live scale changes**, **power menu (sleep/restart/shut down via logind)** |
| M5 | done | app space, seccomp, policies, Flatpak, cgroups, audit, trusted capabilities, **portal frontend + document portal + Aurora backend wired into the session**, **cgroup-keyed capability identity and socket gates**, **Flatpak update orchestration through `org.aurora.Update1`**, **RemoteDesktop portal with consent and portal-only input injection**, **Clipboard portal over RemoteDesktop sessions**, **ScreenCast portal with a trusted screencopy → PipeWire producer** |
| M6 | ~88% | `org.aurora.Update1` + polkit + CLI, **bootc image build**, **signed-update gate**, **Updates tab**, **installer-created account + session template**; missing a published signed image |
| M7 | ~85% | installer, first-run wizard, **bootc image + true live installer ISO**, **first-boot account/PAM/session wiring**, **performance gate**, **boot lock screen + kiosk installer**; missing a hardware/render-node boot test and a published signed image |

## P0 experience baseline (in progress)

The development plan (`docs/development-plan.md`) was confirmed on 2026-12-03:
registry `ghcr.io/whitecostume/aurora`, the 1.0 boundary as written, and "no
real hardware, mark those items code-complete / pending hardware". P0 items
landed so far:

- **N1 boot lock screen.** `aurora-lock --boot` runs before any desktop
  exists. `aurora-session.sh` starts the compositor in the background, waits
  for its socket, runs the lock client, and only writes
  `$XDG_RUNTIME_DIR/aurora-unlocked` after PAM accepts the password;
  `aurora-shell@.service` has a second `ExecStartPre` that waits for that
  marker, so the panel cannot exist behind the lock. A lock that exits without
  authenticating (compositor gone, protocol error) exits 2 and the launcher
  tears the session down without starting the wizard or the shell. The wizard
  moved from `--spawn-firstrun` to a direct `aurora-firstrun` start after the
  unlock. `AURORA_SKIP_BOOT_LOCK=1` is the documented development/recovery
  escape hatch.
- **N2 power menu.** New crate `aurora-power` calls logind on the system bus
  (`Suspend`, `Reboot`, `PowerOff`, each `interactive=true`; `--available`
  maps to the matching `Can*` call, `--dry-run` prints the exact call). The
  control centre has Sleep / Restart / Shut down buttons that spawn it. The
  shell never calls `reboot` itself, so logind's polkit check and the bootc
  finalize hook still run.
- **N3 installer kiosk.** The installer creates its window with
  `WindowDecorations::None`, requests fullscreen, and ignores close requests
  (there is no desktop behind it on the live medium).
- **S8 password zeroize.** `aurora-installer`'s password fields are
  `TextInput` values created with `with_masked(true)`; a masked `TextInput`
  wipes its buffer on drop, and the install thread receives a
  `Zeroizing<String>` copy that is cleared when it finishes.
- **N5 shared text input.** `aurora_text::input::TextInput` is a pure state
  machine (character indices, not byte offsets) with a caret that blinks on a
  530 ms clock and resets on every edit, Shift/pointer selection, word jumps,
  Home/End, Delete, `Ctrl+A/C/X/V`, per-field character filters
  (`Any`/`Alphanumeric`/`Account`/`Graphic` plus explicit rejects), a character
  limit and optional lower-casing. `draw_text_input` shapes with the same
  font settings as `rasterize`, so the caret lands on the glyphs; it renders
  into its own canvas and composites that in one go, which clips horizontally
  scrolled text to the field. The installer's account, password, confirmation
  and disk-name fields all use it (pointer press places the caret, drag
  selects, Shift-click extends), which is what `just text-input` drives
  through real key events from the compositor. `aurora_text::clipboard`
  (behind the `wayland-clipboard` feature) holds the `wl_data_device` bridge
  for hosts that publish to the session clipboard.
- **N4 开机加载页。** 按设计仓库的 `boot.html` 和 1440×900 基准图实现。
  Plymouth 使用 `two-step` 绘制 Studio Dark 壁纸、极光标志、Inter 字标和
  原生进度条。构建 bootc 镜像时会重新生成 initramfs，把主题和虚拟机显示
  驱动放入切换根分区前的启动阶段。交接 DRM 时保留最后一帧，桌面锁屏或
  安装向导接着绘制。新安装和 Live ISO 默认隐藏 GRUB 菜单，Esc 可打开
  恢复菜单。内核及服务日志保留在日志系统中，Live ISO 可用
  `AURORA_LIVE_SERIAL_CONSOLE=1` 生成串口调试版。
  QEMU EFI 抓帧覆盖了 1440×900 加载页、Esc 菜单和启动锁屏。缺少虚拟机
  请求的 1280×800 时，DRM 改用最接近的 1280×768，避免回退到 5120×2160。
- **`xdg_toplevel` fullscreen.** New `Window::fullscreen` state: the
  compositor stores the decorated geometry, sizes the window to the output,
  sets `fullscreen` and unsets `maximized`, refuses move/resize requests while
  fullscreen, and treats the window as undecorated (`Window::decorated()`)
  everywhere the frame, title, shadow, Mica and hit-testing are decided. This
  is what the kiosk installer needs and any media player/game will use.

Tests: `just lock` (boot-lock exit codes), `just osd` (power row + the exact
logind calls), `just installer` (fullscreen request), `just fullscreen` (new),
`just text-input` (new: caret, masked typing, enabled Continue and erase
button), `just boot-splash` (1440×900 开机画面、引导参数和安装布局),
`just image-layout`, plus the usual
`fmt`/`clippy`/unit tests (122 of them).

## P1 application ecosystem (in progress)

- **`crates/aurora-apps`** is the single application registry. It reads
  `$XDG_DATA_HOME/applications`, each `$XDG_DATA_DIRS/.../applications`, the
  Flatpak export directories and `~/.local/share/aurora/appimages`, and
  produces `AppEntry` values with a parsed `Exec` (field codes dropped), icon
  reference, categories, MIME list and an `AppSource`
  (`System`/`Flatpak`/`AppImage`). XDG precedence is honoured, including
  `Hidden=true` masking an earlier entry; `NoDisplay`, non-`Application`
  types, a missing `TryExec` and `OnlyShowIn`/`NotShowIn` filters are
  skipped. `Registry::search` matches name, id and category;
  `for_mime`/`default_app` read `[Default Applications]` from `mimeapps.list`
  before falling back to the first claiming entry, and `find_icon` walks the
  hicolor/Adwaita/breeze theme directories. Twelve unit tests cover the
  parsing, precedence, search, MIME, AppImage discovery and icon lookup.
- **N6 application grid.** The launcher's Apps mode is now a fullscreen
  surface sized from the compositor's `wl_output` logical size instead of a
  520×400 card: a dark scrim, the Aurora wordmark, a shared `TextInput` search
  field, and a grid of 112×124 tiles (56 px icon, name, source) that pages
  with ‹ › and keeps keyboard Up/Down/Return working. Icons are decoded from
  the theme's PNGs and scaled; an entry with no icon falls back to a fixed
  tinted square with its initial, so a Flatpak missing an icon is still
  recognisable. `just app-grid` renders the unfiltered grid from a fixture
  application tree (two PNG icons, one missing icon, one AppImage) and a
  filtered one after typing `zebra` through the compositor's key injection.
- **N9 default handlers and Open With.** `aurora-apps` gained
  `Registry::mime_of` (`xdg-mime` when present, else an extension table that
  handles compound archives like `.tar.gz` before `.gz`),
  `configured_default_app` (a *chosen* default, distinct from
  `default_app`'s "first app that claims the type" fallback),
  `open_with_candidates`, `set_default` (atomic rewrite of
  `$XDG_CONFIG_HOME/mimeapps.list` that preserves every other section) and
  `user_mimeapps_path`. New `crates/aurora-open` is the single entry point:
  `--mime` prints the type, `--candidates` lists handlers, `--with <id>`
  forces one, `--set-default <mime> <id>` remembers a choice, `--dry-run`
  prints the command, and an unhandled type exits **3** so callers can tell
  "nothing can open this" from "the launcher failed". Every launch goes
  through `aurora-appd`, so the app stays sandboxed (Flatpak apps use appd's
  flatpak path rather than re-running `flatpak`). `aurora-files` now opens
  files on double-click or Return: a configured default starts immediately,
  and when apps merely claim the type it shows a centred Open With card
  (candidate rows, Cancel / Always / Open) where "Always" also writes the
  default. `AURORA_FILES_OPEN` is the test hook that activates one path
  without pointer aiming. `just open-with` covers the CLI rules end to end
  (MIME, candidates, exit 3, the sandboxed command, a saved default that
  survives rewriting another type) and renders the dialog.

- **N11 AppImage installer.** An AppImage is one executable, so `aurora-apps`
  now reads a manifest beside it: `aurora_apps::AppImageManifest` holds the
  payload's name, comment, icon file name, categories, MIME types and version,
  and `read_appimage_manifest`/`write_appimage_manifest` (atomic) move it in
  and out of `<stem>.json`. Without a manifest the registry falls back to the
  filename, and a corrupt manifest does not stop the app from appearing.
  New `crates/aurora-appimage` does what a person would otherwise do by hand:
  `install` runs the payload's `--appimage-extract` in a scratch directory,
  reads the `.desktop` file (including localized names and an `Icon=` that is
  either absolute or found through the payload's icon theme), copies the image
  and its icon into `~/.local/share/aurora/appimages`, marks the copy 0755 and
  writes the manifest; the registry then lists it with the payload's own name
  and icon. `list` and `remove` manage the installed set, and `--dry-run`
  prints the destination and metadata without touching anything. The image
  ships `/usr/share/applications/aurora-appimage-install.desktop`, registered
  for `application/x-executable`, so double-clicking a `.AppImage` offers the
  installer through the N9 path instead of "no application". `just appimage`
  builds a fake AppImage that really answers `--appimage-extract`, then checks
  the install (name/icon/version read from the payload, executable copy, no
  leaked scratch directory), registry pickup, the metadata-less fallback and
  removal.

- **N8 native editor.** `aurora_text::Document` is the multi-line editing
  model: a `Vec<String>` of lines with a `(line, column)` caret where columns
  are **character** indices, so CJK text moves one step per character and a
  caret never lands inside a UTF-8 sequence. It covers insertion, newline,
  backspace/delete across line boundaries, vertical movement that clamps to
  shorter lines, word jumps, Shift selection, select-all, cut/copy/paste,
  find (case-insensitive, wrapping, recomputed after edits), and save that
  preserves whether the file ended with a newline. Undo/redo is snapshot based
  with the grouping a person expects: a run of typed characters is one step,
  and a caret move, delete or paste ends the run. Twenty unit tests cover it,
  including a genuine cross-line delete bug the tests caught (a `truncate`
  followed by a now-out-of-bounds `drain`).
  `crates/aurora-editor` is the window: toolbar with the file name and a
  shortcut hint, line-number gutter, monospace text with selection and find
  highlights, a blinking caret, a status bar (`Ln/Col`, line count,
  modified/saved) and a find bar. Keys are the desktop conventions
  (`Ctrl+Z/Y`, `Ctrl+A/C/X/V`, `Ctrl+S`/`Ctrl+Shift+S`/`Ctrl+O`,
  `Ctrl+F`/`F3`/`Shift+F3`, Shift-extended movement, PageUp/Down). Open and
  save-as use a small centred path prompt instead of the portal picker, which
  would need a portal session to save a file the user is already editing.
  Closing with unsaved changes keeps the window open and says so; `Ctrl+Q`
  discards. The image ships `aurora-editor.desktop` claiming `text/plain` and
  `text/markdown`, so `aurora-open` resolves a `.txt` file to it (verified by
  `just editor`, which also renders the window and checks the toolbar, gutter,
  body text and status bar).

- **N10 Flatpak installer.** `aurora_apps::flatpak` parses both a
  `.flatpakref` and the embedded metadata libflatpak reads from a bundle.
  The bundle's binary ref supplies the application branch. Its `[Context]`
  supplies the permission preview, with high-risk rows in red.
  `--describe` prints the metadata without opening the window. The image
  ships `aurora-flatpak-install.desktop` for `application/vnd.flatpak.ref`
  and `application/vnd.flatpak`. Files recognizes these suffixes directly.
  Confirmation starts a user-scoped libflatpak transaction. The shared
  installer uses its operation count and progress signals.
  `just flatpak-installer` creates a local signed repo and drives both formats
  through the headless window.

- **D8 Flatpak font injection.** Flatpak applications resolve fonts against
  their *runtime*, not the host, so Aurora's families would be missing inside
  every sandboxed app. They are now injected as a runtime extension:
  `scripts/build-font-extension.sh` resolves each family through `fc-list`
  (Inter, JetBrains Mono, Noto Sans CJK SC/JP, DejaVu Sans/Mono), copies the
  files that live under the declared font sources into
  `files/share/fonts/aurora/<package>/...`, and writes the extension metadata
  naming `org.freedesktop.Platform.fonts.Aurora` against
  `org.freedesktop.Platform/x86_64/<branch>`. The script fails when a family
  is missing rather than shipping an extension that would leave apps falling
  back to the runtime's fonts, and fails when it found no fonts at all.
  `scripts/build-image.sh` builds the tree into the build context and the
  Containerfile copies it to `/usr/share/aurora/flatpak-fonts`; on first boot
  `aurora-flatpak-fonts.service` runs `resources/aurora-flatpak-fonts.sh`,
  which exports the tree into `/var/lib/aurora/flatpak-fonts-repo` and installs
  the extension for the system installation. The unit is idempotent, ordered
  before `aurora-updated.service`, and skips cleanly when Flatpak or the
  platform runtime is absent. `just flatpak-fonts` builds the extension from a
  fixture font tree, points fontconfig at the extension's own font directory
  (the sandbox's search path) and requires Inter / JetBrains Mono / Noto CJK to
  resolve there, then exercises the first-boot installer with a fake `flatpak`
  (including "already installed" and "no runtime").

- **N7 默认 Flatpak。** 镜像的首启安装读取 `/usr/share/aurora/flatpak-repo/repo`
  中的官方签名离线提交。开发镜像可显式设置 `AURORA_SKIP_FLATPAK_REPO=1`，由首启服务
  从官方 Flathub 拉取应用。`just flatpak-local` 用模拟 CLI 检查
  预装清单、镜像布局、已安装状态、已有远端，以及离线仓库不可用时的联网回退。

- **P2 file manager.** The rewrite splits into a tested core and a window.
  `crates/aurora-files-core` owns `Item` (lower-cased extension, display
  kind), `Sort` (per Name/Size/Modified/Type, folders always first, stable
  tie-breaks, click-to-flip semantics), `Browser` (sorting that re-derives the
  selection from paths so the selected *file* survives a reorder, plus a
  clipboard), `Selection` (plain click, Ctrl-toggle, Shift range, Ctrl+Shift
  additive, select-all, arrow stepping, reload-time retain) and `History`
  (back/forward that drop the forward branch on a new visit, parent-as-visit,
  breadcrumbs carrying full paths). Its `ops` module does copy (recursive,
  mode- and symlink-preserving, collisions renamed rather than overwritten),
  move (rename with a copy-then-remove fallback across filesystems), rename
  (validating empty/separator/`.`/`..`/existing before touching the disk) and
  trash (freedesktop `.trashinfo` written *before* the move, percent-encoded
  original path, correctly formatted deletion date), each returning a `Report`
  so one failure does not abort a batch.
  `aurora-files` now renders breadcrumbs, sortable column headers with an
  indicator, size/modified/type columns, a list/grid switch, a context menu, a
  New-folder button, rename and new-folder prompts, and a status bar. Clicks
  honour Ctrl/Shift, `F2` renames, `Delete` trashes, `Ctrl+A/C/X/V` drives the
  clipboard, `Ctrl+Shift+N` creates a folder, and Open With is reachable from
  the menu for files that have a default.
  `just files-ops` renders the list, a size-sorted list, the grid and a
  multi-selection, asserting the toolbar, headers, rows, size column, the
  reordered file rows (folders stay put), the grid tiles and the selection
  highlight. Those states are reached through `AURORA_FILES_SORT`,
  `AURORA_FILES_GRID` and `AURORA_FILES_SELECT`, which call the same code the
  pointer and keyboard handlers call.

  The recycle bin is the other half of `ops::trash`: `list_trash` reads the
  `info/*.trashinfo` records back into `TrashEntry` (original path decoded,
  deletion date, whether it was a directory), skipping malformed records and
  records whose file is gone so one bad entry cannot hide the rest.
  `restore` recreates a vanished parent, refuses to overwrite a name that has
  since been taken (it restores as `name (2).ext` instead), copies across
  filesystems, and removes the record only once the move succeeded.
  `delete_permanently` and `empty_trash` remove the files and their records.
  Ties on the one-second deletion timestamp are broken by the parked name, so
  the list order is stable rather than filesystem-dependent. The window has a
  Trash entry in the sidebar, a trash view whose rows are the deleted items
  (original name, size, deletion date, type, with "N items in the trash" in
  the status bar), and a trash-specific context menu (Restore, Delete
  permanently, Empty trash). `just files-ops` renders the trash view from a
  fixture tree written in the spec's layout.

  The grid previews images through `thumb`: `is_thumbnailable` admits only the
  formats the `image` crate is built with (PNG/JPEG/GIF/WebP/BMP/TIFF/ICO, and
  a leading dot is a hidden name, not an extension); `decode` uses
  `ImageReader` with explicit 8192 px dimension limits so a hostile header
  cannot force a huge allocation; `fit` scales with a triangle filter and
  centres the result in a transparent square (letterbox or pillarbox). The
  cache is keyed by `(path, modified, length)`, so a file edited elsewhere is
  decoded again, holds at most 256 entries with oldest-first eviction, and
  records "no preview" as a value so a corrupt file is not retried on every
  frame. Sources above 32 MB are refused without reading them. The window
  clears the cache when the directory changes and keeps it on a refresh; a
  failed decode falls back to the extension tile. `just files-ops` renders a
  folder with a solid-green PNG and a corrupt one: the grid must contain the
  photo's pixels and the list must not.

  Dragging is in-window: a press on a row arms a drag, moving past 8 px makes
  it active (`DRAG_THRESHOLD`), and Escape cancels it. The drag carries the
  whole selection, so dragging one item out of a multi-selection moves all of
  them. A release over a folder row moves the paths with `ops::move_into`
  (collisions renamed, cross-device copy-then-remove, folder-into-itself
  refused); a release over the sidebar's Home entry moves into `$HOME`; over
  Trash it runs `ops::trash_all`, so the drop writes real `.trashinfo`
  records. Dropping back into the current directory is a no-op. While a drag
  is active the target region is tinted and a label with the file name (or
  "N items") follows the pointer. A release over the already-selected item
  opens it, and a release over one item of a multi-selection collapses the
  selection to it — both wait for the release, so starting a drag cannot
  trigger them. `just files-ops` drives a drag through
  `AURORA_FILES_DRAG=source->folder` (and `->home` / `->trash`), asserting
  the highlighted row, the drawn label, the moved file, the re-read listing
  and the `.trashinfo` record. The in-window gesture is described above;
  cross-window and cross-application drag and drop landed later (see
  "Cross-window drag and drop and MPRIS").

## M1 compositor completion (landed)

The single-output assumption is gone. What was done:

1. **Output model** (`crates/aurora-comp/src/output.rs`) — `OutputState`
   (global, desktop position, logical size, scale, refresh, transform) and
   `OutputLayout` (the outputs plus their bounding box). Six unit tests cover
   placement, normalisation of negative coordinates, hit-testing and
   source-rectangle maths.
2. **Multi-output** — `--output WxH[+X+Y][@SCALE]` adds virtual outputs for the
   headless/winit backends; the DRM backend probes every connected connector,
   assigns CRTCs round-robin and presents each one. The shared scene is
   rendered once per frame and each connector blits its rectangle out of it.
   Windows carry an output index and move it when dragged across a seam;
   maximize/snap use the window's own output; layer surfaces anchor inside the
   output the shell named; lock surfaces are created per output.
3. **Fractional scale** — `wp_fractional_scale_v1` and `wp_viewporter` are
   advertised, per-surface preferred scale is published on map and on output
   changes, and the whole render path takes a `scale` factor (element geometry,
   decorations, shadows, Mica, overview, cursor). `--output-scale 1.5` renders
   a 960x600 framebuffer for a 640x400 desktop and reports exactly 1.5 to
   clients.
4. **linux-dmabuf** — advertised with the renderer's own format list after the
   backend creates its renderer (100 formats on llvmpipe); imports are
   validated against that list. `--no-dmabuf` keeps the `wl_shm` path for
   debugging.
5. **Display settings tab** — lists every advertised output (name, mode,
   refresh, logical size, scale) and draws a to-scale arrangement map.

Tests: `just multi-output` (two outputs, 1920x800 desktop, panel/window stays
on the primary; 1.5 scale scene + protocol probe) and `just settings-display`.

## Runtime display configuration (landed)

The Display tab is no longer read-only:

- `ControlRequest` grew `output`, `scale`, `width`, `height`, `x`, `y` and an
  empty-by-default body, so one struct carries both screenshot and display
  requests.
- `display.list`, `display.scale`, `display.mode` and `display.position` are
  handled in `poll_control`; each mutates `OutputLayout`, republishes the
  `wl_output` state, announces the new fractional scale to a reconnecting
  client, clamps windows into the new desktop and writes the change to
  `settings.json` (`Settings::displays`, keyed by output name).
- Scale on a synthetic output (headless/winit) keeps the logical desktop and
  densifies the mode, so `--size 800x600` at 1.5x renders 1200x900. A real
  connector keeps its mode and shrinks the logical size instead.
- The DRM backend resolves a requested size against the connector's own mode
  list, calls `DrmOutput::use_mode`, recreates the connector target and rolls
  the layout back when the modeset is refused.
- `aurora-settings`: the Display tab has scale presets and an Apply button;
  `--apply-scale N` and `--list-displays` make the same path scriptable.
- Saved display settings are applied at startup by `make_output`, so a chosen
  scale survives a restart.
- Tests: `just display-config` covers scale, mode, the settings CLI and the
  restart. `just settings-display` now also renders the scale controls.

Test isolation: `wsl-test.sh`/`wsl-suite.sh` now give each invocation a
private `XDG_CONFIG_HOME` as well as a private session file. Without it a scale
written by one recipe resized every later recipe's screenshots, which showed up
as a spurious `golden` mismatch and a 2400x1000 `multi-output` desktop.

## Connector hotplug (landed)

- `OutputState` keeps its `wl_output` `GlobalId`, and `attach_output` /
  `detach_output` publish or withdraw it at runtime. Detaching moves windows,
  X11 windows and layer surfaces on the removed output to the primary, shifts
  every later index down, re-lays out and re-configures the layers; the last
  output cannot be detached and neither can one while the session is locked.
- DRM: `udev` `Changed` (a monitor plug/unplug is a change on the card, not a
  device add/remove) triggers `probe_outputs` again. The backend diffs the
  connector names it is presenting against the probe, initializes a
  `DrmOutput` for each new connector through the same path used at startup, and
  drops the presenter for each removed one. `--drm-mode` is reused for a
  monitor that appears later.
- Control API: `display.attach` (`WxH[+X+Y][@SCALE]`) and `display.detach`
  drive exactly those operations, which is how they are tested without
  hardware.
- Test: `just hotplug` attaches a second output, checks the geometry through
  `display.list`, lets a window map on it, detaches it and proves the window
  was migrated into the surviving desktop; it also checks that removing the
  last output is refused.

## Bootc image and signed updates (landed)

- `image/Containerfile`: Fedora bootc 44 base (41 is EOL and current
  bootc-image-builder no longer ships `fedora-41` repo definitions), the
  desktop stack (Mesa, Wayland/Xwayland, PipeWire, polkit, NetworkManager,
  Flatpak, fonts) and Aurora's components. It enables only
  `aurora-updated.service`, clears the machine-id, and points
  `graphical.target` at the session.
- `image/install-aurora.sh` is the single source of truth for the file layout:
  it installs every component into standard paths, ships the session/shell
  templates and `/etc/pam.d/aurora`, strips nothing from `/usr`'s permissions,
  and pins the cosign key when one is supplied. `--list` prints the manifest;
  missing binaries are a hard error. It enables no graphical session itself:
  the installer creates the account and the instance.
- Units: `aurora-session@.service` (unprivileged `%i`, TTY1, `PAMName=aurora`,
  restarts on failure), `aurora-shell@.service` (`PartOf`/`BindsTo` the matching
  session instance) and `aurora-installer.service` (live medium, root).
  `resources/aurora-session.sh` sets `XDG_*` and execs the compositor.
- **Signed updates**: `aurora-updated` verifies
  `cosign verify --key /usr/share/aurora/cosign.pub <image>` *before* invoking
  bootc, so a compromised mirror cannot stage a replacement. A missing key is a
  configuration error, not a reason to trust. Development builds can bypass it
  with `AURORA_SKIP_SIGNATURE=1`.
- **Updates tab** in Settings: live phase, current/staged image, progress bar
  and Check / Download / Install / Roll back buttons, driven through
  `org.aurora.Update1`. `--updates` opens it.
- `scripts/build-image.sh` + `just image` for podman/buildah;
  `just image-layout` verifies the same install script on the host without a
  container runtime.

## Installer and first-run wizard (landed)

- `image/install-to-disk.sh` (`/usr/bin/aurora-install`): `--target` runs
  `bootc install to-disk --wipe`; `--root` writes the same layout into a
  directory for testing. It validates the hostname and account name, refuses
  both modes at once, refuses a non-block-device target, and deliberately does
  not partition (bootc owns that).
  - **Account creation**: `--account <name> --password-file <0600 file>` runs
    `useradd --root` (with an `openssl passwd -6` hash) against the staged root
    or the target's mounted root, adds the existing `wheel`/`video`/`render`/
    `input`/`seat` groups, and creates the home directory. Invalid names
    (`root`, leading digit), weak passwords and world-readable password files
    are refused before any write.
  - The target root is found by its Discoverable Partitions root GUID and
    mounted with `subvol=root` for btrfs. After install the script enables
    `aurora-session@<account>.service` for `graphical.target` and masks
    `aurora-installer.service`, so the installed system boots the desktop.
- `crates/aurora-firstrun`: a four-step wizard (language, keyboard, appearance,
  confirmation) drawn with `aurora-text`. It is a plain xdg-shell client, so
  nothing special is needed from the compositor.
  - `--apply-plan <file> --destdir <root>` writes `/etc/locale.conf`,
    `/etc/vconsole.conf`, `/etc/hostname` and `/var/lib/aurora/firstrun.json`,
    rejecting anything outside the offered locales/layouts before writing.
  - The interactive run writes the shared appearance settings, the input
    preferences and the `firstrun.json` marker under `XDG_CONFIG_HOME`. If the
    installer staged `/var/lib/aurora/install-plan.json`, the wizard reads it
    (validating every field) and opens on the Ready step instead of Language.
  - It never creates the account; the installer does that as root before first
    boot. The previous `--apply-account` stub (accepted but did nothing) is
    gone.
- `aurora-session.sh` starts `aurora-comp --spawn-firstrun` when that marker is
  missing, and exports `XKB_DEFAULT_LAYOUT` from the recorded input preference
  afterwards. The compositor gained `--spawn-firstrun`.
- Session units are templates: `aurora-session@.service` (`User=%i`,
  `PAMName=aurora`, `Wants=aurora-shell@%i.service`) and
  `aurora-shell@.service` (`PartOf`/`BindsTo` the same instance).
  `resources/pam/aurora` installs to `/etc/pam.d/aurora` and registers the
  session with systemd-logind, which is what grants the compositor the DRM
  seat. The image itself enables no session; the installer enables the
  instance it created.
- Tests: `just firstrun` renders all four steps, applies a plan, checks the
  refusals and exercises the installer's directory mode. `just image-layout`
  now also creates an account in a fixture root and checks the passwd/shadow/
  home, supplementary groups, session symlink, installer mask and the
  invalid-name/short-password/world-readable-file refusals.

## Live installation medium (landed)

- `crates/aurora-installer`: the GNU-ish installer a live medium boots into.
  It enumerates whole disks from sysfs, **excluding the disk `/` is on** and
  every virtual device (`loop`, `ram`, `zram`, `dm-`, `sr`, `md`, `fd`), sorts
  removable media last, and requires the user to type the device's kernel name
  before it will run the install.
  - Five steps: Destination, **Account**, Confirm, Install, Finished. The
    account step collects the name and a masked password (Tab cycles fields,
    Continue stays disabled until they validate); the password is written to a
    0600 file and passed to `aurora-install` by path, never in argv.
  - `--list-disks` and `--dry-run <device>` expose the enumeration and the
    exact bootc command for tests; `AURORA_SYSFS_ROOT` / `AURORA_PROC_MOUNTS`
    point them at a fixture tree, and `AURORA_INSTALL` points the install path
    at a development copy of `aurora-install`.
  - Installation runs in a thread and streams the script's output into a
    progress bar; a failure keeps the error on screen instead of rebooting.
- `resources/systemd/aurora-installer.service`: runs the compositor with
  `--spawn-installer` as root. It conflicts with the session templates;
  `install-to-disk` masks it on the installed system.
- `scripts/build-iso.sh` (`just iso`) drives bootc-image-builder to produce a
  2.6 GB bootable ISO from the Fedora 44 image. **It is an Anaconda installer,
  not the custom live session**: `images/install.img` is Anaconda, the image is
  the `/container` payload, and the payload's `graphical.target.wants` has no
  `aurora-installer` or session instance. It remains as a Fedora installer
  artifact; the custom flow is `build-live-iso.sh`.
- `scripts/build-live-iso.sh` (`just live-iso`) builds the true live medium:
  - exports the image rootfs with `podman export`, installs the matching
    `dracut-live` RPM (the image does not ship it), enables
    `aurora-installer.service` in `graphical.target`, and embeds an unpacked
    OCI layout at `/var/lib/aurora-oci`;
  - builds a `--no-hostonly` dracut initramfs with `dmsquash-live` and a zstd
    `LiveOS/squashfs.img`, then assembles a hybrid GRUB ISO (`grub-mkrescue`,
    label `AURORA`) with a `root=live:CDLABEL=AURORA
    rd.live.overlay.overlayfs=1` cmdline;
  - the live drop-in sets `AURORA_SOURCE_IMGREF=oci:/var/lib/aurora-oci:<image>`,
    `AURORA_TARGET_IMGREF=<image>` and `AURORA_ROOTFS=xfs`; `install-to-disk`
    now passes `--filesystem xfs`, `--source-imgref` and `--target-imgref`.
    The unpacked layout is deliberate: `oci-archive:` makes
    containers/image extract the whole image into `/var/tmp`, which is the
    live overlay on the RAM-backed `/run` tmpfs (3 GB on a 6 GB VM) and
    cannot hold the 3 GB image; `oci:` reads blobs in place from the
    squashfs.
  - Artifact: `out/iso/aurora-live.iso`, 2.8 GB, sha256 `f3c336dd…`. The
    squashfs verifies the enabled installer unit, the drop-in and the payload.
  - QEMU/KVM reaches `graphical.target`, but virtio-vga exposes `-virgl +edid`
    and no render node; the compositor's GBM/GLES path exits gracefully, so
    the installer does not appear. `virtio-vga-gl` + `egl-headless` also fails
    on WSL (the host has no DRM render node).
  - The VirtualBox test boot uses `out/iso/aurora-live.iso`
    (SHA-256 `f3c336dd…`) and cold-boots into the graphical installer on
    VirtualBox 7.2.8 (`Aurora-Live`, VMSVGA + 3D, 20 GiB VDI). The installer
    detects `/dev/sda` and displays the account page at 1280×800 with Mesa
    llvmpipe and atomic KMS. Previously, Aurora assigned CRTC 123 to the virtual
    connector when its compatible CRTC was 46. The DRM probe now preserves
    active routes and uses the encoder's possible CRTCs when assigning new
    ones. The VM is kept under `out/vm/Aurora-Live`.
  - Fresh-install acceptance on the final ISO (`f3c336dd…`): a blank 20 GiB
    VDI installs keyboard-only from start to "Installation complete" (layers
    75, 1.5 GB), then boots the installed system into the first-run wizard.
    Language, Keyboard, Appearance and Ready render; Enter advances every
    page (including Finish on Ready) and the desktop appears with the dock.
    `Super+Space` opens the launcher and Enter starts Terminal; the installed
    account logs in. The session launcher brings the portal chain up on its
    own: `graphical-session.target`, `xdg-desktop-portal` and
    `xdg-document-portal` are active, the frontend selects `aurora.portal`
    for FileChooser/Notification/Screenshot, and a
    `Notification.AddNotification` call activates `/usr/bin/aurora-portal`.
    `systemctl --failed` reports **0 loaded units listed**, and a second boot
    goes straight back to the desktop with the portals active.
  - Input felt 2-3 s behind in the VM because the DRM loop called
    `flush_clients()` only when a client request woke the Wayland source.
    Keys, pointer events and frame callbacks sat in the socket buffer until
    the client happened to send something. `App` now owns the `Display`; the
    8 ms timer flushes frame callbacks and the libinput callback flushes
    input immediately. Measured latency on the rebuilt ISO
    (`e0a769b6…`): a typed character appears in the first screenshot taken
    after the key, 271 ms after the 158 ms injection command, i.e. within a
    couple of frames. Clicks move the focus ring just as promptly.
  - The install command was proven separately: `bootc install to-disk
    --filesystem xfs --source-imgref
    oci-archive:/var/lib/aurora-oci.tar:<image> --target-imgref <image>
    /dev/loop…` deployed the image to a 10 GiB loop disk
    (`Installation complete!`, 75 layers, GRUB/bootupd).
  - `scripts/clean-build.sh` + `scripts/compact-wsl-vhdx.ps1` free the C:
    space (the cleanup run reclaimed ~16 GB inside WSL; the PowerShell helper
    marks the distro VHDX sparse after `wsl --shutdown`).
  - Units are installed by `install-aurora.sh` (18 components now).

## Performance gate (landed)

- `aurora-comp` grew `--perf-report <path>` and `--perf-warmup-frames N`. After
  the loop it writes JSON with the measured frame count, `render_ms` and
  `frame_ms` p50/p95/max/mean, CPU% over the measured window, current RSS and
  peak RSS. The render time is the wall time inside the render call; the frame
  time is the interval between frame starts (including the 60 Hz pacing sleep).
  CPU comes from `/proc/self/stat`, memory from `/proc/self/status`.
- Warm-up frames are discarded before the CPU/RSS baseline and the percentiles
  are taken, so shader/font startup cannot hide a regression.
- `scripts/test-perf.sh` (`just perf`) runs two headless scenes: a loaded one
  (layer-shell panel with acrylic + a Mica/shadow/rounded window) and an idle
  wallpaper-only one. The idle run is bounded by `--exit-after-ms` because
  frame skipping means an idle desktop draws nothing. It fails when:
  - loaded render p95 > `AURORA_PERF_P95_MS` (default 16.7 ms, the 60 fps
    frame budget; the hardware target is 8.3 ms at 120 Hz),
  - loaded or idle peak RSS > `AURORA_PERF_RSS_MB` (default 300 MB),
  - idle CPU > `AURORA_PERF_IDLE_CPU` (default 10% of one core, a regression
    gate; the hardware target is 1%).
- Baseline on llvmpipe/Ubuntu 24.04, after frame skipping: loaded p50 2.5 ms
  / p95 3.1 ms / max 3.4 ms, 171% CPU, 161 MB peak; idle p95 0.03 ms (most
  ticks skip), 0.5% CPU, 140 MB peak. Before frame skipping the idle run was
  60% CPU with 0.42 ms render p95; the CPU was llvmpipe worker wakeups, not
  the render call. These are regression gates, not the hardware budget; the
  test prints the hardware targets next to the measured values.
- `just perf` is part of `smoke` and `verify-all`.

## Network settings (N13, landed)

- `aurora-net` is a new workspace crate with the same core/window split the
  file manager uses. `lib.rs` holds only decisions and is unit tested:
  `DeviceKind` (NM device types 1/2, everything else kept as `Other` rather
  than hidden), `DeviceState` (NM's numbered buckets, including
  `Unknown(n)` for values a newer daemon might add instead of pretending the
  link is down), `Security::from_flags` (WPA/RSN key-management bits: open,
  WEP, WPA1, WPA2, WPA3-only, WPA2/WPA3 transition, enterprise),
  `decode_ssid` (byte arrays, lossily decoded, empty and all-zero
  placeholders dropped), `validate_psk` (8–63 bytes, or 64 hex digits for a
  raw key, control characters refused), stable sort (associated first, then
  strength, then name), the panel's `summary_line` (a working link beats a
  disabled radio; "Wi-Fi off" is said explicitly instead of "Offline") and a
  deterministic `connection_uuid`.
- `nm.rs` is a blocking client over the system bus. It reads
  `WirelessEnabled`, `GetDevices` plus each device's `Interface` /
  `DeviceType` / `State`, `GetAccessPoints` with `ActiveAccessPoint`, and
  configures `AddAndActivateConnection2` (falling back to v1 only on
  `UnknownMethod`), `Device.Disconnect`, and `Settings.Connection.Delete` for
  `forget`. It never shells out to `nmcli`/`iw`; NetworkManager's own polkit
  policy stays the authority. `AURORA_NET_BUS` (or `--bus`) points it at
  another bus.
- The `aurora-net` CLI is what the settings window and panel call, so a slow
  or hanging daemon cannot freeze the UI and every action shows up in the
  journal. `status`, `list`, `connect SSID` (passphrase from stdin or
  `--psk`), `disconnect`, `wifi on|off`, `forget SSID`, `--json`. Exit code 3
  means "the request was valid but refused" (bad key, out of range, no saved
  profile) so the UI can show it inline instead of blaming the bus.
- `aurora-net-mock` is a fake NetworkManager (wired device, Wi-Fi device,
  three APs, real profiles) that takes the bus address as an argument.
  `just network` starts a private `dbus-daemon` and drives the CLI through
  status, scan ordering, a rejected key (exit 3), a malformed passphrase,
  connect from argv and from stdin, forget twice, the radio switch and an
  unknown command.
- The Settings Network tab is now live: device rows read from NM (name,
  kind, state, SSID, strength), a Wi-Fi radio toggle, a Scan button, a sorted
  network list with signal bars, security label and band, Connect/Forget per
  network, and a masked passphrase prompt that validates before calling. It
  refreshes at most once per second while the tab is open, re-scans after a
  join so "Connected" is not stale, and explains a missing NetworkManager
  instead of failing the window. `just settings-network` renders the page,
  a join and a forget against the mock.
- The panel's network line reads the same status through a 3-second cache and
  falls back to sysfs when NetworkManager is not running, so a machine
  without the daemon still shows something true.
- The image now installs `wpa_supplicant` and `wireless-regdb` and enables
  `NetworkManager.service`; without it the client would have no daemon to
  talk to even though the packages were present.

## Bluetooth settings (N14, landed)

- `aurora-bt` is the same shape as `aurora-net`. The tested core holds the
  decisions: `DeviceKind::from_icon` (the freedesktop icon names BlueZ
  reports, everything else `Other` rather than guessed), device ordering
  (connected, then paired, then name, then address so two scans agree),
  address validation and normalisation (six colon-separated hex pairs),
  RSSI to a four-bar scale, `detail()`/`can_pair`/`can_connect`/... so the
  row's verb and the client's refusal cannot disagree, and the panel's
  summary — `None` when there is no adapter (hide the row), "Bluetooth off"
  when the radio is down, and the connected device's name when there is one.
- `bluez.rs` is a blocking client. BlueZ lists nothing by method, so it reads
  the whole tree through `ObjectManager.GetManagedObjects` and filters
  `Adapter1`/`Device1`; power and trust are `Properties.Set`; discovery is
  `StartDiscovery`/`StopDiscovery` (a second start while already discovering
  is a no-op, and starting while the adapter is off is refused before the
  call); pairing registers a `KeyboardDisplay` agent on the same connection —
  BlueZ fails `Pair()` without one — and then sets `Trusted`, so a paired
  headset reconnects on its own; `forget` is `Adapter1.RemoveDevice`.
  `AURORA_BT_BUS`/`--bus` targets another bus.
- The `aurora-bt` CLI (`status`/`list`/`power on|off`/`scan [seconds]`/
  `pair`/`connect`/`disconnect`/`forget`, `--json`) exits 3 for a refusal:
  adapter off, already paired, no such device, a device that will not
  connect. `pair` connects an audio device straight after pairing, which is
  the behaviour people expect from a headset and the one that is missing when
  pairing is "successful" but silent.
- `aurora-bt-mock` is a fake BlueZ (one adapter, a headset that pairs and
  connects, a keyboard whose connect fails, and an agent-required `Pair`).
  `just bluetooth` drives the CLI through the tree, the powered-off refusals,
  power, discovery, agent pairing, the connect failure, disconnect, forget
  and usage. `just settings-bluetooth` renders the Settings page off, on and
  after pairing.
- The Settings page is a real tab now: adapter card with a power switch, a
  device list with kind glyph, state, RSSI, and one contextual verb plus
  Forget for paired devices. It shells out to `aurora-bt` rather than linking
  the client, because pairing needs the process that owns the agent to stay
  alive and a hung daemon must not freeze the window. The panel shows a
  Bluetooth line only when an adapter exists, through the same 3-second
  cache as the network line.
- The image installs `bluez`/`bluez-libs` and enables `bluetooth.service`.

## Pointer settings (N15, landed)

- `PointerSettings` lives in `aurora-common` next to the appearance settings,
  so one file carries both and a settings change keeps being one mtime poll.
  The tested part is the conversion: libinput's `config_accel_set_speed`
  takes -1..=1, and a slider, a label and a hand-edited JSON file all have to
  land inside it. `clamped_speed` maps `NaN` to neutral (a `NaN` reaching a C
  API is undefined), `set_speed_step`/`speed_step` round-trip all 21 positions,
  `speed_label` prints "Normal"/"+50%"/"-25%", and an old settings file with
  no `pointer` key still loads (the struct-level `serde(default)`).
- The compositor keeps the `input::Device` handles of pointer-capable devices,
  applies the stored profile and speed to each one as it appears (so a mouse
  plugged in after login does not start at libinput's defaults), and drops the
  handle on removal. Devices without acceleration (a touchscreen, a tablet)
  are skipped rather than counted as failures.
- Two application paths, because they answer different needs: the settings
  file's mtime poll (what a hand edit or a script uses) and a new
  `pointer.apply` control request (what the slider uses, so a drag is felt on
  the next motion instead of up to a poll later). The request clamps, keeps
  the profile when only the speed is sent, and answers with the applied value
  and the device count.
- The Settings page is a Pointer tab: a 21-position speed slider with the
  neutral tick and "Slow"/"Fast" ends, the signed percentage, and an
  Adaptive/Flat acceleration switch with a one-line explanation of each. Every
  step is its own click target so the slider is aimable.
- `just pointer-settings` drives the real control request (a speed of 5 comes
  back as 1, -9 as -1, a speed-only request keeps the profile), writes the
  settings file while the compositor runs and waits for the poll to apply it,
  and renders the page with the slider at -50%.

## Power settings (N16, landed)

- `aurora_common::power` owns the decision, not just the numbers. The tested
  core has `idle_action(idle_seconds, settings) -> Nothing | Blank | Suspend`
  with a fixed precedence: a due suspend beats a due blank (suspending turns
  the screen off anyway), an inhibitor blocks the suspend but not the blank,
  `0` means never on either timer, and negative/NaN/infinite idle values are
  not actions. `PowerSettings` also clamps hand-edited values to 24 hours,
  maps a value that is not on the choice list to the nearest entry so the
  arrows still work, and steps through the list without wrapping — one extra
  click at "Never" must not become a 20-minute blank.
- The compositor tracks the last input of any kind, evaluates the policy in
  the animation tick, and blanks by rendering a black frame rather than
  pausing: clients keep running, and the next commit or key is what wakes the
  screen. A key that wakes the display is consumed, and a click that wakes it
  is swallowed, so the input that lights the screen does not also type or
  click into whatever is underneath.
- "Prevent sleep" is a real logind inhibitor: `Manager.Inhibit("idle", …,
  "block")` returns a pipe fd and the inhibit lasts exactly as long as it is
  open, so the compositor stores the fd and dropping it releases the inhibit.
  Auto-suspend runs `aurora-power sleep` as a separate process (a hung bus
  cannot take the compositor down) and is rate-limited to once a minute so a
  failing call cannot loop.
- The Settings page has a Power tab: two stepper rows (blank and sleep, with
  "Never" first and arrows that stop at the ends), a Prevent-sleep switch
  that says what it is holding, and a warning when sleep is configured sooner
  than the blank instead of silently reordering the values.
- `--test-idle <seconds>` fabricates idle time for the integration test:
  `just power-settings` asserts the blanking log line and that the captured
  frame is black (mean < 0.01), that a held inhibitor blanks but never
  suspends, and renders the page.

## Default applications (P3, landed)

- The settings page offers a curated type list (`DEFAULT_TYPES`, 14 rows:
  web pages, plain text, PDF, images, photos, audio, video, archives, JSON,
  fonts, directories, shell scripts, torrents, unknown files) rather than
  every MIME type an app claims — a wall of `image/x-*` variants is not a
  choice anyone makes. `default_type_for_mime` maps catalogue aliases
  (`image/x-png`, `image/pjpeg`, `application/xhtml+xml`, …) onto the row
  that covers them, so a caller holding a file gets an answer.
- Each row says what would actually open the file: the configured default
  by name, or the first claimant with "(first match)", or "No application".
  That distinction matters — "None" for an unconfigured type is a lie when
  something does open it.
- Picking a candidate writes `mimeapps.list`. A fixed interop bug came out of
  this: the file was being written with the bare desktop-file stem
  (`org.example.Editor`), while the spec — and every other desktop, and
  `xdg-mime` — store the file name (`org.example.Editor.desktop`). A default
  set in GNOME was invisible in Aurora and vice versa. `set_default` now
  writes the spec form, `configured_default_app` accepts both (so files
  written before the fix still resolve), and a test covers a default written
  by another desktop.
- The page expands a row in place to list its candidates, pushes the rows
  below it down (a list that draws over itself was the first thing the
  screenshot test caught), marks the current default, and renders long
  descriptions with an ellipsis instead of wrapping them into the next row.
- `just defaults` renders the list, an expanded row and a pick, and asserts
  the written file holds `text/plain=org.example.Viewer.desktop;` and that
  the choice survives a second run.

## Application store (N17 + P4, landed)

2026-12-07 新版商城按 `Aurora_Design/aurora-studio/store-v2.html` 实现探索、已安装和
更新三个入口。已安装列表包含目录之外的 Flatpak 应用，按当前账户或系统范围筛选。
应用详情异步读取截图，支持放大和翻页，无图时直接显示介绍。商城通过
`org.aurora.Update1` 更新精确应用引用，支持单项和全部更新，继续使用系统授权与队列。

- `aurora_apps::store` owns the catalogue document (`store/index.json`),
  validation (a duplicate id, an id that cannot be a Flatpak ref, or an app
  with no name is dropped rather than failing the whole file; a catalogue
  with nothing usable is the only hard error), category grouping with `All`
  first, search across name/id/summary/developer/categories, the cache,
  the built-in fallback and the exact Flatpak commands — all unit tested
  (18 tests).
- The URL precedence is `AURORA_STORE_URL` → `settings.json` `store.url` →
  the built-in default pointing at this repository's `raw` URL. The store
  window reads the settings file directly for that one key, so a bad
  appearance setting cannot stop the store from starting.
- Fetching shells out to `curl` (`--fail --connect-timeout 5 --max-time 20`,
  `file://` works). For one request per launch an HTTP/TLS dependency is a
  large surface, and the image already needs curl for the update path; it is
  now an explicit runtime package rather than only a build-time tool.
- A successful fetch rewrites `$XDG_CACHE_HOME/aurora/store-index.json`. A
  failed fetch — or a malformed document — falls back to that cache and shows
  "Offline: showing a cached catalogue from N hours ago (…)". With no cache
  at all, the copy shipped in the image at
  `/usr/share/aurora/store/index.json` answers and the line says it is the
  built-in catalogue. That is the normal state of a fresh install: the
  repository is private, so the default `raw` URL is 404 for an anonymous
  build, and without the shipped copy the window would be empty.
- The catalogue is 28 Flathub applications, generated from Flathub's
  appstream API with every id, name, version and licence checked per app.
  The tabs are Network, Graphics, Audio & Video, Productivity, Utilities and
  Development; the `featured` array (Firefox, Loupe, Showtime, Text Editor,
  GIMP, LibreOffice, VLC, Calculator) is a "Featured" tab next to "All".
- Installs and removals target the **user installation**
  (`flatpak --user …`). A system-wide install goes through polkit and
  `flatpak-system-helper`, and the session has no polkit agent:
  `flatpak install --system --noninteractive` as a normal user fails with
  "Flatpak system operation Deploy not allowed for user" (verified on the
  build host). User installs need no privileges and work under the session's
  `NoNewPrivileges` (verified with `setpriv --no-new-privs`). The default
  apps still come from the image's local repository as system-wide installs;
  the detail pane labels them "Installed system-wide" and only offers Remove
  for user installs.
- On launch the store registers Flathub in the user installation from the
  pinned `flathub.flatpakrepo` descriptor in the image (no network needed for
  the registration itself) and refreshes its appstream metadata in the
  background, so Settings → Updates can count Flatpak updates from cached
  metadata (S12). First boot registers the same descriptor system-wide, for
  the `.flatpakref` installer and the service-side update count.
- The store is launched by the shell as a **trusted image component**, not
  through `aurora-appd`: appd's default policy denies the network and its
  seccomp profile denies `mount`/`unshare`, which `curl` and `flatpak` need.
  The shell special-cases the `aurora-store` desktop entry the way it already
  launches Settings and Files directly.
- The window has a search field, the category row (including Featured), a
  list with initial-letter tiles (icons are not fetched), an installed
  marker, a detail pane with description, licence, remote, id and
  installation scope (plus download size when the catalogue provides one),
  Install or Remove, and Refresh (also F5). The
  command runs on a worker thread so a slow download cannot freeze the
  window; while it runs the button shows elapsed time. A failed install
  leaves the button ready to retry, and Flatpak continues a partial download.
  Updates are deliberately not duplicated: the pane links to Settings →
  Updates, which owns `org.aurora.Update1`.
- `just store` serves a private catalogue from a `file://` URL and asserts
  the exact `flatpak --user install -y --noninteractive flathub <id>`, the
  `flatpak --user uninstall -y --noninteractive <id>` removal and the
  separate `flatpak --user uninstall -y --noninteractive --unused` prune
  (Flatpak rejects `--unused` together with a ref), the `--user remote-add`
  and `--user update --appstream` upkeep, the Featured tab, the installed
  marker, the built-in fallback with no cache, and the offline cache path —
  all against a fake `flatpak` and the headless compositor.
- Acceptance on the build host (2026-12-04): the window ran against the real
  Flathub remote under `setpriv --no-new-privs` (the session's setting). It
  installed `org.gnome.Calculator` and its GNOME runtime into the user
  installation (about 1.6 GB), then removed the app and pruned the runtime
  with the separate `--unused` transaction. This caught two things a fake
  `flatpak` cannot: `install --system` is refused for a normal user
  ("Flatpak system operation Deploy not allowed for user"), and `flatpak
  uninstall --unused <ref>` is invalid. Running the same flow on an image
  rebuilt from this source, in BIOS and EFI VMs, remains.

## PolicyKit authentication agent (new)

- `aurora-polkit-agent` is an ordinary user service that registers on the
  **system** bus for the current session (`XDG_SESSION_ID` becomes a
  `unix-session` subject; without one it registers its own `unix-process`
  subject), exports
  `org.freedesktop.PolicyKit1.AuthenticationAgent` at
  `/org/aurora/PolicyKit1/AuthenticationAgent`, and shows a Wayland password
  dialog on `BeginAuthentication`.
- The agent never verifies the password. It runs the distro's setuid
  `polkit-agent-helper-1`, sends the cookie on the first line of stdin
  (CVE-2015-4625 moved it off argv), forwards PAM prompts to the dialog and
  writes the typed password only to that helper. The helper authenticates with
  PAM and calls polkitd itself (`AuthenticationAgentResponse2` is privileged
  and is deliberately not called by the agent). A failed password restarts the
  helper up to three times; Cancel kills it, which cancels the polkit check.
- `aurora-polkit-agent.service` is `WantedBy=aurora-session.target` and keeps
  `NoNewPrivileges=no`: the setuid helper cannot elevate otherwise. It is a
  session service outside `aurora-appd` (not an app) and starts with the
  compositor's Wayland socket available.
- With the agent, `org.aurora.update.apply` can be authenticated from
  Settings → Updates for a normal user; previously only the root/CLI path
  worked because the polkit `auth_admin_keep` check had no agent to prompt.
- `just polkit-agent` renders the dialog through the headless compositor with
  `--preview`; the crate's unit tests cover the helper line protocol, the
  `unix-user` identity extraction, the process start time and a full
  fake-helper conversation (cookie, prompt, password, SUCCESS/FAILURE).
  Registering with a real polkitd and a real PAM password needs a running VM
  image, which is the remaining acceptance step.

## Vulkan feasibility (P5, answered: no for 1.0)

The decision and its evidence are in `docs/adr/0002-vulkan-feasibility.md`.
The short version:

- Smithay 0.7's `Renderer`/`RendererSuper` traits are **not sealed**, so a
  third-party Vulkan renderer is architecturally possible — the plan's premise
  that "Smithay has only low-level instance/device" is out of date for 0.7.
- The blocker is the driver, not the architecture. A Vulkan renderer only wins
  if it can hand KMS a tiled dma-buf, which needs
  `VK_EXT_image_drm_format_modifier` plus external memory/semaphore/fence fds.
  The development host's device (Mesa lavapipe) has none of them and reports
  no dma-buf memory type at all.
- Without format modifiers the backend must render into linear memory and copy
  to a scan-out buffer — the GLES path plus a copy, i.e. slower.
- The abstraction cost is the *smaller* part: 32 signatures naming
  `GlesRenderer`, 10 `GlesTexProgram` sites (four custom programs with no
  `Frame`-generic equivalent in 0.7), 46 shader-related lines, and two helpers
  already generic over `Frame<TextureId = GlesTexture>`. Generalising is
  roughly 1–2 weeks; writing the Vulkan renderer itself is the 4–8 weeks.

What shipped is the plan's other bullet, the renderer-selection and
failure-diagnosis framework:

- `crates/aurora-comp/src/vulkan_probe.rs` loads `libvulkan.so.1` with `dlopen`
  (no build-time Vulkan dependency; no loader means a reported "unavailable"),
  reads device properties, device extensions and memory types, and decides
  `ScanoutCapable` / `RenderOnly` / `Unusable`. `assess` is pure and unit
  tested for the full set, the missing-format-modifier case and the no-dma-buf
  case.
- `aurora-comp --renderer-check` prints the verdict and the reason, so the
  question is one command on any machine. `just renderer-check` cross-checks
  the probe's hand-written FFI layout against `vulkaninfo` (device name byte
  for byte, plausible version, consistent verdict); a layout mistake would
  garble the name immediately.
- Re-evaluation on a real GPU is the documented trigger for starting the
  implementation work.

## Frame scheduling (D1, landed)

The compositor now draws only when something changed. `crates/aurora-comp/src/schedule.rs`
holds the decision (`FrameDemand`: animating, client_committed, input,
scene_dirty, session_changed, caret_due) and it is wired into all three
backends:

- **Headless and winit** sample the demand every tick. A skipped tick still
  advances `poll_settings`/`tick_animations` (idle blanking, suspend) and
  answers pending frame callbacks, but does not touch the renderer. These
  loops still wake at the refresh rate: their dispatch is not poll-driven, and
  a long sleep would delay input.
- **DRM** gates `render_if_idle` on the same demand (client requests are
  accumulated in `dispatch_wayland`), so an idle desktop presents no frame at
  all. The calloop timer still ticks animations and idle policy at 8 ms.
- The causes are counted where they originate: input in every pointer, touch,
  keyboard and gesture handler; compositor scene changes in shell commands,
  settings reloads, control requests and window minimization; lock/blank
  transitions in the session functions; client activity from the
  `dispatch_clients` return value (any request may change the screen).
- Tests and the loaded perf run keep the old always-draw behaviour
  (`Args::frame_skip_enabled`): they drive timing by drawn-frame numbers and
  screenshots, so skipping there would change what they measure. The idle
  perf run now uses the new `--exit-after-ms`, because an idle desktop draws
  no frames and a frame budget would never be reached.

Measured on this host (headless, llvmpipe, 60 Hz):

| | before | after |
|---|---|---|
| idle CPU | 60.1% of one core | **0.5%** |
| idle render p95 | 0.42 ms | 0.03 ms (most ticks skip) |
| loaded p50 / p95 | 2.44 / 2.95 ms | 2.53 / 3.08 ms (unchanged, skip is off) |

The old investigation had blamed the event loop. The per-thread profile shows
the real cause: one llvmpipe frame wakes twenty worker threads, and their
short busy-waits plus the main thread added up to the 60%. The CPU scaled
exactly with the refresh rate (1 Hz = 1%, 240 Hz = 219%), and the render call
itself was 0.3 ms. Removing the frames removes the wakeups. This also means
the 1% target is reachable without replacing `dispatch_clients`; the WIP's
three failure modes were real and are handled above. `next_wakeup` and
`CaretBlink` stay for a future adaptive winit/headless loop and a
compositor-drawn caret.

`AURORA_LOOP_TRACE=1` prints per-phase timings (accept, dispatch, poll,
render, flush) every 60 iterations and the demand reasons for the first drawn
ticks; it is what identified the accounting.

## CI (D9, landed)

- `.github/workflows/ci.yml` runs on pushes to `main` and on pull requests:
  one `ubuntu-24.04` job installs the development packages from
  `scripts/setup-dev.sh` minus the interactive tools, caches the cargo
  registry, and runs `cargo fmt --check`, `cargo clippy -D warnings`,
  `cargo test --workspace`, then the frame-skip, trusted-signature, XWayland
  and image-layout scripts. Golden pixel comparisons, the portal scenes and
  DRM stay in `just verify-all` on a developer machine: they depend on the
  local Mesa version, a session bus or real hardware.
- The first hosted run failed in its last step with `No space left on device`:
  `clippy --all-targets` plus the unit tests leave tens of GB in `target/`
  (51 GB on this developer box, DWARF included), and the layout test copies
  the 15 image binaries (3.8 GB of debug builds) into a staging directory and
  a temporary root on a runner with about 14 GB in total. The job now deletes
  the preinstalled toolchains it never uses before building, and sets
  `CARGO_INCREMENTAL=0` plus `CARGO_PROFILE_DEV_DEBUG=0`: `aurora-comp` alone
  drops from 469 MB to 27 MB once the DWARF is gone, so the two layout copies
  cost roughly 0.5 GB instead of 7.6 GB.
- Every tracked shell script is now mode 100755. The Windows/WSL checkout
  reported `./scripts/...` as executable through 9p, so the recipes worked
  locally while a plain Linux clone (CI, a release builder, a contributor's
  VM) would fail with permission denied.

## Security hardening (X1–X3, landed)

- **X1 admin policies.** `/etc/aurora/policies` now overrides the image
  manifest. The directory and file must be root-owned with no group/world
  write bits, and the manifest still needs a valid signature from
  `/etc/aurora/policy.pub`; a malformed or unverifiable admin file is ignored
  and the image policy stays in force. `AURORA_ADMIN_POLICY_DIR` points tests
  at a writable directory and skips the ownership check. Precedence: image,
  admin, then the user file — which still cannot promote the trust tier.
- **X1 tamper-evident audit.** Each entry has `seq`, `prev` and a SHA-256
  `hash` over `prev` plus the entry without `hash`; an edit, deletion,
  reorder or truncation breaks the chain at a known line, and a corrupt tail
  makes appd refuse to append rather than start a new chain. Entries are also
  forwarded, best effort, to journald's native socket
  (`SYSLOG_IDENTIFIER=aurora-appd`, `AURORA_AUDIT=1`). `aurora-appd audit
  [--path]` verifies and exits 1 on the first break.
- **X2 binary trust.** `aurora-common::trust` signs SHA-256 digests with
  Ed25519 over a name-bound message. `aurora-appd sign-trust` /
  `verify-trust` are the build and check tools. The compositor's capability
  gate (`executable_matches`) now requires the digest to match when
  `/etc/aurora/trust.pub` exists, caching by (name, path, mtime, size); with
  no key it keeps the path-only check, and `AURORA_TRUST_REQUIRE=1` makes a
  missing key fatal. The release image must ship the key plus manifests for
  `aurora-shell`, `aurora-portal`, `aurora-screencast`, `aurora-lock` and
  `aurora-ime`.
- **X3 resources.** App processes get `oom_score_adj=500` from appd's exec
  shims (`seccomp-exec` for native apps, `oom-exec` for Flatpak, since
  `OOMScoreAdjust` is not a scope property on systemd 255), and
  `aurora-session@.service` sets `-900` for the compositor. The seccomp
  deny-list now also blocks `io_uring_setup`/`enter`/`register` and
  `userfaultfd` with `EPERM`. The remaining app-facing globals are not
  capability-shaped, so they stay available by design; every trusted-only
  global and the shell/notify/control sockets already check the cgroup
  identity.
- Tests: `just trust-signature` (sign, verify, name/digest binding, and three
  compositor scenes: signed shell trusted, mismatched digest rejected,
  missing key rejected with `AURORA_TRUST_REQUIRE=1`), `just audit-chain`
  (two real launches verify, an edited line breaks at line 1), `just sandbox`
  (now asserts `oom_score_adj=500` and EPERM for io_uring/userfaultfd),
  `just policy-signature`, and `just image-layout` (unit carries
  `OOMScoreAdjust=-900`). Unit tests cover the trust module, admin
  precedence, the ownership predicate, the chain and the journal datagram.

## XWayland polish (D5, landed)

- **Decorations.** X11 toplevels now use the same frame pipeline as native
  windows: pre-rendered into a texture with the Aurora shadow, rounded frame,
  titlebar, title text and focus accent. The frame sits one decoration above
  the client content, so the geometry X11 placed stays where the client asked.
  Fullscreen clients lose the frame entirely.
- **Focus and input.** `focus_x11` sets `_NET_ACTIVE_WINDOW` and keyboard
  focus on the X11 surface, clears the Wayland active state, and runs when a
  window maps, when it is clicked, and from the taskbar. Pointer focus
  resolves X11 windows before Wayland windows, matching their z-order. The
  titlebar is a drag handle (`configure` moves the client); the content area
  forwards clicks.
- **Taskbar.** The shell snapshot lists X11 windows with the shared id space
  (one counter for both kinds), title/app id and the current workspace.
  Activate focuses and raises; close sends `WM_DELETE_WINDOW` (or destroys
  the window when the client has no such protocol). A new `snapshot` control
  request returns the snapshot JSON, which is how `just xwayland` asserts the
  taskbar entry and the active id without a shell client.
- **`_NET_WM_STATE`.** Maximize/unmaximize/fullscreen/unfullscreen requests
  update `_NET_WM_STATE`, reconfigure the client to the output work area (or
  restore the remembered geometry) and hide the titlebar in fullscreen.
  Focus changes update the focused state through `set_activated`.
- Tests: `scripts/test-xwayland.sh` now asserts the snapshot entry and active
  id, a titlebar band above the client content (RMSE against the wallpaper),
  the focus log, and still samples the xeyes content. `setup-dev.sh` and CI
  install `x11-apps` so the test no longer skips silently; CI runs it.
- **Override-redirect popups.** A separate `X11Popup` state renders
  override-redirect surfaces at their root coordinates with no titlebar,
  shadow or Mica, above the X11 toplevels and below shell layers, the DnD
  icon and the cursor. Map/unmap/remap, `above_sibling` stacking, transient
  cleanup, popup-first pointer hit-testing and implicit grabs are handled;
  OR windows never enter the taskbar, workspace model or overview.
  `scripts/test-x11-popups.sh` builds a libX11 fixture with a magenta menu and
  a yellow submenu and asserts position, stacking, the parent still rendering
  and a click landing in the popup. Known limits: no per-output transform for
  popups on differently scaled outputs, no bridge for X11 active pointer
  grabs outside X11 surfaces, and untracked OR siblings can only stack at the
  top.
- Known v1 gaps: X11 windows stay out of the workspace model and the overview
  (the taskbar lists them on the current workspace), and the X11 titlebar has
  no close/maximize buttons — the taskbar provides both.

## Input method and update contract (X4, X5, landed)

- **X4 fcitx5 supervision.** `aurora-ime.service` (user unit) is pulled in by
  `aurora-session.target` and runs `aurora-appd ime`: fcitx5 in the normal
  filesystem/network sandbox, but outside an app scope so the compositor
  keeps trusting it, with `Restart=on-failure`, `MemoryMax=1G`,
  `TasksMax=256`. Engines are pinned to the signed image — the image addon
  directory is bound read-only over the writable data path and
  `XDG_DATA_DIRS=/usr/share` — while configuration and dictionaries stay
  writable. `just ime-sandbox` plants an addon in the app data directory and
  proves it is invisible, that the process is not in an app scope, and that
  the network namespace is private. `just ime-fcitx` now starts fcitx5
  through `aurora-appd ime` and still commits 你好 with a candidate popup.
- **X5 bootc check contract.** The Containerfile asserts `bootc 1.17.1` at
  build time; bumping the base image fails the build until the contract is
  re-checked. That version exits 0 for both outcomes and prints "Update
  available for:" or "No changes in:"; older versions used exit 0/1.
  `check_verdict` parses the text first and falls back to the exit code, and
  treats exit 77 (`EXIT_UNAVAILABLE`) and any other code as errors rather
  than "up to date". A unit test covers all six cases.

## Test and build cleanups (S2–S17, landed)

- **S2 deterministic lock capture.** `--screenshot-on-lock` captures 30 frames
  after the lock is confirmed and `--screenshot-on-unlock` captures the first
  frame after an unlock, so `test-lock.sh` no longer passes
  `--screenshot-frame`/`--exit-after-frames`. The password is still injected
  `lock_confirmed_frame + 20` frames later, which is deterministic relative to
  the lock rather than to process startup.
- **S3** session restore sends a single configure, which is what xdg-shell
  specifies; a client that resizes itself afterwards wins. This is intended
  and `just session` covers both the restored and default placements, so the
  old limitation entry was removed.
- **S4** accent-coupled assertions are documented as tied to the default
  accent; `HOME`/`XDG_CONFIG_HOME` isolation keeps a developer's real settings
  out of the tests.
- **S5** the WSL helpers derive the checkout from their own location and
  default `CARGO_TARGET_DIR` to `$HOME/aurora-target`; the hardcoded
  `/mnt/c/Users/...` and `/root` paths are gone and `wsl-as-user.sh` runs in
  place when already unprivileged. `wsl-bootstrap.sh` writes the target-dir
  export for the build user.
- **S14** `python3-dbus` and `python3-gi` are installed by `setup-dev.sh` and
  CI, so the RemoteDesktop frontend half runs instead of skipping.
- **S17** the origin lookup rejects bootc's synthetic
  `ghcr.io/<machine-id>/...` status reference; the fallback chain is origin →
  non-synthetic status → `AURORA_IMAGE_REF` → baked default, with unit tests
  for the filter and an empty machine id.
- While closing these, `just update` was found to have no coverage for the
  Apply finalize hook: it now ships a fake `ostree` that records
  `admin finalize-staged`, and the test asserts the finalize happens before
  the reboot.

## Release pipeline (D3/S18, landed and rehearsed)

- **One entry point.** `scripts/release.sh` builds the workspace and the image
  (`scripts/build-image.sh`), pushes it, resolves the **manifest digest**
  (`skopeo inspect --format '{{.Digest}}'`), signs that digest with the cosign
  key, verifies it against `image/cosign.pub`, optionally rebuilds the live ISO
  from the same digest (copying the image into rootful podman storage first)
  and writes a JSON record (`image`, `digest`, `signed_with`, `recorded_at`,
  ISO path and sha256). Signing the local config id or a movable tag would not
  verify for anyone pulling the image, so `--push` is mandatory.
- **Runbook.** `docs/release.md` covers prerequisites, key handling and
  rotation, digest pinning, the local rehearsal (a plain-HTTP registry needs
  `--insecure`, `--tls-verify=false` for direct `podman run`, and
  `AURORA_COSIGN_INSECURE` in the guest) and a "Do not" list.
- **Trust data ships with the image (X2).** `build-image.sh` signs the five
  binaries the compositor checks by content (`aurora-shell`, `aurora-portal`,
  `aurora-screencast`, `aurora-lock`, `aurora-ime`) with an Ed25519 seed kept
  outside the repository (`~/.config/aurora-release/trust.seed`), verifies each
  manifest against the staged binary before the container build, and the
  Containerfile installs the manifests into `/usr/lib/aurora/trust` plus
  `/etc/aurora/trust.pub`. Without the seed the build says so and the image
  keeps the path + scope check.
- **Build network.** The Fedora metalink can pick a pathological mirror: a
  rehearsal build ran at 5-20 KiB/s per package on a mirror 185 ms away while
  nearer mirrors served the same metadata at 9-12 MiB/s. `AURORA_DNF_MIRROR`
  pins the two enabled repositories in a build-only reposdir
  (`/etc/aurora-build-repos`, removed after the install; GPG checks
  unchanged), so the image still ships Fedora's repository configuration; with
  `https://mirrors.aliyun.com` the metadata cache took 5 s.
- **Rehearsal (2026-12-04, local HTTP registry).** `localhost:5000/aurora:v7`
  built with the mirror pinned, pushed, digest
  `sha256:a1500ca6caea2aa920aa18e1834d2c69ce28e0f83f477d97ee30b28937c36f78`,
  `cosign verify --key image/cosign.pub` passed, all five `verify-trust` checks
  passed inside the digest-pinned image, `/etc/yum.repos.d` still carries
  Fedora's metalink (the pin stayed build-only), and the live ISO rebuilt from
  that digest is 3.1 GiB with sha256
  `610cfca5692ecbcf1eb339be56bd8cd65bc5932160ea2277c7999f505d56c697`. Record:
  `out/release/release-20261204T054205Z.json`. The ISO's initramfs carries
  `dmsquash-live-root` (checked with `lsinitrd`); dracut also prints
  `ERROR: installing '/root'` on every build, which did not stop it from
  installing the live module.
- **Publication (2026-12-04).** The rehearsed manifest was published as
  `ghcr.io/whitecostume/aurora:v1` with `release.sh --push --no-build`:
  pushing the same manifest keeps its digest
  (`sha256:a1500ca6caea2aa920aa18e1834d2c69ce28e0f83f477d97ee30b28937c36f78`),
  so the ISO built for the rehearsal (`610cfca5…`) is the ISO for the
  published image. cosign pushed the signature to the same repository and
  `cosign verify --key image/cosign.pub` passed against the registry. Record:
  `out/release/release-20261204T055831Z.json` (no `iso` field: `--no-build`
  published an existing artifact). The package was made public in the GitHub
  package settings before the acceptance run.
- **BIOS/EFI acceptance against ghcr (2026-12-04).** Two VirtualBox 7.2.8
  guests (BIOS and EFI64, 6 GiB RAM, 4 vCPU, 26.8 GB disk, VMSVGA + 3D)
  installed from `out/iso/aurora-live.iso` (`610cfca5…`) through the live
  installer's keyboard wizard with the account `alice`. `VBoxHeadless.exe`
  crashed on this host (`0xc0000005`), so both ran with the GUI frontend; a
  one-time GRUB `console=ttyS0,115200` boot plus
  `systemctl enable serial-getty@ttyS0` gave a text console over the
  VirtualBox UART (`tcpserver`), which is also where `sudo` works: an
  application terminal runs under the sandbox's `no_new_privs`, so `sudo`
  refuses there.
  - A bare `bootc switch` loses the staged deployment at shutdown: the
    shutdown finalize fails to remount the bind-mounted `/boot` read-write
    (the same failure `Apply` already works around). Running
    `ostree admin finalize-staged` while the system is up, then rebooting,
    makes the origin change stick.
  - BIOS: origin `ghcr.io/whitecostume/aurora:acceptance`; `check` reports an
    update, `download` verifies it with cosign and stages v2
    (`sha256:9bb900eb…`, a test image derived from v1 that writes
    `/etc/aurora/release`), `apply` reboots into `acceptance-2`, and
    `rollback` returns to v1. EFI repeats the loop on `:acceptance-efi`.
    SELinux is Enforcing and `systemctl --failed` is empty on v1 and v2 in
    both guests. Both versions report `44.20261203.0` (the test image
    inherits the label); `/etc/aurora/release` and the digests are the
    evidence.
  - Found and fixed: `booted_origin_path()` hardcoded the `.0` deploy serial.
    A switch that deploys the same commit again produces `.1.origin`, so the
    service fell back to `DEFAULT_IMAGE_REF` and cosign verified `:latest`
    (`MANIFEST_UNKNOWN`, because no `latest` tag exists) instead of the
    origin. It now reads `status.booted.ostree.deploySerial`; the test covers
    serial 1. The acceptance used a systemd drop-in
    `Environment=AURORA_IMAGE_REF=<origin>` until the fix ships in an image.
  - The v2 test image and the `acceptance`/`acceptance-efi` tags are
    acceptance-only; deleting the `9bb900eb…` package version removes both
    tags. The `v1` release is untouched.
- **Found and fixed while rehearsing.**
  - `release.sh` aborted silently right after a successful push: the digest
    came from `skopeo inspect | sed | head -1`, and `head` closing the pipe
    made the pipeline exit 141 under `pipefail`, so `set -e` killed the script
    with no message. It now asks skopeo for `{{.Digest}}` and an `ERR` trap
    names the failing line.
  - The image shipped world-writable files: a Windows/SMB build context
    reports 0777 for everything and `COPY` keeps it, so
    `/usr/lib/aurora/install-aurora.sh`, `install-to-disk.sh`, `cosign.pub` and
    the new trust manifests were 0777. The Containerfile normalizes the
    verbatim copies (0755 scripts, 0644 keys/manifests) and drops the
    install-time `resources` tree.
  - `just release` could not take flags (`release.sh` needs `--push`); the
    recipe now passes arguments through.

## Next slice

- **P6 in progress.** D6 is closed: every test the plan listed as unrun now
  runs on this host (see the table above), leaving only the DRM-on-real-GPU
  items. D1 is done (see the frame scheduling section), D9 runs in CI, X1–X3
  have landed (see the security hardening section), D5 is done (see the
  XWayland section), and X4/X5 are done (see the input-method and update
  contract section). The S2–S17 test/build cleanups are done (see the
  cleanups section) and the release pipeline is rehearsed end to end against
  the local registry (see the release pipeline section). P6 has no code work
  left: publishing to `ghcr.io` needs registry credentials this environment
  does not have, and the BIOS/EFI install + update/rollback acceptance has to
  run against the published digest on a VM; the hardware-only items need real
  hardware.
- **P5 answered.** The Vulkan spike is done and the answer is "not for 1.0":
  the driver-level blocker (no `VK_EXT_image_drm_format_modifier`, no dma-buf
  memory on the development device), the measured abstraction cost (1–2 weeks
  versus 4–8 for the renderer itself) and the trigger for revisiting are in
  `docs/adr/0002-vulkan-feasibility.md`. `aurora-comp --renderer-check` makes
  the answer reproducible on any machine.
- **P4 code complete.** N17 (the application store) is finished in code: the
  catalogue, cache, built-in fallback, URL precedence and Flatpak commands in
  `aurora_apps::store`, a curated 28-app catalogue, and the `aurora-store`
  window with Featured, categories, search, details, install, remove, Refresh
  and scope-aware state. Installs use the user installation because a
  system-wide install needs the polkit agent the session does not have; the
  store registers Flathub's user remote and refreshes appstream on launch
  (S12). It is launched by the shell as a trusted component so `curl` and
  `flatpak` are not blocked by appd's network/seccomp policy. The build-host
  pass — real Flathub install, then remove and prune, under the session's
  `NoNewPrivileges` — is recorded above. What remains is the same flow on an
  image rebuilt from this source in BIOS/EFI VMs, including interrupting a
  download and retrying. The command shape, scopes, remote registration,
  featured tab, built-in fallback and offline cache are covered by unit and
  headless tests.
- **PolicyKit agent (new).** `aurora-polkit-agent` registers for the session
  on the system bus and shows a Wayland password dialog; the setuid helper
  does the PAM work. The Flatpak installer now installs with `--user`, so a
  `.flatpakref` lands without a polkit prompt. `just polkit-agent` renders the
  dialog and the helper protocol is unit tested; a real polkitd + PAM prompt
  on the rebuilt image remains (same VM pass as the store).
- **P3 complete in code.** N13 (network settings over NetworkManager), N14
  (Bluetooth settings over BlueZ), N15 (pointer speed/acceleration over
  libinput), N16 (blank/suspend timers and a logind inhibitor) and the
  default-applications page have landed with their clients, settings pages and
  panel lines, verified against fake daemons on private buses, the real control
  path, a fabricated idle clock and a real `mimeapps.list` write. What these
  cannot prove — a real Wi-Fi adapter scanning and associating, a wrong key
  against real `wpa_supplicant`, a real headset pairing, real pointer feel, an
  actual suspend/wake cycle, polkit's prompt for a system-level change — needs
  a VM or hardware pass. P3's image items (bluez, wpa_supplicant,
  wireless-regdb, NetworkManager enabled) are in the Containerfile but only
  verified at the layout level.
- **P2 complete.** `aurora-files-core` (view state, file operations, the
  recycle bin and grid thumbnails, 46 unit tests) and `aurora-files`
  (breadcrumbs, sortable columns, list and grid views with image previews,
  multi-select, context menu, rename/new-folder prompts, the trash view with
  restore and empty, and in-window drag and drop with folder/Home/Trash
  targets) have landed. Cross-window and cross-application drag and drop has
  since landed too (`just dnd`): Files offers `text/uri-list`/`text/plain`,
  Editor opens a dropped file, Terminal inserts a shell-quoted path, and
  Escape cancels.
- **P1 code complete.** `aurora-apps` (the registry), N6 (the application
  grid), N9 (default handlers / Open With), N11 (the AppImage installer), N8
  (`aurora-editor`), N10 (the Flatpak installer), D8 (Flatpak font injection)
  and N7 (the local Flatpak repository) have landed. N7's real content fetch
  needs a networked build host; everything else about it is verified locally.
  The remaining P1 acceptance item is building the ISO that carries the
  repository and checking the offline first boot on a VM.
- **实体机开机加载页**：还需在 Intel/AMD GPU 和不同 UEFI 固件上复验
  Plymouth 与 compositor 之间的显卡交接。
- **Installed desktop close-out** — the fresh install, first-run wizard,
  boot lock, dock, launcher, Terminal, update service and portals are
  verified on the VM; still check reboot-from-the-power-menu and session
  restore on the installed system (the boot lock now needs the account
  password, so this is a manual VM pass).
- **QEMU software rendering** — investigate a display path for virtio-vga
  without virgl on the WSL host.
- **Publish the rehearsed image** — done: `ghcr.io/whitecostume/aurora:v1`
  (digest `sha256:a1500ca6…`). The package is public, and BIOS and EFI guests
  installed from the ISO complete `check`/`download`/`apply`/`rollback`
  against ghcr (see the release pipeline section). The `deploySerial` fix is
  source-only: the published v1 still hardcodes `.0.origin`, so the next image
  build must carry it before a second update on an updated system is trusted.
- **Hardware performance** — `just perf` is now a regression gate on llvmpipe
  (idle CPU 0.5% after frame skipping); the plan's 8.3 ms p95 at 120 Hz, <1%
  idle CPU and <300 MB RSS still need a real Intel/AMD GPU to verify. The
  remaining idle wake-ups are the fixed-rate loops (headless/winit pace at the
  refresh rate; DRM's calloop timer ticks at 8 ms), which only matters for
  power, not for the CPU percentage.
- **Physical touchpad validation** — M2's gesture layer is verified with
  synthetic libinput-shaped events in the headless harness; a real touchpad
  (thresholds, libinput tuning, 3 vs 4 fingers) still needs a Linux host with a
  touchpad. This is the last M2 item that cannot be closed here.
- **Per-plane scan-out** — the DRM backend still blits the whole scene into
  each connector target; a plane-per-window path would cut power and latency.
- **X11 popups** — landed (see the D5 section); the fixture test covers
  position, stacking and input.

## What landed in this session

### Studio redesign, P0–P2 (`a0cf950`, `5705743`, `bc17228`)

The active phase is the Studio redesign (see `docs/ui-redesign-plan.md`).
Foundation first, then the shell split, then the launcher, the smart centre and
the toast stack:

- `aurora-common::theme`: one token table (`Theme`, `Metrics`, `METRICS`,
  `ACCENTS`/`ACCENTS_LIGHT`, `on_accent`, `contrast_ratio`), consumed by the
  compositor, the shell and Settings. A test pins the accent relative-luminance
  threshold and another pins `work_left == dock_left + dock_w + dock_gap`.
- Wallpapers: `aurora-common/src/wallpaper.rs` lets the compositor and lock
  client select and cover-crop the same 4K/2560 PNGs. Both provide a procedural
  gradient when no image can be loaded. The first delivery
  carried a full-width rasterisation seam (plan Q21); the design team fixed the
  SVG filter region and `scripts/test-design-assets.sh` now fails hard if the
  row-mean step exceeds 700/65535.
- Packaging assets: `resources/assets/` holds the raster icon theme and the four
  wallpapers only (572 files, 18 MB). The design SVGs are deliberately excluded
  — nothing in the image decodes SVG — and the asset test asserts that.
- Work area: `ShellCommand::SetWorkArea` is published by the shell and cached by
  the compositor, with a 32/88 fallback so a compositor without a shell still
  maximises correctly. `toggle_maximize` uses it instead of the output rect.
- Window decoration: 34 px titlebar, four 34x34 controls (fullscreen leftmost),
  10 px radius.
- **Panel split (`5705743`)**: the 600x64 bottom panel became a 32 px top ribbon
  (anchored top+left+right, exclusive zone 32) and a 62 px left Dock (anchored
  top+left, margin 76/14). Layout is `aurora-shell/src/chrome.rs`, pure and
  unit-tested. Two defects the split exposed and this fixed:
  - the compositor's `layer_hit` ignored `input_region`, so the Dock's 160 px
    tooltip strip would have swallowed clicks over the work area;
  - the Dock resampled 512 px icons to 38 px with nearest-neighbour; new
    `aurora_apps::icon_for_size` picks the nearest size instead.
- **Launcher (`425e01c`)**: rebuilt to the design's 1040 px column. Geometry in
  `chrome::launch_layout` (8 tests); every row comes from `aurora-apps::Registry`
  now that the four hardcoded entries are gone; category chips fold freedesktop
  categories; "recent" reads `recently-used.xbel`; "frequent" sorts by
  `Settings::launches`.
- **Smart centre (`bc17228`)**: 402 px full-height drawer over a dimming veil,
  three panes (AI, notifications, quick settings) and
  `aurora-common::notifications::History`, capped at 100 notices in
  `$XDG_STATE_HOME/aurora/notifications.json`. Geometry in
  `chrome::drawer_layout`/`drawer_tiles`/`rows_that_fit` (7 tests). Building it
  found three layer-shell protocol violations (a 402x0 surface missing its
  vertical anchors, an all-four-anchor veil requesting the output size, a buffer
  attached before the first configure) and a compositor bug that read a
  requested height of 0 as 48 px.
- **Toast stack**: the design's 336 px card with a 30 px app tile, a semibold
  title, a body wrapped to two lines, a close button and a 2 px countdown bar;
  4.2 s lifetime, at most three cards (a fourth evicts the oldest), hover
  freezes the countdown and resumes from the remainder, and fullscreen/lock
  suppress the card while still recording the notice. Each card is its own
  layer surface because the acrylic backdrop is one rounded region per surface.
  `chrome::toast_height`/`toast_stack` (5 tests) and
  `TextRenderer::wrap_lines`/`rasterize_wrapped`/`rasterize_weighted` back it.
  `scripts/test-toast-stack.sh` covers one card, four (eviction), a hover held
  past the deadline and fullscreen suppression.
- **Quick-settings sliders (`aurora-audio`)**: the two sliders read and write
  the real devices. Volume goes through WirePlumber's `wpctl` (a new
  `crates/aurora-audio` with a thin CLI and 7 parse/round-trip tests) rather
  than linking libpipewire, because a hung daemon must not hang the shell;
  brightness is read from `/sys/class/backlight` (`aurora-common::backlight`,
  6 tests including vendor-vs-`acpi_video` preference and a zero-maximum skip)
  and written through logind's `Session.SetBrightness` in `aurora-power`,
  because sysfs is root-only. `chrome::slider_track`/`slider_hit`/
  `slider_percent`/`slider_thumb_x` (6 tests) are shared by painting and
  hit-testing, so the value a pointer picks and the value painted cannot
  disagree. Media keys are mapped in the compositor to
  `ShellEvent::MediaKey` and handled by the shell, which keeps one volume
  across the session instead of letting a focused player take the key.
  `scripts/test-quick-settings.sh` drives a fake `wpctl` and a fixture
  backlight tree: real levels, a drag to 92 % (which caught the pointer filter
  swallowing every motion event), and a volume key reaching the OSD.
- **Overview (`overview.rs`)**: the four workspace columns from the design
  replace the old "grid of the current workspace's windows". Geometry is a
  pure module (9 tests: the design's 100/24 padding, 12 px gaps, 560 px
  columns that shrink on a short output, 189 px minis with a 18 px label,
  crowded workspaces shrinking rather than overflowing, and hit testing that
  includes the label). Columns carry a `01 当前` / `02 2 个窗口` / `03 空`
  header, the active column is tinted, an empty column shows a dashed drop
  slot, clicking a column switches to it, and dragging a thumbnail into
  another column reassigns the window (the thumbnail becomes a 40 % ghost and
  the target column highlights). Windows on non-active workspaces now have
  their render elements collected while the overview is open — without that a
  dragged window showed an empty card. `scripts/test-overview.sh` covers both
  the four-column layout and a real pointer drag; writing it also caught that
  `test-workspace.sh` still clicked `470,760`, a point on the bottom panel
  deleted in P1.
- **Fullscreen capsule**: rebuilt to the design's `.app-fs-chip` — an 18 px app
  tile, the name, a muted "全屏" sub-label, an `Esc 退出全屏` button, a
  separator and AI, at 10/12 with a 9 px radius. Geometry is
  `chrome::fullscreen_chip_layout` (4 tests), fixed-width so the exit button
  does not move as titles change. It is summoned, not permanent: the compositor
  detects the pointer reaching the top edge (the capsule itself cannot report
  that — while hidden its input region is empty, which is what makes it
  click-through) and sends `ShellEvent::FullscreenEdge`, and the shell hides it
  three seconds after the pointer last moves. Both processes share
  `aurora_common::theme::pointer_at_top_edge` so the summon band cannot drift.
  `test-fullscreen-chrome.sh` gained a fourth scene that waits past the 3 s and
  asserts the capsule is gone.
- **Settings rewrite**: the design's 12-page nav (five groups, a search field)
  and its 1120×720 reference page. The architectural decision is that the page
  is never reflowed: it is composed at the reference size and the finished
  canvas is scaled into the window (`layout::zoom`, capped at 1.0), exactly as
  the design's `zoom = min(1, 1.0, 2.0)` rule says. That makes "a settings page
  never overflows" true by construction — the old code laid each page out
  against the window's own height, and the Appearance page's third card fell
  outside a 600 px window. `aurora-settings/src/layout.rs` (11 tests) holds the
  nav rows, groups, search filter and the scale/centring/inverse-pointer
  arithmetic; a new `Canvas::blend_canvas_scaled` (2 tests) box-filters the
  downscale so a 10 px label at 0.71× keeps its strokes. A new Wallpaper page
  shows the two Studio wallpapers and a "follow the theme" switch.
  Writing the tests caught a real defect in the scaled blit (the buffer's
  `Argb8888` byte order is B,G,R,A and the first version wrote R,G,B,A, swapping
  red and blue in every swatch) and three rotted assertions: fixed click points
  in `test-settings-policy.sh` and `test-settings-bluetooth.sh`, and
  "accent-blue" pixel counters in the display and Bluetooth tests that had been
  passing on zero pixels since P0 made the accent mint.
- **Lock screen**: rebuilt to the design's `.lock`. Geometry is
  `aurora-lock/src/layout.rs` (9 tests: the 360 px card and its contents, a
  112 px clock that stays above the card on a short output, the media card and
  the user dots, the design's -5/+5/-3/+3 shake, and a blank submission never
  reaching PAM). The screen paints the two-stop veil, the gradient mark with a
  tracked `AURORA STUDIO` wordmark, the clock and date, the glass account card,
  a media card, a notification summary and the user dots.
  A wrong password shakes the card for 350 ms and then leaves the border red
  until the next keystroke — the shake says "wrong", the red says "still
  wrong". Caps Lock reads from `update_modifiers` and shows an amber banner
  the moment the key changes. The user-dot count comes from `/etc/passwd`
  (uid ≥ 1000, a real shell, capped at five) rather than the prototype's three
  placeholders, because switching users is not implemented.
  `test-lock.sh` gained a third scene that asserts the session stays locked and
  the card's border is red; the first version of that assertion looked at a
  single row and saw the error text instead of the 1 px ring.

- **Workspace parallax and the unlock animation**: the switch now trails the
  wallpaper by 30 px (`workspace_parallax`, 3 tests, shared by both render
  paths), and a correct password raises and fades the lock card for the
  design's 420 ms before releasing the lock (`layout::unlock_progress`,
  2 tests). The unlock duration the lock reports is a *lower* bound: on
  llvmpipe 420 ms of buffer submission only fits a few frames before the
  loop's next deadline check has passed the deadline, and the test asserts
  "the animation ran" rather than "it ran for exactly 420 ms".

- **Settings card system and the 锁屏 page**: `aurora-settings/src/layout.rs`
  gained `card`/`row`/`card_height` (5 tests) so a page stacks its cards from
  one geometry instead of hardcoding a y per card. The new 锁屏 page uses them
  for three switches over what the lock screen shows, plus an auto-lock row
  that links to the Power page rather than duplicating the blank timer's
  control. `Settings::lock` (`LockSettings`, three flags, on by default) is
  read by the lock client at startup, so turning the media card off removes it
  from the next lock — `test-lock.sh`'s fourth scene proves that with its own
  `XDG_CONFIG_HOME`.

### Studio redesign, P5

- **Local calendar data (`e60c8b3`)**: `aurora-ics` parses line folding, the
  RFC 5545 text escapes and `DTSTART`/`DTEND` as `DATE` or `DATE-TIME`
  (including `Z`), and the shell merges `~/.local/share/aurora/calendar/*.ics`
  with the settings file's events into one sorted list. The month's dots and
  the day panel both read that list, so they cannot disagree. `RRULE` is kept
  as its first occurrence, `TZID` uses the written wall-clock time (no tz
  database), and `VTODO`/`VALARM` are ignored — each limitation is documented
  in the crate rather than guessed at.
- **Clipboard history (`a57aaf3`)**: `aurora-clipboard` stores text only,
  capped at 50 entries / 7 days / 256 KiB in a 0600 file created with its mode
  at `open` time (a create-then-chmod gap would expose it), and the shell
  watches `zwlr_data_control_v1` on its own thread so reading a selection
  cannot block the panel. `Super+V` opens the 460 px popover; without
  data-control the watcher ends with one log line and the UI keeps only what
  the shell itself copied. The popover says it reorders rather than pastes,
  because data-control has no set-selection request.
- **Global search**: `aurora-search` indexes applications, the 13 settings
  pages and the XDG desktop/documents/downloads/pictures trees (depth 3, 2000
  files, hidden entries and symlinks skipped). The settings page table moved
  to `aurora-common::pages` so the settings window's nav and the launcher's
  results share labels, keywords and CLI flags; `aurora-settings --<flag>`
  opens the matched page. A non-empty query replaces the launcher grid with a
  grouped 44 px list, and the rows that fit are the rows that can be clicked
  and selected (`chrome::search_layout`); hidden hits are reported in the
  footer instead of disappearing. `scripts/test-launcher-global.sh` covers
  app+file groups, the settings group, and Return opening both.
- **AI service protocol**: `aurora-ai` now owns the typed action contract
  (`AiAction`/`AiPlan`/`AiRequest`/`AiResponse`), a deterministic local
  planner (open app, search files, toggle dark/motion/transparency) and the
  approval state machine. `$XDG_RUNTIME_DIR/aurora-ai.sock` is 0600, checks
  `SO_PEERCRED` against the session uid, and requires the plan's nonce exactly
  once; plans expire after five minutes. Plans, execution starts and results
  extend the appd hash-chained audit log, and the service refuses to offer or
  run a plan when that write fails. Execution is intentionally small: appd
  launch, read-only file search and a checked settings write; move/rename/
  screenshot/display return "not wired" rather than pretending. History is
  `ai-history.json` (0600, 50 entries), the user unit and image install list
  carry the binary, and `scripts/test-ai-protocol.sh` drives a real socket
  through approval, nonce replay, search, cancel and refusal.
- **AI tab and permission modal**: the shell now connects to `aurora-ai.sock`
  (spawning the sibling service in a nested session), with the reader on a
  background thread and responses delivered through calloop. The AI tab is the
  delivery's card: 28 px orb, 44 px prompt field, three 22 px suggestion chips,
  the 151 px graded border, the progress card, real service history and the
  current focused window as context; the footer expands the history. A prompt
  opens the design's 520 px modal (18 px padding, 34 px steps, 30 px buttons),
  Return/允许并执行 sends the nonce, and the progress then completion toast and
  history follow the service. `scripts/test-ai-ui.sh` renders the tab, the
  modal and the allow path at 1440×900 and asserts that the setting and the
  history entry were written. The three design suggestion labels are kept;
  unsupported ones show the service's "not wired" message rather than a fake
  success. Clipboard-permission and a full conversation view remain.
- **Typography and launcher geometry**: `aurora-text::TextStyle` now carries
  weight, CSS-em tracking and tabular numerals through cosmic-text, with
  `draw_styled`/`rasterize_styled`/`measure_styled` and named design weights
  (250/400/500/600/650/700). The old code passed the default 400 almost
  everywhere; the launcher title/app labels/chips, settings headings and row
  labels, lock clock/date/name and ribbon now use the delivery's weights.
  The clock is finally 250 with -.04em tracking. The fix also caught a real
  centring bug: `rasterize` returns a bitmap as wide as its surface, so
  centring by `bitmap.width` left every launcher label and chip at the left
  edge; those call sites measure the shaped run first now. Launcher sections
  gained their design right-hand notes («最近 7 天», «共 N 个»), `Ctrl K` and
  `Esc` are keycaps, the footer follows the grid at 18 px instead of hanging
  at the screen bottom, and page dots only appear when paging is real.
  `scripts/wsl-test.sh` runs shell/launcher/app-grid/search/keyboard/global/
  settings/lock/smart-centre green.
- **Exact delivery fonts, converted at build time**: the OFL sources are
  vendored under `resources/assets/fonts/` (InterVariable.woff2,
  NotoSansSC-VF.ttf, JetBrainsMono-{Regular,Bold}.woff2). `install-assets.sh`
  converts the WOFF2 files with `woff2_decompress`, renames the variable
  source's family from "Inter Variable" to "Inter" with fontTools, and installs
  TTFs under `/usr/share/fonts/aurora`; the Containerfile installs
  `woff2-tools`/`python3-fonttools`, runs `fc-cache`, and no longer installs
  the distro Inter/Noto CJK/JetBrains packages. `aurora-text` builds its whole
  font database from those four files (locale zh-CN), so cosmic-text's swash
  path applies the real `wght` axis at 250/550/650 instead of picking a distro
  static face. `scripts/test-design-assets.sh` checks the sources, tool
  packages, converted files and families.
- **App interior sweep**: Files now uses the design's 8.5/650/.12em sidebar
  headings, 11/400 rows, 600 current crumb, 10/650 新建, 9.5 context menu and a
  centred status line; Editor is at 12 px/1.95 Mono code, 44 px gutter, 27 px
  rail rows, 10/400 tab and 8.5 Mono status, with `WEIGHT_TITLE` rail heading;
  Terminal is 11.5 px/1.64 Mono with the design's 16/13 padding; Store's
  header/detail/button weights are tokenised. The Files ops thresholds and
  crops moved with the window placement and the lighter exact Inter face.
- **Interface language, I1**: `aurora-common::i18n` ships a compiled
  `Language{ZhCn,En}` catalogue (54 keys, exhaustive `pair()` so a half-
  translated key is a compile error) and an atomic process language;
  `Settings.language` stores the BCP-47 tag (`zh-CN`/`en`) with a serde default
  so old files keep loading. Settings gained a 14th page in 个性化 — the
  delivery has no language page, so it is composed from the existing card/row/
  segmented vocabulary and marked in plan §13 as the one extrapolated surface.
  The nav labels and group headings, all 14 page titles/subtitles, the search
  placeholder/empty state and the window title now come from the catalogue;
  the segmented control writes settings and repaints in the new language
  immediately. `scripts/test-i18n.sh` renders the page in Chinese, switches via
  the same method a click calls, checks the file records `"language": "en"`
  and that the painted page changed; CI runs it.
- **Interface language, I2**: the shell now sets its process language from
  `settings.json` at startup and again on the existing mtime poll, so a change
  made in Settings repaints the ribbon and every open shell surface without a
  restart. Launcher title/placeholder/categories/recent/all-apps/footer/AI
  card, Dock tooltips, the full-screen capsule, the smart centre's three tabs,
  AI pane (including suggestions, progress, history, context and approval
  modal), notifications, quick settings, OSD, calendar and clipboard now come
  from the catalogue; AI errors use the language's own colon. Dates and
  relative times are formatted in `aurora-common::i18n` (`Fri, December 5`,
  `1 hr ago`) rather than `%a`, and settings search results re-label by page id
  so the result and the page it opens agree. Two fixed-size controls had to
  grow for English: launcher category chips and quick-settings slider captions
  are measured now (still the design's 46/60 px minimum in Chinese), and the
  `AURORA_DRAWER_TAB` test hook exposes the two panes without a shortcut.
  `scripts/test-i18n.sh` now captures Settings, launcher, ribbon, AI,
  notifications, quick settings, calendar and clipboard in both languages and
  asserts settings.json drives each one.
- **Interface language, I3**: `aurora-lock` sets its process language from
  settings before the first paint; the date line uses the full weekday
  (`Saturday, December 5 · Locked`), and the password placeholder, Enter hint,
  Caps Lock banner, media empty state, notification summary and PAM rejection
  all come from the catalogue. `aurora-ai` reloads settings after every request
  (the read is after `read_line`, so a switch made while the service waits is
  seen), and its plan summaries/steps/scopes, executor details and errors are
  generated in that language; history entries keep the language they were
  written in. `aurora-firstrun` maps its locale choice to the catalogue
  (regional variants share a language; unsupported locales fall back to
  English), defaults a fresh install to `zh_CN.UTF-8` instead of silently
  switching to English, and writes `environment.d/50-aurora-locale.conf`;
  `aurora-session.sh` writes the same file at login and imports
  `LANG`/`LANGUAGE` into the user manager and D-Bus activation environment.
  `LANG` keeps the regional locale while `LANGUAGE` follows the interface, so
  `en_GB` formatting and English UI can coexist. The installer is an English
  kiosk with no language step in the delivery, so it is left as delivered
  rather than inventing one. `test-lock.sh` gains an English scene,
  `test-ai-protocol.sh` an English plan on the same connection, and
  `aurora-firstrun` a locale-to-language test.
- **Nine interface languages**: `Language::ALL` now offers 简体中文, English,
  日本語, Italiano, Deutsch, Français, Español, Русский and Português (Brasil).
  The Settings language page is a nine-row list (the old two-segment control
  could not hold nine), the first-run locale map and the session's
  `LANGUAGE=en:en_US`-style priority list cover all nine, and relative time,
  weekday/month names and the ribbon/calendar/lock date formats are generated
  per language (`Oggi: 5 dicembre`, `Sat, 5 Dec`, `12月5日(土)`, …). The 201
  catalogue keys all carry the seven extra translations; the catalogue test
  fails on a key that is missing any language, and English remains the fallback
  only so a future key can be added before its translations. The font set stays
  the delivered Inter/Noto Sans SC — kana and Cyrillic are present, and Korean
  is deliberately not offered because the delivery has no Hangul font (tofu
  would be worse than a documented omission). `test-i18n.sh` adds a Japanese
  language-page scene.

### Localization I4/I5

- **I4 application chrome.** Every first-party window now reads
  `settings.json`'s `language` at startup and on its existing mtime poll, and
  takes its chrome from `aurora-common::i18n_apps`:
  - Files: 74 keys; sidebar places, context menus, sort headers, rename/new
    folder prompts, Open With, drag counts, trash states, the type column and
    every status-line combination are templates. `human_size` uses the
    language's decimal separator. Open With filters the file manager itself,
    and the new-folder prompt uses the `Name` field label instead of repeating
    `New Folder` as both title and value.
  - Editor: 25 keys; title, tabs, rail, prompts, find bar and status. `fit_line`
    measures with `TextStyle` rather than shrinking type.
  - Terminal: only its own chrome (title) is translated; shell output and OSC
    titles are untouched.
  - Store: 49 keys; `aurora-apps`' `locales`/`LocalizedApp` fall back exact
    locale → language → en → base per field, and search matches translations.
  - Settings: 240 body keys across the 14 pages. The language page is now the
    delivered `.lang-list`/`.lang-row` design: System group last (9/14), 42 px
    rows, 1 px gap, 10 px padding, 8 px radius, 11/600 names, 8.5 Mono BCP
    labels, 14 px tick, 8 px default tag, 9×11 hint, 2 px focus ring, arrow-key
    and Enter selection, and the 1120×720 canvas zoomed at 800×600.
    `zh-Hans` is display-only; `settings.json` keeps the compatible `zh-CN`
    value.
- **I5 quality.** `AURORA_PSEUDO_LOCALE=en-XA` is a process-level render mode
  applied *after* the language lookup: it is not a `Language` variant, does not
  enter `Language::ALL`, and leaves `Language::language()`/`index()` unchanged.
  It accents Latin text and appends `·` while preserving `{}` placeholders.
  Every new app catalogue has a nine-language coverage test, and each app has a
  `test-*-i18n.sh` scene covering zh-CN/en/de/ru/ja plus en-XA at its reference
  size. Date formats follow `localization.md` §5: English short month and a
  lock line with the year, Japanese full-width brackets, German abbreviations
  with periods, Spanish/Portuguese `de`, and both Russian month cases.
- **Tests.** `just check` passes (fmt, clippy, workspace unit tests). The
  affected scene suite passes: 21 recipes as root, and `term` as the
  unprivileged `aurora` user (`wsl-as-user.sh test-term.sh`) because a root
  bash prompt is red rather than the test's green `8FC265`. That root-only
  failure is an environment difference, not a regression. After the final
  machine-information migration, `settings`, `settings-system` and
  `test-settings-i18n.sh` were re-run green.
- **Known deviations** (also in `docs/ui-redesign-plan.md` §13):
  - The Defaults page keeps the functional 14-row MIME table instead of the
    delivery's 4-row icon/“restore defaults” table. The delivered version needs
    an image decoder in Settings and a new `aurora-apps` reset API, which is a
    separate IA/feature change.
  - The 800×600 settings capture includes the compositor's SSD titlebar, so it
    is not the delivery's whole-window zoom; the page canvas itself zooms and
    fits, and the content is complete.
  - `localization.md` §5 promises a “week start day” override that neither
    `settings.html` nor the language screens define. The shell keeps deriving
    the week start from the language until the design supplies the row.

### Cross-window drag and drop and MPRIS

- **Cross-window/application drag and drop.** The compositor implements
  `ClientDndGrabHandler` (drag icon at the pointer, enter/motion/drop/leave,
  copy/move negotiation, Escape cancel, cancel on lock) and an implicit
  pointer grab so `wl_data_device.start_drag` is accepted. Files creates a
  `wl_data_source` with `text/uri-list` and `text/plain` plus a 26 px drag
  card, while keeping the in-window folder/Home/Trash moves. Editor accepts
  `text/uri-list` and opens the first local file; Terminal inserts
  shell-quoted paths into the PTY without executing. Files also accepts
  external `text/uri-list`/`text/plain` offers: the Current/Folder/Home target
  is highlighted, the offer fd is read off the UI thread, and the file is
  copied into that directory; `just files-drop` drives folder/current/escape
  scenes with a real second Wayland source. `just dnd` drives six
  real-pointer scenes (hover, both drops, Escape, in-window regression). It
  also found a compositor panic: Smithay's `DnDGrab::drop` holds the seat
  `RefCell`, so the raise/focus after a drop is deferred to the next frame.
  Known limits: external drops are copy-only (a Move-only source is
  cancelled) and only Current/Folder/Home are targets — Trash and the other
  sidebar places refuse; touch/slot cancellation is not handled; Smithay 0.7
  has no public cancel API (Escape clears focus and unsets the grab); Files
  reads the source paths directly, so a future sandboxed Files needs the
  document portal; the test hook encodes app metrics and a 1280x800 layout;
  the design has no cross-app DnD baseline, so highlights reuse the accent
  token.
- **MPRIS media card.** New `aurora-mpris` (zbus 5 blocking) enumerates
  `org.mpris.MediaPlayer2.*`, picks Playing > Paused > Stopped, parses
  metadata/`mpris:artUrl`/`Can*`, and controls play/pause/next/previous.
  Shell polls on a background thread every 1 s and decodes `file://` covers
  off-thread; quick settings shows the design's `.media-card` (54 px, 34×34
  cover, 23/25 px controls) and `.media-empty` (52 px dashed, 26×26 system
  music note, no controls). Lock shows `.lock-media` (280×54, 32×32 gradient,
  1 px border, 11/9 px transport glyphs) and accepts pointer transport.
  `just mpris` runs empty/playing/paused/next/no-cover/lock scenes against a
  mock player on a private bus. Known limits: the empty-state body copy has
  no nine-language design key (it uses the existing no-player line);
  disabled/hover/pressed and the lock empty state are undefined by the
  delivery; long titles clip without ellipsis (two conflicting design
  rules); lock backdrop blur is not implemented; only dark baselines exist.
- **Tests and design acceptance.** `just check` passes. `just dnd` covers six
  real-pointer scenes, `just mpris` eight, `just x11-popups` the libX11
  fixture (menu/submenu position, stacking and click), and `just files-drop`
  four external-drop scenes; `files`, `files-ops`, `xwayland` and `shell`
  also pass. A UI designer measured the media card against
  `quick-settings.png`, `lock.png` and `qs-media-paused-empty-dark.png` and
  approved the empty state, system note, 11/9 px glyphs, lock border, 1 px
  inset and gradient highlight. `editor`, `term-input`, `lock` and `term`
  (as the unprivileged `aurora` user) passed in the previous batch; the X11
  and Files changes do not touch them, and `just check` reruns their unit
  tests.

### Baseline

### Lock screen (`bc87d5e`, `55711bf`)

- `crates/aurora-lock`: new trusted lock client. Requests
  `ext-session-lock-v1`, draws clock/date/account/password card over a gradient,
  authenticates through PAM (`login`, `AURORA_LOCK_SERVICE` override,
  `AURORA_LOCK_DEV_PASSWORD` in debug builds), then `unlock_and_destroy`.
- Compositor:
  - `SessionLockManagerState` filtered to the canonical `aurora-lock`
    executable (`trusted_lock_client`).
  - `SessionLockHandler`: `lock` hides UI and pauses capture, `unlock` restores
    focus, `new_surface` configures the full output size and gives it keyboard
    and data-device focus.
  - Both render paths (`render_locked_winit`, `render_locked_offscreen`) clear
    to opaque black and draw only the lock surfaces.
  - `locked` is confirmed only after a cleared frame is submitted.
  - Input gating: pointer motion/buttons, keyboard shortcuts, touch and new
    toplevel focus are all routed away from normal windows.
  - Screencopy (`Copy`) fails while locked; a queued control-socket screenshot
    is answered with an error.
  - Fail-secure: a lock client that dies after creating a surface keeps the
    session locked; a lock that never produced a surface is released after 3 s.
- Shell: `ShellEvent::Lock` drops launcher/toast and spawns `aurora-lock`;
  `Super+L` asks for it. `ShellEvent::Unlock` is reserved for tests.
- Tests/docs: `scripts/test-lock.sh` + `just lock`, `capability-gate` now
  asserts the session-lock global is hidden from ordinary clients, README and
  `docs/security-model.md` updated, `libpam0g-dev` added to setup.

### OSD and control centre (`dbb6c7e`, `ebe2866`)

- `NotifyMessage` gained optional `kind`/`value`; a tagged message becomes
  `ShellEvent::Osd` instead of a toast. `aurora-notify --kind volume|brightness|
  mute --value N` emits one.
- The shell draws a bottom-centre acrylic OSD (icon, label, percentage, accent
  level bar) that fades after 1.4 s and updates in place per kind.
- `Super+A` (keycode 30) or `ShellEvent::ToggleControlCentre` opened a 360×460
  panel: sysfs battery/network summary, dark-mode/reduce-motion/
  reduce-transparency switches (persisted immediately, panel stays open) and
  Lock screen / All settings actions. **The redesign moved both of these**:
  Super+A now opens the smart centre's quick-settings pane, notifications go
  to the bottom-right toast stack, and the pane's sliders read and write the
  real sink and backlight (see the P0–P2 section). The 360×460 panel is still
  the only power UI and is still compiled, but no key opens it; P3's user menu
  replaces it.
- `scripts/test-osd.sh` + `just osd` render the OSD and the quick-settings pane
  and assert the OSD is not a toast plus the level bar's fill fraction.

### File manager (`a37e646`)

- `crates/aurora-files`: 980×620 window with places sidebar, folders-first
  listing, detail panel (type/size/path/mtime), keyboard navigation, hidden-file
  filtering and OS errors instead of panics. Starts at `$AURORA_FILES_START` or
  `$HOME`; opening files stays with the portal.
- Launcher entry, demo/VM binary lists, `scripts/test-files.sh` + `just files`.

### Session restore (`adf2bf8`, `91c9dca`)

- `crates/aurora-comp/src/session.rs`: `$XDG_STATE_HOME/aurora/session.json`
  (0600, atomic rename), geometry keyed by app-id, 32-entry cap, debounced
  1 s writes plus flush on close/drag/resize/snap/maximize.
- On map the saved position, client size (one configure, `restore_sent`
  guard), workspace and maximized flag are applied, clamped to the output.
- Five unit tests in the module; `scripts/test-session.sh` + `just session`
  prove default placement/persistence and a restored hand-written layout.

### Live installation medium (`feat(live-installer)`)

- `crates/aurora-installer`: disk enumeration with the system disk and virtual
  devices filtered, account/password form, typed confirmation, threaded
  `aurora-install` with progress, `--list-disks`/`--dry-run`, five-step UI.
  Twelve unit tests, one of which caught `nvme0n1` being truncated to `nvme0n`
  by the partition-suffix stripper (that would have hidden a real system disk
  from the list).
- `aurora-installer.service` (conflicts with the session), compositor
  `--spawn-installer`, `scripts/build-iso.sh`, `just installer`/`just iso`.

### Installer and first-run wizard (`feat(installer)`)

- `crates/aurora-firstrun`: four-step wizard, `--apply-plan` for the installer,
  plan validation, marker + input preference + shared settings.
- `image/install-to-disk.sh` / `aurora-install`: bootc install-to-disk with a
  directory mode for tests; hostname/account validation.
- `aurora-session.sh` runs the wizard on first login;
  `aurora-comp --spawn-firstrun`; `XKB_DEFAULT_LAYOUT` from the wizard's choice.
- `scripts/test-firstrun.sh` + `just firstrun`; four new unit tests.

### Image build, signing and the Updates tab (`feat(image)`)

- `image/Containerfile`, `image/install-aurora.sh`, `image/README.md` and
  `scripts/build-image.sh`; the session/shell templates and
  `resources/aurora-session.sh`.
- `aurora-updated`: cosign verification before bootc, with three unit tests
  (missing key, rejected signature, accepted signature).
- `aurora-settings`: Updates tab + `--updates`, status and actions through
  D-Bus; `scripts/test-settings-updates.sh` runs it against a real service.
- `scripts/test-image.sh`: manifest, install into a temp root, permissions,
  unit wiring, Containerfile references, missing-binary failure.

### Connector hotplug (`feat(hotplug)`)

- `OutputState.global` keeps the `wl_output` id so an output can be withdrawn.
- `App::attach_output` / `detach_output`: publish/destroy the global, migrate
  windows, X11 windows and layers, re-index outputs, re-layout, re-configure
  layers; refuse to remove the last output or any output while locked.
- DRM: udev `Changed` rescans connectors, diffs against the live presenters,
  and adds/removes `DrmOutput`s through the startup path.
- `display.attach` / `display.detach` control requests; `just hotplug`.

### Runtime display configuration (`feat(display)`)

- Control protocol: `display.list|scale|mode|position`, `OutputInfo`, an
  optional-body `ControlRequest` and a `data` reply field.
- `OutputState` now stores `mode_size` separately from `logical_size` and has
  `set_scale`/`set_mode_size`; synthetic outputs keep the logical desktop and
  densify their mode, real connectors do the opposite.
- DRM modeset path: `apply_modes` validates against the connector's mode list,
  calls `DrmOutput::use_mode`, rebuilds the target and leaves the layout
  untouched on failure.
- Persistence: `Settings::displays` (per output name), written by the
  compositor on success and applied by `make_output` at startup.
- Settings UI: scale presets + Apply, plus `--apply-scale` / `--list-displays`.
- `just display-config`; test harnesses isolate `XDG_CONFIG_HOME`.

### M1 compositor completion (`feat(m1)`)

- `crates/aurora-comp/src/output.rs`: `OutputState`/`OutputLayout`, output
  spec parsing and six unit tests.
- Compositor: every place that assumed `output_size` now goes through the
  layout (windows, layers, locks, snapping, maximize, overview, workspace
  slide); `wl_surface.enter` plus fractional scale are announced on map and
  when a window crosses to another output.
- `drm.rs`: `probe_outputs` picks every connected connector, one
  `DrmOutput`/presenter per CRTC, per-output frame pacing, shared scene blit.
- `linux-dmabuf` + `wp_fractional_scale_v1` + `wp_viewporter` globals.
- `aurora-settings`: Display tab with arrangement map and per-output rows;
  `--display` starts there.
- `aurora-test-client --probe-protocols` reports the scaling globals and the
  fractional scale the compositor assigns.
- Tests: `scripts/test-multi-output.sh` (`just multi-output`) and
  `scripts/test-settings-display.sh` (`just settings-display`), both in
  `smoke`/`verify-all`.
- Test isolation fix: every recipe gets a private `AURORA_SESSION_FILE`, so
  saved window geometry cannot leak between recipes (this was the real cause
  of intermittent `minimize`/`restore` failures).
- WSL helper fix: `wsl-test.sh`/`wsl-suite.sh` remount `/tmp/.X11-unix`
  writable and clear stale X sockets, which un-breaks `just xwayland` after a
  sandbox run.

### First-boot account, PAM and session templates

- `resources/pam/aurora` → `/etc/pam.d/aurora`: `auth/account/password/session
  include system-auth` plus `pam_systemd.so`, so `PAMName=aurora` actually
  starts and logind grants the compositor the DRM seat.
- `aurora-session@.service` / `aurora-shell@.service`: per-user templates
  (`User=%i`, `XDG_RUNTIME_DIR=/run/user/%U`); the session pulls in the matching
  shell instance. The image enables no session on its own.
- **tty1 ownership**: the image masks `getty@tty1.service`, and the installer
  and session templates conflict with it. The first live VM boot showed
  getty@tty1 starting 0.5 s after `aurora-installer.service`; the getty became
  the active logind session, the compositor's DRM seat was revoked and the
  installer exited cleanly (the VM fell back to a text login). Serial and
  other VTs remain available. `test-image.sh` asserts the mask.
- `image/install-aurora.sh` installs both templates and the PAM file, and no
  longer creates a `graphical.target.wants/aurora-session.service` link for a
  user that does not exist yet.
- `image/install-to-disk.sh`:
  - `--account` + `--password-file` (0600/0400) creates the user with
    `useradd --root`, a SHA-512 `openssl passwd` hash, the home directory and
    the existing `wheel/video/render/input/seat` groups.
  - Target mode finds the root partition by its Discoverable Partitions root
    GUID (x86-64/ARM64), mounts btrfs with `subvol=root`, writes the account,
    the hostname and any first-boot plan, enables
    `aurora-session@<account>.service` and masks the installer. The previous
    live `/var` plan staging (which bootc does not copy) is gone.
  - `--dry-run` is a pure command printer again, so the installer test can run
    it without a disk or bootc.
- `crates/aurora-installer`: five steps, with a masked account/password form
  (Tab/Backspace/Enter), client-side validation matching the script, and a
  0600 password file passed to `aurora-install`. `--dry-run` delegates to the
  script, so the exact bootc command has one source of truth.
- `crates/aurora-firstrun`: the no-op `--apply-account` flag and its misleading
  test are removed; account creation is the installer's job.
- `scripts/build-iso.sh`: the bootc-image-builder config enables
  `aurora-installer.service`, so the live medium boots the installer instead of
  a session with no account.
- Tests: `just image-layout` creates "alice" in a fixture root and checks
  passwd/shadow/home/groups/session-link/installer-mask plus three refusals;
  `just installer` renders five steps and checks the delegated dry-run.

### Performance gate (`just perf`)

- `aurora-comp` has `--perf-report` and `--perf-warmup-frames`; the report is
  JSON (`frames`, `render_ms`/`frame_ms` p50/p95/max/mean, `cpu_percent`,
  `rss_kb`, `peak_rss_kb`). Warm-up frames are excluded before the CPU/RSS
  baseline, so startup cost cannot mask a regression.
- `scripts/test-perf.sh` runs a loaded headless scene (panel + acrylic + Mica
  window) and an idle one; defaults are 16.7 ms p95, 300 MB peak RSS and 100%
  idle CPU. It prints the measured values next to the hardware targets
  (8.3 ms p95 at 120 Hz, <1% idle CPU).
- Three unit tests cover percentile selection, warm-up skipping/JSON writing
  and the `/proc` helpers.

### M2 touchpad gestures and handoff (`feat/m2-gestures`)

- **libinput gestures**: the DRM backend now handles
  `GestureSwipeBegin/Update/End`, `GesturePinch*` and `GestureHold*`. The
  compositor publishes `pointer-gestures-v1`; pinch and hold are forwarded to
  the focused surface unchanged. Swipes with three or more fingers are the
  desktop's: horizontal travel drives the same 1:1 workspace projection as a
  touchscreen three-finger swipe, and vertical travel opens or closes the
  overview on release (60 px). Swipes with fewer than three fingers are
  forwarded instead of consumed.
- **Spring-based workspace transitions**: `WorkspaceTransition` carries a
  `Spring` for visual progress instead of a `Timeline`. Releasing a gesture
  seeds it with the gesture's instantaneous velocity, so a flick keeps its
  speed and a slow drag does not. A fast reversal cancels even past the
  distance threshold.
- **Catching an in-flight switch**: starting a gesture during a keyboard
  workspace switch consumes the transition and anchors the gesture at its
  current progress (a signed `gesture_seed_delta`). The pair is fixed: the
  gesture can finish the switch or pull it back, but reversing past its origin
  would need a third workspace on screen, so it clamps there. If the gesture
  ends at the origin, `active_workspace` is restored and focus follows, even
  though the keyboard switch had already advanced it.
- **Window-drag handoff**: `Grab::Move` tracks a low-passed pointer velocity;
  a release that will snap hands it to `pos_x`/`pos_y` via the new
  `Spring::set_velocity`. A compositor gesture interrupts a drag cleanly
  (the window is persisted first). Momentum older than 120 ms is dropped, so
  stopping before lifting does not fling the window.
- **Tests**: `just touchpad-gestures` runs the headless compositor with
  `--test-touchpad-gesture` and the test client with `--gestures` (it binds
  `pointer-gestures-v1`). It asserts pinch/hold delivery, vertical swipes that
  open and close the overview, a committed three-finger workspace swipe, that
  the consumed swipe never reaches the client, and that a gesture catching a
  keyboard switch cancels back to its origin. `just touch-swipe` still covers
  the touchscreen path. Unit tests add spring velocity handoff, rejection of
  non-finite velocity, and the commit/seed/velocity gesture maths. `just perf`,
  `workspace`, `snap`, `pointer` and `overview` still pass.

### M5 cgroup-keyed capability identity (`feat/m5-cgroup-identity`)

- `ClientState` now caches two identities resolved once from `SO_PEERCRED`:
  the canonical executable and the peer's cgroup scope from
  `/proc/<pid>/cgroup`. `aurora-app-*.scope` (appd's transient scope) and
  `app-flatpak-*.scope` mark a client as sandboxed.
- Every trusted gate checks the scope in addition to the executable:
  screencopy, data-control, acrylic, layer-shell, input-method/virtual-keyboard,
  and session-lock all refuse a sandboxed client. This closes the bypass where
  an app executes a world-executable signed binary (`aurora-shell`,
  `aurora-ime`, `aurora-lock`) from inside its sandbox. `wlr-layer-shell` is
  also hidden from app scopes at registry enumeration; the per-surface
  executable check stays authoritative.
- The shell, notify and control sockets check the peer's scope at accept and
  drop sandboxed connections, so a guessed socket path is useless.
- `--test-app-scope` forces the sandbox identity for every peer, letting the
  gate run without a systemd user manager. `just capability-gate` uses it to
  prove the signed shell binary loses screencopy, data-control, layer-shell
  and the control/notify sockets while the normal trusted path still captures
  and round-trips the clipboard. Five unit tests cover the cgroup parser
  (appd, Flatpak, session scopes, cgroup v1 lines, nested cgroups).

### M5 Flatpak update orchestration (`feat/m5-flatpak-updates`)

- `UpdateStatus` gained `flatpak_updates` and `flatpak_message`, and `Phase`
  gained `Applying`. `Check` still asks bootc about the image and then counts
  pending refs with `flatpak remote-ls --updates --columns=ref` for the system
  and session-user installations. Count failures (no flatpak, no remotes) go
  into `flatpak_message` and do not change the OS phase. The count uses
  `async_process`, so a slow remote does not stall `GetStatus`.
- New `ApplyApps` method and `aurora-update apps` command, authorized with the
  same polkit action. `apply_apps` starts a worker that runs
  `flatpak update -y --noninteractive` sequentially for the system installation
  (root only) and the session user's installation (`runuser` with `HOME`,
  `XDG_RUNTIME_DIR` and `DBUS_SESSION_BUS_ADDRESS` when root; directly when
  already running as the user). The session user comes from
  `AURORA_UPDATE_USER` in tests and logind `ListSessions` otherwise. `Cancel`
  kills the current Flatpak child; app updates never reboot.
- The Updates tab parses both new fields, shows pending app updates in the
  headline/fallback, enables Install when either an OS image is staged or app
  updates are pending, and routes the button to `Apply` or `ApplyApps`. While
  `downloading` or `applying`, the settings event loop polls `GetStatus` every
  500 ms and redraws, so progress and the final state appear without another
  click.
- Tests: `just update` gained two phases. A fake `flatpak` reports one system
  and two user refs, the service counts three, applies the user installation
  in place (a non-root service must not touch the system install) and reports
  "Applications updated"; a second phase cancels a sleeping update and checks
  the idle/cancelled state. Three unit tests cover status defaults, the
  lowercase `applying` phase and the `--user`/`--system` argument shape.
  `just settings-updates` still renders the tab.

### M5 RemoteDesktop portal (`feat/m5-remote-desktop`)

- `aurora-portal` exports `org.freedesktop.impl.portal.RemoteDesktop` with
  session objects implementing `org.freedesktop.impl.portal.Session`. Sessions
  carry app id, requested device mask, started state and clipboard_requested
  (the latter is false until the Clipboard portal lands). The `version`
  property is exposed lowercase (`#[zbus(property, name = "version")]`), which
  the frontend queries.
- `CreateSession` accepts an empty app id (the frontend passes one for
  unconfined callers), exports the session object at the handle path and
  caches the session. `SelectDevices` masks the requested types to
  keyboard|pointer. `Start` shows `aurora-picker --confirm-remote` (debug-only
  `AURORA_PORTAL_AUTO_APPROVE` for tests), marks the session started and
  returns `devices` plus `clipboard_enabled=false`.
- Input methods (`NotifyKeyboardKeycode`, `NotifyPointerMotion`,
  `NotifyPointerButton`, `NotifyPointerAxis`, `NotifyPointerAxisDiscrete`)
  send `input.*` requests over the compositor control socket. The compositor
  checks the peer executable and accepts only the canonical `aurora-portal`;
  a same-user ordinary client that guesses the socket gets `permission
  denied`, and input is refused while the session is locked. Touch, absolute
  motion, keysym translation and `ConnectToEIS` remain no-ops.
- `aurora-picker --confirm-remote` renders a dedicated consent card
  (app id, explanation, Allow/Deny). A click on Allow or Enter allows; Deny,
  Escape or closing the window denies and exits 1. The portal reads the exit
  status.
- Tests: `just remote-desktop` drives the backend directly over a private
  session bus (CreateSession/SelectDevices/Start, key/motion/button/scroll
  injection, close, post-close input ignored), drives the **real**
  xdg-desktop-portal frontend with `scripts/portal-remote-desktop.py`
  (skipped when python3-dbus/gi is unavailable), proves an ordinary client's
  `input.key` is refused and that the compositor logs it, and clicks Allow
  and Deny on the consent card. `just picker`, `just portal` and
  `just portal-file` still pass (the latter two under `dbus-run-session` on
  this host).

### M5 Clipboard portal (`feat/m5-clipboard-portal`)

- `org.freedesktop.impl.portal.Clipboard` is exported by `aurora-portal` and
  listed in `aurora.portal`. `RequestClipboard` marks the RemoteDesktop
  session; the impl RemoteDesktop interface now reports **version 2** (the
  frontend refuses clipboard otherwise; `ConnectToEIS` is a `NotSupported`
  stub) and `Start` returns `clipboard_enabled=true` only when the bridge is
  connected.
- `clipboard.rs` runs a dedicated Wayland thread with two data-control
  devices: the writer owns the selection for a session (`SetSelection`), the
  reader tracks the current offer and mime types. A compositor `Send` creates
  a pipe, emits `SelectionTransfer`, and keeps the write end for
  `SelectionWrite`; a copier thread feeds the compositor. `SelectionRead`
  pipes another owner's selection to the app, and reading a portal-owned
  selection is refused. Owner changes go to every clipboard-enabled session;
  closing a session releases ownership. Stale transfers expire after 10 s.
- `Session.Close` clears the bridge ownership and the enabled set. The bridge
  starts once the D-Bus connection is up; the portal still works without
  Wayland (clipboard just stays disabled).
- Tests: `just clipboard-portal` creates a session, requests clipboard,
  starts with `clipboard_enabled`, calls `SetSelection`, has a trusted
  data-control reader trigger the transfer (the Python test app answers
  `SelectionWrite` with the payload), then releases ownership, starts a
  data-control holder and verifies `SelectionRead` returns its bytes.
  `just remote-desktop` now also calls the **frontend** `RequestClipboard`
  before Start and asserts the frontend reports `clipboard_enabled`.
  `aurora-shell` gained hidden `--probe-data-control-read` and
  `--probe-data-control-hold` modes for these tests.

### M5 ScreenCast portal (`feat/m5-screencast`)

- New trusted helper `crates/aurora-screencast`: captures the first
  `wl_output` through `zwlr_screencopy_manager_v1` into a reusable shm buffer,
  normalizes rows to tightly packed BGRx, and exports a PipeWire video node
  (`media.class=Stream/Output/Video`) with a fixed size and frame rate. A
  capture thread keeps the latest frame in a mutex; the PipeWire process
  callback copies it into each buffer. The helper prints
  `node-id <id> size <w>x<h>` once the stream is ready and stays alive.
- `aurora-portal` exports `org.freedesktop.impl.portal.ScreenCast`
  (version 4, monitors only, hidden cursor only). `Start` shows the
  `aurora-picker --confirm-screencast` card (debug auto-approve for tests),
  spawns the helper, waits up to 5 s for the node line and returns
  `streams = [(node, {position, size, source_type=1})]`. The session owns the
  child: `Session.Close` kills it and removes the session.
- `OpenPipeWireRemote` is implemented by xdg-desktop-portal itself: it
  connects to the session PipeWire daemon, applies node permissions and returns
  the stolen fd. The backend only has to publish a valid node id.
- Trust split: `aurora-screencast` is in the **capture** list (screencopy +
  acrylic) but deliberately not in the clipboard list, so the capture helper
  cannot read or own the selection.
- Tests: `just screencast` starts a private PipeWire daemon and the real
  xdg-desktop-portal frontend. The Python test creates a session, selects a
  monitor, starts it, checks the returned stream, verifies the node exists in
  `pw-cli ls Node` and that `OpenPipeWireRemote` returns a socket fd; the
  consent card is clicked Allow/Deny like the RemoteDesktop one. The test
  skips cleanly when `pipewire`/`pw-cli` are not installed.
- The image manifest now ships `aurora-screencast`. The bootc image already
  installs PipeWire and WirePlumber at runtime.

### Signed image and real bootc updates (P0)

- `aurora-updated` now verifies the reference `bootc upgrade` actually follows.
  The booted deployment's **ostree origin** is authoritative
  (`/ostree/deploy/<stateroot>/deploy/<checksum>.0.origin`,
  `container-image-reference=`); the stateroot and checksum come from
  `bootc status --json`'s `status.booted.ostree`, because the origin file is
  named after the **deployment** checksum, not the commit checksum in the
  kernel `ostree=` argument. The `ostree-unverified-registry:` transport
  prefix is stripped. `bootc status --json`'s `image` field is only a
  fallback: on an OCI-installed host it can be a synthetic
  `ghcr.io/<machine-id>/aurora:latest` that no update is pulled from.
- `Apply` finalizes the staged deployment (`ostree admin finalize-staged`)
  before rebooting. On the layout `bootc install to-disk` produced for this
  image, `/boot` is a bind mount from the root filesystem and the normal
  shutdown-time finalize fails with `Remounting /boot read-write: Invalid
  argument`; the machine then rebooted into the old deployment and the update
  was silently lost. Finalizing while `/boot` is still writable makes the
  bootloader switch deterministic.
- polkit 126 answers `CheckAuthorization` with `(bta{ss})`, not the older
  `(bba{ss})`. The service now reads the first field of the returned structure
  instead of pinning the whole tuple, so `Download`/`Apply` reach the
  authorization decision again.
- `flatpak remote-ls --updates` is bounded to 20 seconds. A remote whose
  metadata fetch hangs previously kept the service's single-operation gate
  closed forever, which also blocked OS updates.
- The image ships the pinned cosign v3.1.6 binary at `/usr/local/bin/cosign`
  (checksum pinned in the Containerfile). `aurora-updated.service` runs it
  with `HOME=/var/cache/aurora` (`CacheDirectory=aurora`), because cosign
  creates its `.sigstore` trusted-root cache under `$HOME` and
  `ProtectHome=read-only` would otherwise make `/root` unwritable.
- `image/cosign.pub` now carries the generated release public key and the
  private key stays outside the repository. `image/README.md` documents key
  generation, signing by digest, verification, and the HTTP local-registry
  test path (`AURORA_COSIGN_INSECURE`, `registries.conf.d`).
- Installer fixes found while installing this image:
  - The live medium now boots SELinux **permissive** (`enforcing=0`), not
    `selinux=0`. With SELinux disabled the kernel has no
    `security.selinux` xattr handler, so `setfiles` cannot label the target;
    the installed system then denied dbus-broker the `/etc/passwd` read it
    needs and the whole system bus failed.
  - `label_target` reports `setfiles` failures instead of hiding them, and
    `create_account` creates and populates the account home explicitly
    (`useradd --root --create-home` left `/var/home/<user>` missing on this
    ostree layout).

**Verified end to end** on a fresh VirtualBox EFI guest installed from the
live ISO, against a plain-HTTP registry at `10.0.2.2:5000`:

1. `aurora-update check` reports v2 as available from the deployed origin.
2. `aurora-update download` verifies `10.0.2.2:5000/aurora:latest` with cosign
   against the pinned key, then bootc pulls and stages v2.
3. `aurora-update apply` finalizes the deployment, reboots, and the guest
   comes up on v2 (`/usr/share/aurora/release` = `v2`, SELinux enforcing,
   v1 listed as rollback).
4. `aurora-update rollback` reboots back into v1, with v2 listed as rollback;
   no failed units on either boot.

Earlier in the same session the image, push, `cosign sign`/`verify` by digest,
guest pull and `bootc switch` were verified separately. The test registry is
HTTP with `AURORA_COSIGN_INSECURE`; a release registry uses HTTPS without it.

## Verification status

Everything below ran on Ubuntu 24.04 under WSL2 with Mesa 25.2 / LLVM 20
(llvmpipe) and Rust 1.100.1.

| Gate | Result |
|---|---|
| `cargo check --workspace --all-targets` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo fmt --all -- --check` | pass |
| `just golden` | pass, baseline regenerated on llvmpipe (877 KB) |
| `just mica` | pass (wallpaper_diff 92609, titlebar_diff 0) |
| `just acrylic` | pass (panel_diff 34) |
| `just drm` | pass (graceful failure without `/dev/dri`) |
| `just term-input` | pass (1675 differing pixels) |
| `just shell` | pass |
| `just lock` | **pass** (locked and unlocked screenshots captured on state transitions via `--screenshot-on-lock`/`--screenshot-on-unlock`, PAM unlock, content restored, boot-lock exit codes) |
| `just osd` | **pass** (OSD 1246 accent px, control centre 5647 px) |
| `just files` | **pass** (sidebar 170 px text, 1658 accent, 120 listing) |
| `just session` | **pass** (default 197,232 / restored 401,336) |
| `just capability-gate` | **pass** (trusted shell captures and round-trips the clipboard; untrusted client denied; a signed trusted binary in the forced app scope loses screencopy, data-control, layer-shell and the control/notify sockets) |
| `just sandbox` | pass as a non-root user (cgroups skipped: no systemd user manager) |
| `just layer-trust` | pass (rejected at the acrylic bind on WSL) |
| `just ime` | pass |
| `just policy-signature` | pass |
| `just flatpak` | pass |
| `just flatpak-installer` | **pass** (file-manager confirmation, bundle metadata, reference and bundle deployments against a local signed repo) |
| `just polkit-agent` | **pass** (authentication dialog rendered headlessly with `--preview`; helper protocol, identity extraction and a fake-helper conversation unit tested) |
| `just store` | **pass** (list/detail/category/Featured/search; `--user install`; two-step `--user uninstall` + `--unused` prune; `--user remote-add` and appstream upkeep; installed marker; built-in fallback with no cache; offline cache) |
| Real Flathub install/remove (WSL) | **pass** (Calculator + GNOME runtime, about 1.6 GB, installed into the user installation through the store window under `setpriv --no-new-privs`; removed and the runtime pruned) |
| `just update` | pass after fixing a race |
| `just xwayland` | **pass** (xeyes composited: 30208 light / 33699 dark px) |
| `just settings-system` | **pass** (Network ink 5699 + accent 1607; Sound ink 5812) |
| `just settings-display` | **pass** (ink 6916, accent 2418, two outputs) |
| `just multi-output` | **pass** (1920x800 dual desktop; 960x600 at scale 1.5, fractional-scale=1.5) |
| `just display-config` | **pass** (1200x900 at 1.5x with clients told 1.5; 640x480 mode; settings CLI applied 1.25x; scale survived a restart) |
| `just hotplug` | **pass** (attach -> 2 outputs, window maps on the new one, detach -> window migrated, last output protected) |
| `just update` | **pass** (denied without auth; check/download/apply/rollback; the fake `ostree` proves Apply finalizes the staged deployment before the reboot; cancel; **unsigned image refused before bootc runs**; Flatpak refs counted, applied in place and cancelled) |
| VirtualBox EFI signed update | **pass** (fresh v1 install from the live ISO; `check` → `download` verifies `10.0.2.2:5000/aurora:latest` with cosign and stages v2; `apply` finalizes and boots v2; `rollback` returns to v1; SELinux enforcing and no failed units on both boots) |
| `just settings-updates` | **pass** (Updates tab renders live status through D-Bus: ink 7222, accent 1950) |
| `just remote-desktop` | **pass** (backend + real xdg-desktop-portal frontend; devices=3; keys/motion/buttons/scroll injected; untrusted `input.key` refused; consent allow/deny; frontend `RequestClipboard` reports `clipboard_enabled`) |
| `just clipboard-portal` | **pass** (RemoteDesktop session owns the selection; data-control reader triggers `SelectionTransfer`; `SelectionWrite` delivers the payload; `SelectionRead` returns another holder's bytes) |
| `just screencast` | **pass** (real xdg-desktop-portal frontend; monitor stream node 31 at 1280x800; `pw-cli ls Node` shows `aurora-screencast` as Video; `OpenPipeWireRemote` returns a socket fd; consent Allow/Deny) |
| `just portal` / `portal-file` / `picker` | **pass** (under `dbus-run-session`; Notification, Screenshot, FileChooser and the picker are unchanged) |
| `just image` (WSL, podman) | **pass** (15 binaries staged; Fedora 44 image `4d228baaaed1`, 2.95 GB; `ldd` clean, PAM/session templates/`aurora-install`, getty@tty1 masked, no user, empty machine-id) |
| `just iso` (WSL, rootful podman) | **pass** (2.6 GB bootable ISO `install.iso`, Fedora 44, sha256 `476868f7…`; **Anaconda installer**, not the custom live session) |
| `just live-iso` (WSL, rootful podman) | **pass** (2.8 GB hybrid ISO `aurora-live.iso`, label `AURORA`, sha256 `f3c336dd…`; squashfs has the enabled `aurora-installer.service`, live drop-in and the unpacked OCI layout at `/var/lib/aurora-oci`; QEMU reaches `graphical.target` but virtio-vga has no render node) |
| `just release --push --insecure` (WSL, local HTTP registry) | **pass** (v7 built with the mirror pinned, digest `sha256:a1500ca6…`, cosign verify OK; five `verify-trust` checks pass inside the digest-pinned image; Fedora's own repo config intact; live ISO rebuilt from that digest, 3.1 GiB sha256 `610cfca5…`; record in `out/release/`) |
| `just release --push --no-build` (ghcr.io) | **pass** (v1 published as `ghcr.io/whitecostume/aurora:v1`, digest `sha256:a1500ca6…` identical to the rehearsal so its ISO still matches; signature pushed to the repository and `cosign verify --key image/cosign.pub` passed against the registry; the package is public and the VM acceptance passes below) |
| VirtualBox BIOS ghcr update | **pass** (installed from `610cfca5…`; `check` → `download` verifies and stages the signed v2 test image `9bb900eb…`; `apply` boots `acceptance-2`; `rollback` returns to v1; Enforcing and no failed units on both) |
| VirtualBox EFI ghcr update | **pass** (same loop on `:acceptance-efi`: v1 → v2 → rollback; Enforcing and no failed units on both) |
| VirtualBox 7.2.8 `Aurora-Live` | **pass** (fresh install from `f3c336dd…`; keyboard-only wizard; dock/launcher/Terminal; portals active with the Aurora backend; `systemctl --failed` empty; second boot skips the wizard) |
| `bootc install` from the live OCI archive | **pass** (10 GiB loop disk, xfs, 75 layers, GRUB/bootupd, `Installation complete!`) |
| `clean-build` + `compact-wsl-vhdx.ps1` | **pass** (manual cleanup reclaimed ~16 GB inside WSL; the PowerShell helper marks the distro VHDX sparse) |
| `just image-layout` | **pass** (29 components into a temp root, templates + `/etc/pam.d/aurora`, the polkit agent unit wired into the session target, account "alice" created in a fixture root with a `$6$` hash, a home directory, session instance enabled, installer masked, three refusals) |
| `just firstrun` | **pass** (4 wizard steps rendered, plan applied to a staged root, invalid choices refused, installer handoff clean) |
| `just installer` | **pass** (fixture sysfs: live disk and virtual devices filtered out, delegated dry-run prints the exact `bootc install to-disk --wipe` command, 5 steps rendered with the account form, red destructive warning) |
| `just perf` | **pass** — loaded p95 3.1 ms, idle CPU 0.5% on this host. With frame skipping the idle scene draws nothing, so the idle run is bounded by `--exit-after-ms`; the gate's idle CPU limit is 10% |
| `just frame-skip` | **pass** — an idle desktop draws exactly 1 frame in 2 s; a mapped panel draws 6 and the shell keeps its snapshot |
| `just trust-signature` | **pass** — sign/verify, name and digest binding, and three compositor scenes: signed shell trusted, mismatched digest rejected, missing key rejected under `AURORA_TRUST_REQUIRE=1` |
| `just audit-chain` | **pass** — two real launches chain and verify; an edited entry breaks at line 1 |
| `just ime-sandbox` | **pass** — a planted addon in the app data directory is invisible to the IME, the process is not in an app scope, and the network namespace is private |
| `just sandbox` (X3 additions) | **pass** — the sandboxed process reports `oom_score_adj=500`, and `io_uring_setup`/`userfaultfd` return EPERM |
| `just touch-swipe` | **pass** (1:1 follow, commit at 29% / 1250 px/s) |
| `just touchpad-gestures` | **pass** (pinch+hold delivered to the client, vertical swipes open/close the overview, 3-finger swipe committed, consumed swipe not leaked, in-flight switch caught and cancelled) |
| `just workspace` / `snap` / `pointer` / `overview` | **pass** (keyboard switching, snap drag, pointer routing and the overview still behave with spring transitions) |
| full regression (43 recipes) | **pass** — one flake found and fixed: `doc-lifecycle` had a 10 s wait for a step whose own budget was 15 s, so a loaded suite run timed out |
| `cargo test --workspace` | pass (275 unit tests; `aurora-comp` includes the gesture maths, cgroup identity parser, frame-demand and perf recorder tests; `aurora-updated` covers the Flatpak status/arguments, polkit reply parsing, the origin image reference and the cosign insecure flags) |

The D6 gap list has been closed on this host. Previously unrun, now:

| recipe | result |
|---|---|
| `just ime-fcitx` | **pass** — real fcitx5 pinyin launched through `aurora-appd ime` (the service sandbox): preedit reaches the client, `你好` commits, the candidate popup renders (`fcitx5-remote --check` aborts harmlessly when no daemon is up) |
| `just settings-live` | **pass** — a settings file written while the compositor runs flips the theme (bg 234,235,238) and the accent, no restart |
| `just settings-policy` | **pass** — a network switch persists to `policies/<app>.json` and is audited |
| `just save-file` | **pass** — needed a session bus: under a private `dbus-daemon` the picker names a file, the portal creates it and the host receives the bytes with no delivery copy |
| `just doc-lifecycle` | **pass** — same bus: per-document revoke closes the portal descriptor, the FUSE path disappears and appd drops the document table |
| `just capability-gate` | **pass** — a real capture and clipboard round-trip for a trusted client; an untrusted one and a sandboxed trusted binary are both denied |
| `just drm` | **pass** (skips with a message when a KMS node exists) |
| `just drm-host` | **skipped with a reason** — this host *does* expose `/dev/dri/card0` (WSLg virtio-gpu), but it answers `EOPNOTSUPP` for `DRM_IOCTL_MODE_GETRESOURCES`, so no connector can be initialised. Real hardware or a QEMU virtio-gpu guest is still required |

Two of these only ran because of environment fixes:

* `save-file` and `doc-lifecycle` skip when `DBUS_SESSION_BUS_ADDRESS` is unset
  and `busctl` is missing. WSL has `busctl` but no session bus; a private
  `dbus-daemon` with an allow-all policy is enough, and that is how they were
  run. The skip message now names both conditions.
* `check-drm-host.sh` could never report *why* it failed: under `set -e` the
  `STATUS=$?` after the compositor call was unreachable, so every failure was
  a bare exit 1. It also treated "this KMS device cannot hand out resources"
  as a defect. Both are fixed: the status is captured with `|| STATUS=$?`, and
  an `EOPNOTSUPP` KMS node or an unopenable seat now exits 0 with a message
  naming the environment limit.

## Bugs found while continuing on this host (all fixed)

1. `install-to-disk.sh --root` created the account home under `$root/var/home`
   unconditionally. Only a bootc deployment has `/home` symlinked to
   `/var/home`; in any other root (`--root`, a non-bootc layout) the account
   ended up with no home at all. The home now follows the layout: `/var/home`
   when `$root/home` is a symlink, `$root/home` otherwise.
2. `test-perf.sh` started the shell and client after a fixed 400 ms sleep.
   On llvmpipe, EGL init plus font loading can take longer, and both then
   failed with "could not find wayland compositor" and never mapped. It now
   waits for the compositor socket.
3. `test-perf.sh` applied the absolute 16.7 ms budget on any host. A machine
   whose llvmpipe is slower than the reference (this 6-core WSL box sits at
   15–18 ms for the loaded scene) could never pass, so the gate was silently
   unusable there. It now accepts `--record-baseline`, storing per-machine
   numbers under `out/` and comparing with 1.5x (p95) / 1.2x (RSS) headroom;
   the absolute budget remains the default when no baseline exists.

## Bugs found by the first real build (all fixed)

1. `aurora-shell`: battery match arms mixed `(String, &str)` and
   `(String, String)`.
2. `aurora-portal`: `NotifyMessage` gained `kind`/`value`.
3. `aurora-comp`: `session.rs` needs a direct `serde` dependency.
4. `aurora-shell`: `draw_control_centre` and `toggle_launcher` held a
   `self.launcher` borrow across `&mut self` calls.
5. `aurora-comp`: `persist_window` built a snapshot while holding a
   `self.windows` borrow.
6. Two clippy lints (`bind_instead_of_map`, `manual_is_multiple_of`).
7. `test-update.sh` raced the asynchronous reboot spawn; now polls 2 s.
8. `test-layer-trust.sh` demanded a layer-shell rejection but WSL rejects the
   client at the acrylic bind first; both are accepted now.
9. `setup-dev.sh` put `DEBIAN_FRONTEND=…` after `$SUDO`, so it broke as root.
10. `scripts/test-osd.sh` asserted the wrong control-centre button row
    (panel-local 294 vs screen 464).
11. `scripts/wsl-test.sh` shared `XDG_RUNTIME_DIR`, so parallel runs collided
    on `aurora-shell.sock`.

## Bugs found by the first container build (all fixed)

The first real `just image` / `just iso` run in WSL found:

1. `scripts/build-image.sh` hardcoded a 13-binary list: it missed
   `aurora-firstrun`/`aurora-installer` and treated the `aurora-install` shell
   script as a compiled binary. It now derives both the release build and the
   staging copy from `install-aurora.sh --list` (15 binaries, scripts skipped).
2. `image/Containerfile` copied neither `resources/` nor
   `image/install-to-disk.sh`, so `install-aurora.sh` failed with
   `missing resource: resources/systemd/aurora-updated.service`. Both trees are
   copied to `/usr/lib/resources` and `/usr/lib/image` now.
3. Fedora package names: `wayland-server` is `libwayland-server`, and
   `inter-fonts` is `rsms-inter-fonts`.
4. `COPY image/cosign.pub*` fails when no key file exists. The repository now
   ships an empty `image/cosign.pub` placeholder and the Containerfile treats a
   zero-byte key as "no key" (`-s`), preserving the refuse-updates default.
5. Fedora 41 is EOL and current bootc-image-builder images no longer carry
   `fedora-41` osbuild repo definitions. The base moved to
   `quay.io/fedora/fedora-bootc:44`; the package list resolves there.
6. `quay.io/osbuild/bootc-image-builder` is no longer anonymously pullable
   (401). The script uses the upstream `ghcr.io/osbuild/bootc-image-builder`,
   which also carries the Fedora 44 repo definitions.
7. `build-iso.sh` needs `--rootfs xfs` (the base declares no default), root
   rights/rootful `/var/lib/containers/storage`, and `--pull=missing` to avoid
   re-pulling the bib image on every build.
8. The true live build needs `dracut-live`, which the image does not ship.
   The script downloads the RPM matching the image's `dracut` version and
   installs it into the extracted rootfs with `--nodeps`; `fuse`/`parted` are
   optional for the RAM overlay.
9. `bootc install` cannot see its source under `/tmp` (its import helper runs
   in a separate mount namespace). The payload must live under `/var/lib`; the
   live drop-in uses the OCI layout at `/var/lib/aurora-oci`.
10. QEMU's `virtio-vga` exposes `-virgl +edid` and no render node, so the
    compositor's GBM/GLES path exits gracefully; `virtio-vga-gl` with
    `egl-headless` also fails on WSL because the host has no DRM render node.
    This is a limitation of the QEMU configuration on the WSL host.
11. The first VirtualBox live boot showed `getty@tty1` starting 0.5 s after the
    installer; the getty became the active logind session, the DRM seat was
    revoked and the installer exited. The image now masks
    `getty@tty1.service`, and both the installer and session templates
    conflict with it. This also protects the installed desktop session, which
    uses the same tty1.
12. VirtualBox's VMSVGA `vmwgfx` rejected the compositor's incompatible
    connector-to-CRTC route with `Error testing state` (EINVAL). Legacy
    KMS also rejected the route. Using the encoder's compatibility mask
    allows the original atomic path to display Aurora's installer.
13. After the graphical boot worked, keys and clicks took 2-3 s to show.
    The DRM event loop flushed the Wayland display only from its
    socket-readable source, so input and frame callbacks waited for the next
    client request. `App` now owns the `Display`; the 8 ms timer flushes
    frame callbacks and the libinput callback flushes input immediately. On
    the rebuilt ISO a typed character appears within one screenshot of the
    key (well under the 2.4 s sampling floor).
14. Adding a UART for serial logs starts `serial-getty@ttyS0.service`, which
    logind treats as the active seat session; the compositor stopped
    consuming input and the last frame stayed on screen. Keep the UART off
    for graphical boots, or mask the serial getty
    (`systemd.mask=serial-getty@ttyS0.service`).
15. The first VirtualBox install failed with `no space left on device` under
    `/var/tmp/containers-image_oci…`: `oci-archive:` makes containers/image
    extract the whole 3 GB image into the live overlay, which is the
    RAM-backed `/run` tmpfs (50% of a 6 GB VM). The ISO now ships an unpacked
    OCI layout and passes `oci:/var/lib/aurora-oci:<image>`, so the blobs are
    read in place from the squashfs and the installer writes no large
    temporary copy.
16. With the payload fixed, the account step failed: the xfs root is an ostree
    physical root (only `/boot` and `/ostree`), the deployment lives under
    `/ostree/deploy/default/deploy/<checksum>.0`, and bootc's
    `finalize_filesystem` leaves it mounted read-only, so a fresh mount
    inherits an EROFS superblock. `install-to-disk.sh` now finds the
    deployment, bind-mounts the stateroot `/var` over its placeholder
    `var/`, and remounts the target read-write before `useradd`.
17. `useradd` and the first-boot plan created unlabeled inodes because the
    live environment ran with `selinux=0`. That also means the kernel never
    registered the `security.selinux` xattr handler, so the installer's
    `setfiles` call silently did nothing: `/etc/passwd`, `/etc/group` and
    `/etc/shadow` stayed unlabeled, and the installed system in enforcing
    mode denied dbus-broker the NSS read it needs to start. The system bus,
    logind and every service behind them failed. The live medium now boots
    SELinux permissive (`enforcing=0`), which keeps the xattr handler
    available, and `label_target` reports setfiles failures instead of
    hiding them. The deployment root itself is immutable, so `/.autorelabel`
    cannot be created there.
18. The installed desktop showed only the wallpaper/dock-less background:
    `aurora-shell@.service` connected to the default libwayland socket
    (`wayland-0`), while the compositor binds `wayland-aurora-0`, and `%U` in
    the unit's `Environment=` was not reliable for the template instance. The
    unit now computes `/run/user/$(id -u)` in a shell wrapper, exports
    `WAYLAND_DISPLAY=wayland-aurora-0`, waits for the socket, and disables
    the start-rate limit so a slow DRM init cannot leave the shell failed.
19. On the first-run wizard's Ready page the Enter key mapped to `Next`, and
    `Step::Ready.next()` is a no-op, so a keyboard-only user could not finish
    the wizard. Enter now selects `Finish` on the last page (unit-tested).
20. `bootloader-update.service` failed on every BIOS install
    (`bootupctl: opening EFI dir: No such file or directory`): the layout
    creates an ESP but leaves `/boot/efi` as an empty directory, and
    bootupd requires the ESP mounted there. A drop-in now gates the unit on
    `ConditionPathIsMountPoint=/boot/efi`.
21. Portals were inactive on the installed system: `xdg-desktop-portal` has
    `Requisite=graphical-session.target` (which refuses manual starts), no
    user target pulled the target in, and the Aurora backend had no D-Bus
    activation file. The session environment (`WAYLAND_DISPLAY`,
    `XDG_CURRENT_DESKTOP`) also never reached the user manager. The launcher
    now imports the environment, starts `aurora-session.target` (which pulls
    in `graphical-session.target`), then starts the portal and document
    portal; a D-Bus service file activates `/usr/bin/aurora-portal`. The
    frontend selects `aurora.portal` for FileChooser/Notification/Screenshot
    and a notification call activates the backend.

## Remaining known limitations

1. `aurora-lock` allocates a `SlotPool` buffer per redraw (per keystroke);
   acceptable for v1, worth pooling.
2. The lock scene captures relative to the lock state
   (`--screenshot-on-lock` / `--screenshot-on-unlock`) instead of absolute
   frame numbers; the password is still injected `lock_confirmed_frame + 20`
   frames later, which is deterministic relative to the lock.
3. Session restore applies the saved client size with a single configure, as
   xdg-shell specifies; a client that resizes itself afterwards wins. `just
   session` covers both the restore and the default placement.
4. Tests that assert accent pixels use blue-dominant thresholds tied to the
   default accent `40,6E,FF`; changing the default requires updating those
   assertions. `HOME`/`XDG_CONFIG_HOME` isolation keeps a developer's real
   settings out.
5. The WSL helpers derive the checkout from their own location and default
   `CARGO_TARGET_DIR` to `$HOME/aurora-target`, so they work from any mount;
   `wsl-bootstrap.sh` still writes the target-dir export for the build user.
6. Account creation is verified on a real xfs bootc install (ostree
   deployment + stateroot `/var`); the btrfs `subvol=root` layout is
   implemented but not exercised end to end.
7. The session template is single-seat: `TTYPath=/dev/tty1` is fixed, so a
   second user cannot log in graphically at the same time. Fine for v1; a
   greeter/seat manager is future work.
8. The installer's password fields are `TextInput` values that wipe their
   buffers on drop, and the install thread receives a `Zeroizing<String>`
   copy (S8); the generated temporary account file is 0600 and removed when
   the install process exits.
9. Touchpad gestures are tested with synthetic libinput-shaped events (the
   headless backend calls the same `App` handlers as the libinput source). The
   finger-count/axis thresholds and libinput's own gesture recognition still
   need a physical touchpad; this host has none.
10. The cgroup identity gate is exercised end to end with `--test-app-scope`
    (this host has no systemd user manager). The `/proc/<pid>/cgroup` parser is
    unit-tested for appd, Flatpak, session and cgroup-v1 inputs, but the full
    appd → scope → compositor path still needs a systemd host.
11. Flatpak orchestration is verified as a non-root service updating its own
    user installation. The root path (system install plus `runuser` into the
    logind-discovered session user) compiles and is covered by the invocation
    unit test only in its non-root shape; it still needs a real systemd host
    with both installations and remotes.
12. The Flatpak update count reads locally cached remote metadata. A remote
    whose appstream has never been fetched can report zero until an update or
    metadata refresh runs; `Check` does not hit the network on its own.
13. RemoteDesktop v1 supports evdev keycodes, relative pointer motion, buttons
    and smooth scroll. Touch injection, absolute pointer motion (which needs a
    ScreenCast stream), keysym→keycode translation and `ConnectToEIS` are not
    implemented.
14. The frontend half of `just remote-desktop` needs python3-dbus and
    PyGObject; `scripts/setup-dev.sh` (and CI) install them, and the test only
    skips when they are genuinely absent. The direct backend phase and the
    security gate do not need Python.
15. The Clipboard portal has one owner and no portal FileTransfer support:
    `application/vnd.portal.filetransfer` is passed through as opaque bytes,
    and a session cannot `SelectionRead` a selection the portal itself owns.
    Stale transfer pipes are dropped after 10 s. The frontend's signal
    forwarding and fd passing are exercised at the backend level plus the
    frontend `RequestClipboard`/`Start` path, not yet by a full sandboxed app.
16. The signed-update loop is verified on a VirtualBox **EFI** guest against
    a plain-HTTP registry; that test needs `AURORA_COSIGN_INSECURE` plus a
    `registries.conf.d` entry. A release registry uses HTTPS and neither.
    On a **BIOS** install the same layout leaves `/boot` on the root
    filesystem; `Apply` now finalizes early to work around the shutdown-time
    remount failure, but BIOS remains a test-only path.
17. The origin lookup uses `bootc status --json`'s
    `status.booted.ostree.{stateroot,checksum}` and the standard
    `/ostree/deploy/<stateroot>/deploy/<checksum>.0.origin` layout. If the
    origin file is unreadable the status image field is used, but the
    synthetic `ghcr.io/<machine-id>/...` reference is rejected; a schema
    change then needs `AURORA_IMAGE_REF` for verification. Unit tests cover
    the synthetic-reference filter.
18. The live ISO used for the acceptance predates the numeric-uid home
    creation in `install-to-disk.sh` (the EFI install still produced
    `/var/home/aurora`). Rebuild the ISO from the final image before
    publishing so a fresh install ships the exact updater and installer in
    the registry.
19. An OCI-installed deployment's `bootc status --json` can report a
    synthetic `ghcr.io/<machine-id>/aurora:latest` in `image.image`; do not
    use that field to decide what to verify. The origin file is authoritative.
20. ScreenCast v1 captures the first `wl_output` only, with the cursor hidden,
    at a fixed 30 fps. Frames go through shared memory into PipeWire (no
    DMA-BUF zero-copy), and persist/restore, window/region sources, multiple
    monitors and audio are not implemented. `just screencast` needs the
    `pipewire` daemon and `pw-cli`; it skips when they are missing. Source
    selection is the consent card, not a monitor picker.
