# Aurora Studio UI 重制开发方案

### 2026-12-11 显示与语言设置大字号与键盘

- 对照设计库 `settings.html` 与 `settings-accessibility.css` 的 `.nav`、`.content`、`.lang-row`、`.resolution-menu` 和 `.scale-actions`。1120×720 设置窗口的侧栏宽 224 px，800×600 场景下宽 176 px。125%／150% 的语言行高为 53／63 px，分辨率按钮高 33／39 px，弹层高 208／249 px。显示保留四行状态和一张缩放卡。
- `just settings-accessibility` 在 1120×720 窗口及 800×600 输出上验证即时字号、Tab／Shift+Tab、方向键、Home／End、焦点可见、滚轮、Esc 返回触发按钮、语言保存，以及分辨率和缩放生效。场景纳入 `verify-all`。`just settings-display` 与 `just accessibility` 覆盖原有入口。
- 设计截图在 `screens/settings-accessibility/`，原生截图及并排对照在 `out/settings-accessibility/`。对照覆盖两档字号、深浅色、四种强调色、高对比和减少动效／透明度。800×600 的原生窗口为会话工作区留出空间，客户区为 698×520，缩放预设可能分两行。分辨率列表和输出名使用合成器报告的数据。原生场景使用虚拟输出，真实显示器的禁用与失败状态待硬件复核。

### 2026-12-10 锁屏大字号与键盘

- 对照 `prototype.html` 的 `.lock-card`、`.lock-time`、`.lock-input`、`.lock-media`、
  `.lock-power` 与 `.lock-power-confirm`。125%／150% 卡片宽 380／400 px，密码框高 48／57 px。
  在 800×600 下垂直压缩时钟，保持密码、错误与 Caps Lock 提示完整可见。
- `just lock-accessibility` 用真实 Wayland 键盘验收焦点循环、密码提交、重启确认的默认取消、
  关闭后返回触发按钮、媒体能力与跳过无播放器控制。减少动效时错密码不抖动，解锁只淡出。
- 设计基线与原生截图覆盖深浅主题、四种强调色、高对比、减少动效和透明度。
  原生时间、账户与播放器来自运行状态，几何取整至逻辑像素。通知提示遵循锁屏隐私范围。

### 2026-12-10 智能中心 AI 面板大字号与键盘

- 对照设计库 `prototype.html` 的 `.ai-scroll`、`.ai-card`、`.ai-input`、`.ai-chips`、
  `.ai-progress`、`.ai-history-row`、`.ctx-card` 和 `.ai-footer`。
  两种参考尺寸下都保留 402 px 右侧全高抽屉。125%／150% 输入高 55／66 px，
  历史行高 53／63 px，固定页脚底距 14 px。
- `just ai-accessibility` 检查实时字号、键盘和滚轮滚动、三条和八条历史、上下文末项、
  进度操作、错误态、授权默认取消与焦点恢复，并纳入 `verify-all`。
  `just ai-ui` 继续覆盖 520 px 弹窗、审批、执行、撤销和后台运行。
- 设计 `screens/ai-accessibility/` 与原生 `out/ai-accessibility/` 对照覆盖深浅主题、
  四种强调色、高对比、减少动效和减少透明度。原生尺寸按逻辑像素取整。
  图标来自 PNG 主题，高对比描边和焦点色走原生主题，历史、时间、进度、通知未读数和上下文取实际数据。

### 2026-12-10 通知中心大字号与键盘

- 实现对照设计仓库 `prototype.html` 的 `.notif-scroll`、`.dnd-row`、
  `.dr-sec`、`.notif`、`.notif-footer`、`.dr-tabs .badge` 和
  `screens/notification-accessibility/`。1440×900 与 800×600 均保留 402 px 右侧全高抽屉，
  页眉、标签和页脚固定。125%／150% 下原生勿扰行高 53／63 px、通知行高 75／90 px。
  大字号下标题和正文各可换至两行，时间与移除键使用独立列。
- `just notification-accessibility` 驱动真实 Wayland 键盘和滚轮，检查 Super+N、即时字号、
  正反向 Tab、方向键、Home／End、未读徽标、勿扰期间收存、标记已读、移除和清空、
  历史持久化及 Esc 恢复原应用焦点。800×600 检查末行随焦点滚入、焦点环和高对比开关描边。
- `out/notification-accessibility/comparison/` 中左侧为设计，右侧为原生。对照覆盖深浅主题、
  四种强调色、高对比、减少动效／透明度、长内容、勿扰、已读和空列表。原生几何取整，
  图标使用 PNG 主题，主题取系统对比度和色彩，时间戳使用历史记录中的实际时间，
  「今天」沿用最近 24 小时的历史分组。通知 IPC 暂未提供应用 ID 或打开操作，
  来自 IPC 的未知应用显示 bell 占位。「通知设置」沿用当前系统设置入口。

### 2026-12-10 快捷设置大字号与键盘

- 对照设计仓库 `prototype.html` 的 `.drawer`、`.quick-scroll`、`.q-tile`、
  `.slider`、`.media-card`、`.quick-connection`、`.quick-footer` 和
  `screens/quick-accessibility/`。1440×900 和 800×600 保持 402 px 右侧全高抽屉，
  6 个磁贴保持三列两行。125%／150% 时原生磁贴高 83／99 px、滑块行高 43／51 px、
  播放卡高 68／81 px、连接行高 53／63 px。页脚和标签固定，中部纵向滚动。
- `just quick-accessibility` 使用 RemoteDesktop 输入验收实时字号重排、正反向 Tab、
  方向键、标签切换、设备不可用时跳过、亮度和音量调整、媒体播放切换、
  窄屏焦点与滚轮滚动，以及 Esc 关闭后恢复到原应用。高对比截图检查滑块、
  播放键和连接行的轮廓像素。场景修复了 Super+A 的 XKB 键码偏移。
- 原生与设计在 `out/quick-accessibility/comparison/` 逐图对照，左侧为设计。
  截图覆盖深浅、四种强调色、高对比、减少动效和减少透明度。原生的连接、
  可用开关和未读数来自运行状态，图标走 PNG 主题，焦点和主色使用系统主题。
  125% 的半像素尺寸取整。通知徽标见本页后续的通知中心记录。
  AI 和通知共用页眉键盘导航。场景使用模拟背光、
  PipeWire 和 MPRIS，硬件效果待实机复核。

### 2026-12-10 启动器与统一搜索大字号及键盘

- 对照设计仓库 `prototype.html` 的 `.launch-inner`、`.launch-search`、
  `.launch-chips`、`.recent-card`、`.app-tile`、`.launch-result`、
  `.launch-ai`、`.app-menu` 和 `screens/launcher-accessibility/`。
  1440×900 保持 1040 px 内容宽与 86 px 顶部位置。125%／150% 的原生搜索框高
  68／81 px，分类高 35／42 px，最近卡片高 70／84 px，结果行高 55／66 px。
- `just launcher-accessibility` 使用 RemoteDesktop 键盘事件验证实时字号切换、
  800×600 的四列网格、正反向遍历、末项滚入视口并打开文件、菜单返回焦点和
  Esc 恢复原应用焦点。另验证无匹配时的 AI 入口及关闭动画中的快捷键重开。
  原生截图覆盖深浅、四种强调色、高对比、减少动效和减少透明度，保存在
  `out/launcher-accessibility/`。
- 浏览器的窄屏原型按像素滚动整个内容列，原生保留搜索和分类，应用网格沿用翻页，
  结果按整行推进并在首行前显示分组标题。原生内容来自实际注册表和搜索数据，
  颜色取共享主题，控件几何取整到逻辑像素。原生应用图标的光学尺寸受 PNG 透明留白影响。
  `out/launcher-accessibility/comparison/` 保存原型在左、原生在右的对照。

### 2026-12-10 丝带日历大字号与键盘

- 对照设计仓库 `prototype.html` 的 `.cal[data-text-size]`、`.cal-head`、
  `.cal-grid`、`.cal-events` 和 `.cal-foot`，以及 `screens/shell/cal-text-*.png`。
  面板宽 324 px，1440×900 下锚点为 (926, 38)。125%／150% 日期格高 35／42 px，
  日程行高 45／54 px。日程区限制高度并滚动，页脚保留「打开日历」。
- Super+Alt+D 开关弹层。Tab／Shift+Tab 遍历翻月、选中日期、可滚动日程和页脚。
  日期方向键可跨月，Esc 把键盘焦点交回原应用，Enter 从页脚打开独立日历。
  场景 `just calendar` 也检查剪贴板历史退场时的焦点交接、实时字号和滚动，
  截图在 `out/ribbon-calendar/`。
- 原生 125% 布局将半像素的内边距和翻月按钮取整为 18／28 px。
  桌面原型在 800×600 以等比桌面加留边呈现，原生使用整个输出，日程能多显示一部分内容。
  原生用系统日期和共享主题，高对比颜色及所选日期可能与固定日期稿有差异。

### 2026-12-10 剪贴板历史大字号与键盘

- 对照 `prototype.html` 的 `.clip[data-text-size]`、`.clip-head`、
  `.clip-actions`、`#clipList` 和 `.clip-item`。在 1440×900 和 800×600
  使用居中的 460 px 卡片，125%／150% 的行高为 65／78 px。
  长语言的操作区可移到标题下方，记录正文单行省略，隐私说明和状态可换行。
- `just clipboard` 检查两档字号、滚动后的焦点、字号实时变更、键盘退出，以及
  原有的 Wayland 文本／PNG 还原。主题、强调色、减少动效和减少透明度分别留图。
  同时检查 Super+V 打开面板及按 Enter 启用历史。合成器使用 XKB 55 匹配 V 键。
  原生按完整行滚动；浏览器列表可滚动到部分行。原生截图使用实际相对时间和内容类型。

### 2026-12-10 独立日历大字号与键盘

- 对照 `stage-three.html` 的 `.calendar-tools`、`.month-grid`、
  `.agenda`、`.event-form` 和 `screens/stage-three/calendar-text-*.png`。
  日历读取系统字号并实时重排。125%／150% 的日期格最小行高为 65／78 px，
  工具栏和表单按钮为 43／51 px。窄屏日程栏换到月视图下方，表单按宽度换为单列。
- `just calendar-app` 在 1440×900、800×600 和 560×650 验证几何与真实键盘输入，
  包含跨月、正反向 Tab、焦点滚入视图、表单循环和 Esc 返回打开控件。
  `out/calendar-app/` 保存主题、强调色、减少动效／透明度与窄屏焦点截图。
- 窄屏原生窗口给 32 px 丝带留空间，表单遮罩及滚动范围限于客户区，
  同一焦点位置可能比全屏浏览器原型少显示一部分前后文。原生日期和时间使用文本输入，
  高对比按钮取共享主题配色。125% 的 42.5 px 控件高度取整为 43 px。

### 2026-12-09 无障碍设置

- 对照 `stage-three.html` 的 `.a11y-body`、`.a11y-content`、`.a11y-card`、
  `.a11y-row`、`[role=switch]` 和 `:focus-visible`。侧栏 224 px，窄屏 176 px，
  视觉卡片四行，字号控件高度随 100%／125%／150% 变为 34／43／51 px。
- `just accessibility` 在 1120×720 和 800×600 验证结构、字号持久化、键盘操作，
  并捕获深浅主题、四种强调色、高对比与减少动效、减少透明度。
- 原生设置复用完整导航、窗口控件及桌面工作区。独立原型的侧栏只显示当前页，
  窗口四周留 12 px。原生窗口在有 Dock 与丝带时使用可用工作区。交付只提供该页的
  大字号截图，其他原生窗口与面板的字号重排仍需逐界面的状态稿和场景验收。

### 2026-12-09 独立日历

- 对照 `stage-three.html` 的 `.window`、`.calendar-tools`、`.month-grid`、
  `.agenda` 和 `.event-form`，以及 `screens/stage-three/calendar-*.png`。
  1440×900 下窗口外框 1120×720，月视图 7 列 × 6 行，格间 4 px，右侧日程栏
  292 px。窄屏日程栏换到月视图下方，日期格最小 52 px。表单最大宽度 480 px。
- `just calendar-app` 在 1440×900 和 800×600 验证窗口与网格结构，
  用真实输入打开、校验、保存及编辑系列，并从顶栏弹层打开应用。截图位于
  `out/calendar-app/`，含深浅主题、四种强调色及减少动效、减少透明度。
- 原生标题栏、应用图标、窗口阴影和桌面面板由会话绘制。窄屏给 32 px 丝带留空间，
  因此窗口位于原型的 12 px 外边距再下移 32 px，日期、时间使用可键入的文本字段。
  表单遮罩覆盖窗口内容。当前日期来自系统时钟，ICS 沿用已有解析范围。

### 2026-12-08 应用意外退出弹窗

- `Aurora_Design/aurora-studio/app-crash.html` 的 `.crash-dialog` 和 `.crash-confirm` 定义主屏居中的 400×156 px 弹窗和 96×34 px 确定按钮。展开按 `.crash-dialog.expanded` 增至 560×420 px，`.crash-stack` 高 220 px，使用 JetBrains Mono 12/18。确认键、Enter 或 Escape 关闭，锁屏时等待解锁。
- `just app-crash` 验证 appd 的致命信号上报、收起与展开尺寸、滚动、鼠标选区、全选复制和缺少堆栈的状态。对照 `screens/app-crash/` 的深浅色、四种强调色及降低动效、降低透明度基线。原型使用浏览器滚动条，运行时在诊断内容溢出时绘制滚动指示器。场景使用独立桌面和测试堆栈，背景内容和字体抗锯齿随渲染环境有所不同。

### 2026-12-08 应用开发模式和 X11 标题栏

- `prototype.html` 的 `.app-menu` 与 `.app-menu button` 定义 172 px 宽、4 px 内边距加 1 px 边框及 28 px 行高。开发版启动器在末尾多一行「以开发模式打开」。`just developer-launch` 对照 `screens/app-menus/launcher-develop-{dark,light}.png` 检查菜单和终端生命周期。场景只注册一个测试应用，因此菜单随该测试应用的点击位置定位。
- X11 装饰复用 `prototype.html` 的 `.titlebar` 与 `.wic`，以 `screens/maximized.png` 的 34 px 标题栏和 10 px 图标为基准。`just x11-popups` 在 1440×900 验证先映射的对话框保持在主窗上方，并验证标题栏的最大化、最小化、恢复和关闭。

### 2026-12-08 文件选择、回收站、字体安装与任务队列

- 设计基线在 `Aurora_Design/aurora-studio/screens/desktop-followup/`。文件选择器按
  `desktop-followup.html` 的 `.picker-content`、`.file-columns`、`.row` 和 `.actions`
  使用 640×480 客户区、20 px 内边距、28 px 表头和 34 px 列表行。打开、保存和选目录
  共用列表与底栏。`just picker` 检查设计位置和尺寸，`just portal-file`、
  `just portal-fuse` 与 `just save-file` 检查结果及文档交付。
- `.font-content` 和 `.font-preview` 定义 560×336 客户区及 512×136 样张。
  `just font-installer` 从 Files 打开 `.TTF`，检查确认前无写入、确认后字体可由
  Fontconfig 发现，以及损坏字体在 800×600 下显示错误。
- `.files-toolbar` 和 `.trash-crumb` 规定回收站的 40 px 工具栏、11 px 标签与 62 px 标签锚点。
  `just files-ops` 从网格模式进入回收站，检查固定位置的回收站标签、列表和新建按钮区域。
- `.store-list` 和 `.store-row` 沿用 `store-v2.html` 的 66 px 行高和 8 px 间距。
  `just store` 检查等待卸载与运行中两种状态。卸载仍与安装互斥，空闲时立即开始。
- `just app-grid` 在 1440×900 用超过一页的应用，检查两侧箭头与双向滚轮显示正确页。
  单页网格仍对照 `prototype.html` 的 `.app-grid` 和 `.app-tile`。
- 已知对照差异：原生窗口由合成器绘制边框、阴影和标题栏。原生列表使用真实数据、
  文件名和系统主题色。回收站沿用 Files 的「废纸篓」文案和现有侧栏，独立原型用「回收站」。
- 低分辨率的设置页按原设计整体等比缩放。调整字号下限会改变侧栏及内容布局，
  待 800×600 的排版与可读字号规范确定后落地。

### 2026-12-08 已安装应用、Dock 自动隐藏与终端剪贴板

- 商店按外部交付的商店原型中已安装行与确认框绘制。应用列表按桌面原型的应用菜单尺寸增加第三行，只显示可卸载项。卸载确认由商店处理。确认页标题栏由合成器绘制，遮罩覆盖商店客户区。
- 最大化隐藏 Dock 默认打开。工作区仍扣除 32 px 丝带，最大化时可使用左侧 88 px。指针在左侧 2 px 停留 350 ms 唤出浮层，露出时窗口尺寸稳定。按交互反馈，停驻区对应 `.dock` 的顶部（本屏 y=76）到实际底部，随可见应用行数变化。原型的最大化处理覆盖整条左边缘。关闭设置后恢复 88 px 预留。`just multi-output-interaction` 在 1440×900 的偏移副屏验证上下边界和固定项变化后的停驻区，深浅基线见 `screens/stage-three/dock-maximized-*`。
- 终端沿用状态原型的菜单尺寸，包含复制和粘贴。现有编辑器接入会话剪贴板，终端粘贴支持 bracketed paste。终端场景在 1440×900 用指针选中中英文并验证 PTY 收到剪贴板内容。

### 2026-12-08 第三阶段多屏验收

- 按 `prototype.html` 的 `.c-topbar`、`.dock` 与 `.app-fs-chip` 对照
  `screens/stage-three/dual-*`。每个 1440×900 输出顶部丝带 32 px，Dock
  从本地 (14,76) 开始、宽 62 px，工作区从 (88,32) 开始。全屏控制条
  距所在输出上 10 px、右 12 px，高 32 px。原生控制条保留 299 px 固定宽度，
  让窗口标题变化时退出按钮位置稳定，设计稿则随内容宽度变化。应用图标和玻璃效果
  仍有既有差异。双屏场景用有色 Wayland 测试窗验证渲染与输入。
- `just multi-output-interaction` 以两个 1440×900 输出驱动真实客户应用，
  断言跨屏落点、菜单和启动器归属、全屏只隐藏本屏、偏移输出的唤出边缘及精确退出目标。
  截图位于 `out/multi-output/`，覆盖深浅色、四强调色、减少动效、减少透明度，
  以及虚拟拔插恢复。物理连接器的 DRM 验收待硬件。
- 工作区选择、同时多窗全屏、部分其他弹层的输出归属仍待完善。
  独立日历和无障碍由设计仓库 `docs/stage-three.md` 交付，原生实现待续。

> 设计来源：`D:\githubs\Aurora_Design\aurora-studio`（方案 C「创界」，2026-12-04 交付）
>
> 代码基线：`main` @ `2e813de`（2026-12-04）
>
> 目标：按设计交付把 Aurora 的 Shell、窗口、面板、锁屏、设置与核心应用重制为
> Aurora Studio 视觉，并把设计里出现、但当前系统没有的功能补齐。
>
> 本文是开发方案与资源/决策清单，不是最终排期承诺；需要用户确认第 6、7 节
> 后再进入实现。

---

### 2026-12-08 Alt+Tab 与剪贴板历史

- 切换器按 `prototype.html` 的 `.switcher`、`.switcher-card`、`.switcher-preview`
  实现。两张卡片时为 438×239，卡片 196×144，预览 180×102。剪贴板对应
  `.clip`、`.clip-item`、`.clip-status`，四行中文卡片为 460×303，每行 52px。
- 设计基准位于 `Aurora_Design/aurora-studio/screens/desktop-overlays/`。
  `just switcher` 通过真实键盘路由检查循环、反向、确认与取消，并从参考尺寸截图
  验证两个客户端在各自缩略图中可见。`just clipboard` 验证文本、PNG 和从选区读回的内容，
  截图放在 `out/frame-switcher-*.png`、`out/frame-clipboard*.png`。
- 已知视觉差异：原型 `.scrim` 使用 CSS 高斯模糊，原生复用合成器的 Kawase 模糊。
  剪贴板的模糊采样桌面场景，原型也采样 Dock 和丝带；原生卡片阴影使用现有圆角绘制。
  Wayland 的 PNG MIME 通常只包含字节，缺少文件名时用 PNG 标签，原型示例提供了文件名。

### 2026-12-07 安装队列与全屏恢复

- 商店以既有的 `store-v2.html` 度量显示会话中的安装队列。重新打开商店直接进入现有队列页，
  队列列表沿用 192 px 边栏及 66 px 行高。新版独立队列稿的差异见下方商店记录。
- 全屏退出依据 `prototype.html` 的 `exitAppFullscreen()` 恢复先前矩形与最大化状态。
  非全屏窗口的标题栏在工作区顶边以下，基线参照 `screens/fullscreen.png` 与 `screens/desktop-dark.png`。
  `just desktop-interaction` 在 1440×900 检查 Files 的窗口位置、尺寸、最大化状态、拖动与上边缘缩放，
  并捕获深浅主题、四个强调色、减少动效与减少透明度场景。

### 2026-12-07 Files 多选与 Dock 强制关闭

- 用户授权复用既有组件。Dock 按 `prototype.html` 的 `.app-menu` 和 `.app-menu button`
  使用 172 px 宽、5 px 含边框内距与 28 px 菜单行。现有 `screens/app-menus/` 的两行基线
  未包含「强制关闭」，运行中的 Dock 应用按同一度量新增第三行。
- Files 沿用 `prototype.html` 的 `.frow.on`、`states.html` 的列表与网格选中态，以及
  `.snap-preview` 的强调色填充和描边绘制框选。无法打开文件时复用「打开方式」卡片，
  空候选内容使用已有短提示的 130 px 高度。设计交付缺少多选、框选和空候选的独立截图。
- 与 `screens/app-menus/dock-unpin-dark.png`、`screens/states/files-dark.png` 和
  `screens/states/dialogs-dark.png` 对照。`just desktop-interaction` 在 1440×900 驱动真实鼠标与键盘，
  检查 37 px 列表行、选中的行、无候选提示尺寸、双击启动及运行应用的第三个菜单操作。
  截图覆盖深浅主题、四强调色及减少动效／透明度。PhotoCraft 沿用自身装饰，以设计规范的
  工作区左 88 px、顶 32 px 为窗口恢复边界。

### 快捷设置与文件管理器「最近／星标」

- 智能中心沿用 `prototype.html` 的 `.drawer` 和 `.q-tile`，磁贴两行、每个 66px。
  无提供方时按 `shell-states.html` 的 `.q-tile.disabled` 和 `screens/shell/qs-interact-*`
  降低不透明度并关闭点击。系统节能使用真实电源模式。投屏由镜像内的 GNOME Network
  Displays 负责设备选择与断开，沿用 Aurora 已交付的屏幕共享授权。
- `prototype.html?files=` 与 `screens/files-collections/` 补齐最近、星标、两种空态、添加和
  取消星标。实现沿用 178px 侧栏、40px 工具条、29px 表头和 37px 行高，通过 `.collection-name`
  补实际上级目录。`just files-collections` 和 `just quick-switches` 在 1440×900 采集深浅、
  强调色、减少动效和减少透明度，并检验真实点击路径。原生窗口装饰、图标栅格和文件数据
  仍由各自的实际内容决定。Miracast 的电视连接需在支持 Wi-Fi Direct 的机器上验收。
- 已知偏差：Files 原有列表使用简化文件类型图标，原生窗口边框与设计的圆角合成存在差异；
  测试环境没有实体电池、亮度设备、音量设备或播放器，快捷设置按无设备状态显示。

### 2026-12-07 桌面交互与商店队列修复

- 按用户确认，Dock 以 `prototype.html` 的 `.dock` 与 `.dock-bottom` 为准，
  去掉底部头像和相邻 4 px 间隙。六个应用时高度为 475 px，回收 30 px，
  废纸篓下方保留 9 px 内边距。现有 `screens/desktop-{dark,light}.png` 仍含头像，
  该处差异来自本轮需求。1440×900 场景检查锚点、高度和图标。
- 安装队列使用 `store-v2.html` 的 `.sidebar`、`.toolbar`、`.list` 和 `.list-row`，
  参考 `screens/store-v2/installed-{dark,light}.png`。新版交付暂无独立队列稿，
  按用户确认复用现有框架与 66 px 行，保留进度、等待与取消。1120×720 场景覆盖
  点击队列、取消等待项及列表滚轮，另有深浅色、四种强调色和辅助选项捕获。
- 安装器沿用 `appimage-installer.html` 的 `.appimage-icon` 40×40 槽位。
  真实包使用包内 PNG，交付中的字母样例对应缺失图标的情况。
  Flatpak 引用文件使用已缓存的 AppStream 或导出图标，首次安装后会读取新增的本地图标。

### 2026-12-07 Dock、启动器与通知抽屉验收

- 参考 `prototype.html` 的 `.dock`、`.launch-inner` 和新增 `.app-menu`，以及
  `screens/app-menus/` 的 1440×900 基准。菜单宽 172 px，两行各 28 px，左右入口共用布局。
  应用数量取实际安装记录，缺少最近使用记录时省略该区。Flatpak 品牌图标优先于示意图。
- 参考 `.veil`、`.drawer` 和 `quick-settings.png` 修复退出时的背景接缝。
  商店搜索沿用 `store.html` 中 `.store-search` 的 320×38 px 输入框，焦点时绘制光标。
- 运行截图通过 WSL 无头场景生成。桌面基准使用原型示例窗口、壁纸和应用数据，场景截图
  采用本地应用目录和测试数据，所以图标数量、窗体内容及背景亮度存在差异。

### 2026-12-07 通用应用安装器

- 用户授权以 AppImage 窗口为基线，在外部设计库补齐 Flatpak 的八态、引用确认、
  权限行、依赖解析、下载、部署和运行时完成态。规格为
  `aurora-studio/docs/app-installer.md`，39 张基线在 `screens/app-installer/`。
- 共用客户端 560×406、文件卡 512×84、按钮 128×32/间距 8。
  `.package-runtime` 的第三行与 `.package-permissions` 的四行视口沿用交付数值。
  `just flatpak-installer` 生成 `out/frame-flatpak-design-*.png` 并比对设计客户端；
  事务场景另行验证权限预览、取消、替换和启动路由。
- 已知差异：系统装饰与字体栅格化由原生渲染器负责。Flatpak 不暂停正在进行的事务，
  取消确认中的结果以 Flatpak 返回的部署状态为准。

### 2026-12-07 本地应用安装入口（早期实现）

- Files 的安装入口最初分别打开 AppImage 与 Flatpak 确认窗口。
- `just flatpak-installer` 在 1440×900 捕获双击后的确认窗口、捆绑包权限行与安装结果，
  并用临时签名仓库检查实际安装。捕获为 `out/frame-flatpak-*.png`。

### 2026-12-07 AppImage 安装器设计与实现

- 用户明确授权在设计仓库补齐后开发。设计源为外部
  `aurora-studio/appimage-installer.html` 与 `docs/appimage-installer.md`，
  客户端 560×406，系统标题栏 34；八状态均有深浅 PNG，另有四强调色、两进度子阶段、
  长文件名、焦点、hover、九语言文案、800×600 与辅助选项，共 35 张设计基线。
- Rust 常量引用 `.appimage-content`、`.appimage-file`、`.appimage-actions`：
  横向 padding 24、文件卡 512×84、操作按钮 128×32/间距8；标题18/650、正文12/400。
  本地文件检查、确认与替换、后台复制、结果、取消确认和取消完成有对应行为。
- 之前的入口没有图形窗口；原生后验捕获是 `out/frame-appimage-*.png`。
  `just appimage-ui` 在 1440×900 与 800×600 检查真实卡片边界、按钮、双击入口与写入时机，
  并直接读取外部设计图比较客户端区域，不在本仓库存一份参考图。
- 已知偏差：浏览器与 cosmic-text 字体栅格化存在像素差异；窗口边框、投影、图标槽和
  圆角由现有 compositor 共用装饰负责，客户端比对不把这部分差异当作自己的布局基准。
  首轮深色确认客户端区域归一化 MAE 为约 1.1%。场景以 3.5% 为比较上限并同时断言结构。
  真实名称、大小、复制百分比来自所选文件；设计里的 24 MiB 与 46% 仅用于基线预览。

### 2026-12-07 密码输入光标、浏览器菜单与 AppImage 缺口

- 密码栏核对 `prototype.html` 的 `.lock-input`、`.lock-input input` 和
  `.lock-input:focus-within`，参考 `screens/lock.png` 与 `screens/lock-light.png`。
  输入框仍高 38、圆角 9、横向 padding 10、图标 13、gap 8；文字改为交付的 11 px。
  焦点采用 1 px 强调色边框与 3 px accent-soft 外环，输入光标沿用原生输入框文字颜色。
- 前后捕获：`out/frame-lock-before-caret.png`、`out/frame-lock.png`；输入后为
  `out/frame-lock-input.png`。`scripts/test-lock.sh` 在 1440×900 对空框与已输入后的
  光标作像素断言，并捕获深浅、四强调色、减少动效与减少透明。
- 已知偏差：本轮仅修复输入可见性，沿用已记录的锁屏卡片垂直位置偏差。
  正常状态输入光标按 550 ms 半周期闪烁，减少动效时常亮；原型使用浏览器原生光标，
  没有独立的光标动画 token。
- 浏览器修改为 xdg-shell 能力声明和菜单协议修复，不改第三方应用的布局。
  菜单夹具截图为 `out/frame-xdg-popup-{visible,clicked,dismissed}.png`，
  与 `just xdg-popups` 一起验证位置、父窗口外绘制、点击和关闭。
- 当时 AppImage 缺少专用交付。后续用户授权补齐设计并开发，见上方安装器记录。

### 2026-12-07 电源菜单、Dock 与锁屏回归

- 头像菜单对照 `prototype.html` 的 `.menu`、`.menu-head`、`.menu-item`，
  以及新增的 `screens/user-menu-{dark,light}.png`。菜单锚在上 36、右 10，
  宽 210、六行各 30。电源弹窗对照 `.power-dialog` 与
  `screens/{power-off,restart}-{dark,light}.png`，居中 250×128。
- `scripts/test-session-menu.sh` 在 1440×900 捕获菜单、深浅主题、四强调色、
  减少动效与减少透明，检查六行、两种确认和取消。 `scripts/test-shell.sh` 在
  同一尺寸检查 Dock 上 Files 的悬停和点击，`scripts/test-lock.sh` 从头像菜单
  打开锁屏并核对光标。
- 已知偏差：锁屏仍沿用现有卡片的垂直定位，设计的用户菜单账户说明包含演示角色，
  实际菜单只显示本地账户。电源弹窗使用全屏遮罩，原型的 3/5px 背景模糊
  暂缺，因为当前 Acrylic 取样不包含丝带和 Dock，整屏模糊会盖掉它们。

### 2026-12-07 日历、商店首页与锁屏电源复验

- 日历对照 `prototype.html` 的 `.cal` 和 `shell-states.html` 的 `.cal-day.sel`。
  `scripts/test-calendar.sh` 在 1440×900 检查面板位置、日期网格、选中描边与外部点击关闭。
  参考图使用演示日程，实际事件列表由用户数据决定。
- 商店首页对照 `store.html` 和 `screens/store-{dark,light}.png`。1120×720 参考的
  应用列表与详情分栏采用 42% 的列表宽度（上下限 320/432），安装按钮高 32。
  实际首页使用 Flathub 推荐，应用顺序与图标取决于目录缓存和本机图标主题。
  已知偏差：客户端沿用旧版刷新、搜索控件的顺序，以及应用主题的列表底色和
  选中填充。参考保留了独立的选中描边。
- 锁屏电源对照 `prototype.html` 的 `.lock-power`、`.lock-power-confirm` 与
  `screens/lock-{restart,shutdown}-{dark,light}.png`。`scripts/test-lock.sh` 在
  1440×900 点击入口并验证确认状态。电源请求由活动登录会话交给 logind。

### 2026-12-07 新版商城

- 对照 `Aurora_Design/aurora-studio/store-v2.html` 和 `screens/store-v2/`。`.sidebar` 宽
  192，`.toolbar` 高 80，详情返回栏高 58。`.hero` 高 228，`.app-card` 高 72，
  `.list-row` 高 66，`.gallery` 限宽 724，两列 16∶9 预览，间距 12。窗口缩到
  800×600 时侧栏宽 154，内容边距 20。
- 探索使用实际目录排序与推荐，已安装页读取两个 Flatpak 安装范围。详情的截图来自
  目录或 Flathub AppStream，图片按比例适配。有截图时保留两张入口，可在查看器里浏览
  其余截图。没有可用图片时介绍直接接在标题区之后。
- 参考图中的应用截图是演示图。实际使用发布者图片，窗口标题栏和控件由合成器绘制。
  已安装详情保留当前账户应用的卸载操作，安装队列沿用 `store.html?queue=active|waiting`
  的交付。更新目标版本取目录或稳定分支 AppStream，元数据缺少该字段时显示本地版本。
  进度百分比来自 Flatpak 输出，缺少百分比时使用固定活动段。内容底色为不透明。
- `just store` 截取 1120×720 和 800×600 窗口，检查侧栏、分栏、卡片行高、截图
  有无、查看器翻页以及两个安装范围的精确更新参数。场景包含深浅主题、四强调色、
  减少动效与减少透明。

### 2026-12-07 安装进度与商店队列

- `installer.html` 的 `.install-progress` 与 `.install-track` 对应 1440×900 的
  `screens/installer-progress-{dark,light}.png`。`scripts/test-installer.sh` 检查 8 px
  轨道里 24% 宽的活动段在两张截图之间移动。阶段名称和磁盘计数由实际安装产生。
- `store.html?queue=active|waiting` 新增 1120×720 的深浅参考。任务行沿用 `.store-row`
  的 58 px，详情对照 `.store-queue-track`、`.store-queue-status` 与 `.store-cancel`。
  `scripts/test-store.sh` 检查两项运行、一项排队和两种取消。窗口装饰与颜色仍使用本机主题。

### 2026-12-07 应用联网权限

- 对照 `network-permission.html` 的 `.network-consent`、`.network-actions`
  与 `screens/network-permission-{dark,light}.png`。448×194 内容映射到系统
  34 px 标题栏下，三个 96×32 按钮间隔 8。使用标准窗口摆放、文字与按钮颜色。
- `scripts/test-network-consent.sh` 在 1440×900 检查卡片位置、按钮行和实际
  点击结果，并捕获两套主题、四个强调色及无动效、无透明状态。实际窗体在
  多窗口桌面随常规规则错开，标题栏图形由合成器提供。

### 窗口阴影与摄像头授权

- Wayland 窗口阴影对照 `prototype.html` 的 `.window` 和
  `screens/desktop-{dark,light}.png`。客户端绘制的外缘裁到窗口几何，
  与原生窗口共用合成器的阴影。沿用现有 22 px 渲染边距和模糊近似。
  `scripts/test-csd.sh` 在 1440×900 验证圆角与客户端外缘裁剪。
- 摄像头对照 `network-permission.html?permission=camera` 的
  `.network-consent` 与 `.network-actions`，见
  `screens/camera-permission-{dark,light}.png`。448×194 卡片右对齐两个
  96×32 按钮，间隔 8。场景测试涵盖点击、深浅、强调色和辅助功能设置。

## 0. 一页结论

1. **不引入 Web/Electron**。继续用 Smithay + 自绘 Canvas + `aurora-motion`
   弹簧，按设计稿重写绘制与布局；`prototype.html` 只作为行为/视觉参考。
2. **设计交付的技术判断基本正确**。`docs/developer-guide.md` 对现有代码的
   盘点与落点建议可以直接作为工程依据；本方案在它之上补充范围、资源、
   决策、验收与新增功能计划。
3. **当前 Shell 需要拆面**：现有 600×64 底部面板要拆成顶部 32px 丝带、
   左侧 62px Dock、全屏启动器、402px 智能中心、全屏控制条等独立
   layer-shell 表面；窗口装饰从 36/12/12 改为 34/34/10，并新增 WorkArea。
4. **工作量**：按 1 名主力工程师 + 设计验收，约 **25–30 周** 到“全系统
   UI 重制 + 新功能 + 1.0 候选”；其中“外壳视觉可见”约 4–5 周，
   “桌面完整（启动器/智能中心/概览/锁屏/设置）”约 11–12 周。两名工程师
   可并行压到 16–20 周。
5. **1:1 的前提是设计补齐 6 类资源**：字体基线、补尺寸图标、缺失页面/
   状态、动效视频、多屏/无障碍规范、应用内页设计。没有这些，只能做到
   “风格一致”，做不到“逐像素一致”。
6. **必须先确认的 5 件事**：范围是否含所有应用、锁屏是否做多用户、
   AI 后端形态、默认应用映射、设置/文件/编辑器/终端/商店缺失页面的
   设计交付方式。详见第 7 节。

---

## 1. 设计交付盘点

> **2026-12-04 更新：完整交付已到位，且不再复制进本仓库。**
>
> 交付物（746 个文件、63 MB）留在自己的仓库
> `github.com/whitecostume/Aurora_Design`。本仓库只保存**打包实际用到的
> 图片子集**：`resources/assets/` —— 104 张应用图标 PNG、464 张系统图标
> 深浅 PNG、4 张壁纸，共 572 个文件、18 MB。设计仓库里的 SVG 源文件不入库：
> 镜像里没有 SVG 解码器，多带一份只会成为误用的死代码。
> 这样发布构建只依赖本仓库，设计仓库的截图/录屏/参考页不进入镜像。
>
> 曾短暂试过把整个交付复制进 `design/aurora-studio/`，结果是坏的：仓库的
> `*.png` 忽略规则把全部位图和壁纸排除了，实际只提交了 118/746 个文件。
> 本机测试对着工作区全量副本通过，全新 clone 必然失败。
>
> 校验分两层（`scripts/test-design-assets.sh`）：`resources/assets/` 的
> 断言在任何 checkout 上都跑；设计仓库在场时额外做逐字节比对（572 个文件）
> 和它的四份 `manifest.sha256` 校验。设计仓库不在时第二层报告跳过，不伪装
> 成通过。

### 1.1 已交付且可直接使用（已核验）

| 资产 | 内容 | 工程可用性 |
|---|---|---|
| `docs/design-spec.md` | 布局、颜色、字体、组件、动效、键盘、验收 | 可直接作为视觉口径 |
| `docs/developer-guide.md` | 代码落点、IPC、WorkArea、状态机、分阶段 | 可直接作为技术依据 |
| `prototype.html` | 完整交互原型（单文件） | 行为参考；不能作为生产代码 |
| `motion.html` + `motion/*.mp4` | 9 个动效演示 + 8 段 60fps 录屏 | 参数与 `aurora-motion` 一致 |
| `icons/apps/*.svg` | 13 个应用图标，256 网格 / 512 画布 | 源文件；镜像只装 PNG |
| `icons/png/apps/*` | 13 × 8 = 104 张 PNG（16–512） | 已接入，Dock/标题栏尺寸齐 |
| `icons/system/*.svg` | 58 个系统图标，`currentColor` | 源文件；运行时用预渲染 PNG |
| `icons/png/system/{dark,light}/*` | 58 × 4 × 2 = 464 张 PNG | 已接入 `Aurora` 主题 `status/` |
| `wallpapers/` | 深/浅 SVG + 4K + 2560×1600 | 已接入；**有栅格化接缝，见 Q21** |
| `screens/*.png` + `settings/` + `states/` | 13 + 28 + 12 张基线截图 | golden 基线；字体已按 Inter/Noto/JBM 重出 |
| `README.md` | 资产规格、原型操作、限制 | 已读 |

### 1.2 设计明确未包含（本期需要补或确认）

- 安装器、首次启动、Store 详情页的视觉重做（规范原文：「沿用现有 token，
  下一轮统一」）。
- 设置页只给了 13 页参考，但这是**静态 HTML**：交互逻辑仍以现有
  `aurora-settings` 为准，视觉重排属于 P3。
- 多显示器只给了双屏稿，没有逐状态的交互稿。
- 高对比主题、大字号 125/150% 没有视觉稿（P6 再定）。
- 光标主题、UI 音效没有交付。
- 系统开机参考在设计仓库的 `boot.html` 和 `screens/boot.png`。Plymouth
  读取同尺寸品牌图和 Studio Dark 壁纸，显示原生启动进度。系统引导早于用户
  会话，统一使用深色和薄荷色，锁屏接管后应用用户设置。关机、重启沿用品牌和
  壁纸，只在开机时显示进度。固件画面以及主动打开的 GRUB 恢复菜单由引导环境
  绘制。已安装系统的静态 GRUB 配置取决于安装时生成的版本。QEMU 中固件交接、
  虚拟显卡重设显示模式仍会出现黑帧。

---

## 2. 当前代码基线与差距

### 2.1 规模与表面

| Crate | 行数（约） | 现在做什么 | 与设计的差距 |
|---|---:|---|---|
| `aurora-comp` | 11,257 | Smithay 合成器、SSD 标题栏、移动/缩放、吸附、最大化、全屏、概览、工作区、Super 快捷键、acrylic、shell socket | 无 WorkArea；标题栏 36/按钮 12/圆角 12；吸附阈值 12；最大化用整块 output；全屏不通知 shell；概览只有当前工作区；壁纸是程序化渐变 |
| `aurora-shell` | 3,274 | 600×64 底部面板、全屏 launcher/control centre、toast、OSD、IPC | 面板要拆成顶部丝带 + 左 Dock；启动器硬编码 4 入口；控制中心只有只读网络/蓝牙 + 外观开关 + 电源；无通知历史/DND/快捷设置 provider |
| `aurora-settings` | 4,105 | 独立 Smithay 窗口 + Canvas，固定 232px 侧栏，11 个 tab | 需 224 分组侧栏、搜索、滚动、壁纸页、外观页重排；800×600 会溢出 |
| `aurora-lock` | 763 | `ext-session-lock-v1` + PAM；时钟/密码/错误 | 缺壁纸、媒体、通知摘要、多用户、Caps Lock、解锁动画 |
| `aurora-files` | 2,798 | 文件管理器（已有侧栏/列表/操作） | 需按设计截图重排视觉/尺寸/图标 |
| `aurora-editor` | 1,247 | 原生编辑器 | 需标签栏/资源管理器/行号/状态栏视觉重制 |
| `aurora-term` | 1,080 | 原生终端 | 需 JetBrains Mono、配色、标题栏/选项卡视觉 |
| `aurora-store` | 1,347 | 商店（P4 已完成真实 Flathub） | 详情页/安装进度/错误态需按 Studio 重排 |
| `aurora-text` | 1,259 | FreeType 文本栈 | 需字体回退/字重/等宽/golden |
| `aurora-common` | — | Settings、IPC、power/trust | 无 Theme/Metrics/on-accent/DND/wallpaper；IPC 只有 3 个命令 |

镜像 `image/Containerfile` 已经安装 `rsms-inter-fonts`、`jetbrains-mono-fonts-all`、
`google-noto-sans-cjk-fonts`，字体基础具备；但设计截图的实际字体基线未确认。

### 2.2 关键尺寸/状态差距

| 项 | 现在 | 设计 |
|---|---|---|
| 顶部区域 | 无（底部 600×64 面板） | 顶部 32px 全宽丝带 |
| 应用入口 | 底部面板按钮 + 全屏 launcher | 左侧 62px Dock（left 14 / top 76） |
| 工作区 | 4 个，窗口贴整块 output | 4 个，窗口贴 WorkArea（左 88 / 上 32） |
| 窗口圆角 | 12 | 10（最大化/全屏 0） |
| 标题栏 | 36 | 34 |
| 控件 | 12×12 字形，3 个 | 34×34 点击区，4 个（全屏/最小化/最大化/关闭） |
| 吸附阈值 | 12 | 24 |
| 吸附预览 | 有渐变预览 | 强调色 14% 填充 + 1.5px 描边 |
| 全屏 | 铺满 output | 铺满 output + 隐藏丝带/Dock + 右上控制条 |
| 启动器 | 硬编码 4 入口 | 注册表唯一数据源、分类/最近/搜索/AI 兜底、6 列 12 项 |
| 控制中心 | 只读网络/蓝牙 + 外观开关 | 智能中心三 tab：AI/通知/快捷设置（6 磁贴 + 2 滑杆 + 媒体） |
| 概览 | 当前工作区 2/3 列 | 4 工作区列、560 高、跨列拖拽 |
| 设置 | 232 固定、无搜索/滚动 | 224 分组、搜索、滚动、壁纸页 |
| 锁屏 | 时钟/密码/错误 | 壁纸/媒体/通知/多用户/Caps/抖动/解锁动画 |
| 壁纸 | 程序化渐变 | Studio Dark/Light PNG，按主题切换 |
| 图标 | 字母色块 + 少量 PNG | 图标主题（13 应用 + 58 系统） |

### 2.3 功能缺口（当前完全没有或只有雏形）

- AI 助手（服务、协议、权限、审计、撤销、UI）——**完全没有**。
- 通知历史、未读 badge、勿扰、分组、全部清除——**没有**（只有 toast）。
- 快捷设置真实 provider（Wi-Fi 连接、蓝牙开关/配对、亮度、音量、媒体、
  投屏、节能）——**没有**（只有只读状态）。
- 全局搜索（应用 + 文件 + 设置 + 自然语言）与最近使用——**没有**。
- 日历（弹层 + 应用）——**没有**。
- 剪贴板历史（7 天、本机、可清空、AI 单独授权）——**没有**（只有
  xdg-desktop-portal 的按需剪贴板）。
- 概览跨工作区拖拽、Alt-Tab 缩略图、三指手势切换——**部分/没有**。
- 全屏控制条、shell 全屏通知、按输出隐藏——**没有**。
- 设置搜索/分组/滚动/壁纸页——**没有**。
- 锁屏媒体/通知/多用户/Caps/动画——**没有**。
- 图标主题、壁纸文件、Theme/on-accent——**没有**。
- 应用内视觉（Files/Editor/Terminal/Store）与设计截图——**未按 Studio 重制**。
- 多显示器每屏丝带/Dock、无障碍（焦点/大字号/对比度）——**没有/部分**。

---

## 3. “一模一样”的定义与验收方法

浏览器原型与原生 Canvas 不可能在所有像素上逐位相同（字体栅格化、
backdrop-filter 与 acrylic、抗锯齿都不同）。为了保证可验收，把“一模一样”
拆成 5 个可检查的层级，并在 P0 用 2–3 张基准图校准阈值：

| 层级 | 要求 | 验收方式 |
|---|---|---|
| A 资产 | 图标/壁纸/字体文件与设计交付一致（哈希或视觉一致） | 文件清单 + 哈希 |
| B 几何 | 1440×900 下位置/尺寸/圆角/描边误差 ≤ 1px；点击区 ≥ 设计值 | 设计稿标注 + 自动量测 |
| C 颜色 | 纯色填充 ΔE00 ≤ 2；alpha 误差 ≤ 1%；玻璃区域视觉一致 | 取色器 + 感知 diff |
| D 文字 | 字体族/字号/字重/行高/字距一致；文本块布局误差 ≤ 1px | 文本边界框 + 人工目检 |
| E 动效 | 弹簧参数一致；settle 时间误差 ≤ 5%；可打断且保留速度；减少动效只保留透明度 | 录屏逐帧 + `aurora-motion` 单测 |

验收流程：

1. 用 `aurora-comp --backend headless --screenshot`（或现有 capture 脚本）
   在 1440×900、100% 缩放下生成每个场景的 PNG。
2. 与 `screens/` 同名图做并排 + 叠加 diff（ImageMagick `compare` /
   SSIM），文本区域允许单独阈值；输出 diff 报告。
3. 设计方在真实窗口里做一次并排评审，逐场景签字；差异记入
   `out/ui-diff/`，修复后复测。
4. 动画用 60fps 录屏与 `motion.html` 对照；关键帧时间戳误差 ≤ 5%。
5. 减少动效、浅色、4 强调色、800×600、双屏分别跑一遍。

> 注：如果设计截图是用 Segoe UI / 微软雅黑渲染的，原生端无法合法复现
> （字体不可再分发），必须让设计改用 Inter / Noto Sans CJK SC 重新出基线图，
> 否则“一模一样”只能到 B/C/D 的布局与颜色层，字形会有可见差异。

---

## 4. 目标架构与技术方案

### 4.1 绘制栈与表面拆分

保持 Smithay + 自绘 Canvas。`aurora-shell` 从单面板拆为以下表面（均按
输出创建，按需显示）：

| 表面 | 类型/几何 | 负责 |
|---|---|---|
| 顶部丝带 | layer Top，全宽×32，exclusive 32 | 工作区 chip、当前应用、搜索/概览、时钟/日历、AI、托盘、通知、头像 |
| 左侧 Dock | layer Top/Overlay，62×自适应，left 14/top 76 | 启动器 orb、固定应用、运行点、设置/废纸篓/头像 |
| 启动器 | layer Overlay，全屏；内容 1040，顶部 86 | 搜索、分类、最近、6 列应用网格、AI 兜底 |
| 智能中心 | layer Overlay，402×全高，right 0 | AI / 通知 / 快捷设置三 tab |
| 全屏控制条 | layer Overlay，右上 12/10 | 应用名、Esc 退出、AI |
| Toast / OSD | layer Overlay，336 右下 / 200×44 底部居中 | 通知、音量/亮度 |
| 日历 / 剪贴板 | layer Overlay，324 / 460 宽 | 弹层 |
| 概览 | compositor 绘制 | 4 工作区列、窗口纹理、拖拽 |
| 锁屏 | 独立 `ext-session-lock` client | PAM、媒体、通知、多用户 |

`aurora-shell/src/main.rs` 建议拆模块：`topbar.rs`、`dock.rs`、`launcher.rs`、
`smart_centre.rs`、`notifications.rs`、`osd.rs`、`calendar.rs`、`popover.rs`。
拆面时保留现有 acrylic/输入焦点逻辑，避免一个全屏透明 surface 吞掉桌面输入。

### 4.2 Theme / Metrics 基座

在 `aurora-common` 新增 `theme.rs`：

```rust
pub struct Theme {
    pub dark: bool,
    pub ink: [u8; 4],
    pub surface: [u8; 4],
    pub surface_2: [u8; 4],
    pub titlebar: [u8; 4],
    pub sidebar: [u8; 4],
    pub text: [u8; 4],
    pub text_2: [u8; 4],
    pub text_3: [u8; 4],
    pub accent: [u8; 4],
    pub on_accent: [u8; 4],
    pub accent_soft: [u8; 4],
    pub hairline: [u8; 4],
    pub glass: [u8; 4],
    pub glass_strong: [u8; 4],
    pub danger: [u8; 4],
    pub warning: [u8; 4],
    pub info: [u8; 4],
    pub focus_ring: [u8; 4],
}

pub struct Metrics {
    pub topbar_h: i32,       // 32
    pub dock_w: i32,         // 62
    pub work_left: i32,      // 88
    pub window_radius: f32,  // 10
    pub titlebar_h: i32,     // 34
    pub control: i32,        // 34
    pub launcher_w: i32,     // 1040
    pub launcher_search_w: i32, // 580
    pub drawer_w: i32,       // 402
    pub list_row: i32,       // 44
}
```

- 所有组件只从 `Theme`/`Metrics` 取色与尺寸，禁止散落 `88/34/10`。
- `Settings` 增加 `wallpaper`（Auto/Studio Dark/Studio Light）、`dnd`；
  `accent` 的浅色表 `ACCENTS_LIGHT` 与 `on_accent()` 按规范实现。
- 默认强调色建议改为薄荷（index 2），但需要确认老用户迁移（见 Q8）。
- 浅色/深色、减少透明、减少动效都由同一 `Theme` 派生，避免四个 crate
  各有一份调色板。

### 4.3 WorkArea 与 IPC

这是 P1 的硬前提，必须先于丝带/Dock 实现：

- shell 通过 IPC 发布每输出的 `WorkArea { output, x, y, width, height }`；
  compositor 缓存并用于 maximize/snap/overview。
- 主屏有 Dock 时 `x=88`、`y=32`、`width=输出宽-88`、`height=输出高-32`；
  每屏均预留 Dock，副屏也以本地 `x=88` 开始（见 Q9）。
- 全屏是独立状态，**不修改** WorkArea，只是忽略它并铺满 output。
- shell 崩溃/退出时 compositor 恢复 `x=0,y=32` 左右的默认 WorkArea，
  避免窗口永久偏移。
- IPC 扩展（全部 `#[serde(default)]`，保持旧客户端可解析）：
  - `ShellCommand`: `ToggleOverview`、`SetFullscreen`、`SetMaximized`、
    `SnapWindow`、`MoveWindowToWorkspace`、`SetWorkspaceCount`、`FocusWindow`。
  - `ShellEvent`: `WorkArea`、`FullscreenChanged`、`WorkspaceChanged`、
    `OverviewChanged`、`NotificationHistory`、`AiPermissionRequest`。

### 4.4 窗口状态机

`Normal → Maximized → Fullscreen`，另有 `Snapped`、`Minimized`、`Closed`：

- 新增 `snapped: Option<SnapZone>`、`snap_restore`、
  `fullscreen_from_maximized`、`fullscreen_from_snapped`。
- 进入全屏保存当前状态；退出时恢复到 normal/max/snap，而不是一律 normal。
- 最大化几何：WorkArea 的 loc/size（SSD 扣边框/标题栏）；圆角 0；丝带/
  Dock 保留。
- 全屏：铺满当前输出，圆角 0，无标题栏/阴影/交互 resize；通知 shell。
- 吸附：24px 边缘阈值，使用 WorkArea；预览强调色 14% + 1.5px 描边；
  吸附后圆角 0。
- 关闭：淡出 + scale 0.96；最小化：向 Dock 方向缩放/淡出；Dock 运行点保留。
- 双击标题栏最大化/还原；最大化按钮同；F11/Super+F 全屏。

### 4.5 几何动画

现状只对位置做弹簧，尺寸立即下发给客户端，视觉上会跳变。采用开发者指南
推荐的方案 1：

- 客户端立即收到最终尺寸（不重复 configure）；
- compositor 保存上一帧窗口纹理，对**外框矩形**做弹簧插值，过渡期间把
  旧纹理按 old_size → new_size 缩放绘制；
- 圆角 10 → 0 同步过渡；阴影在最大化/全屏时淡出；
- 减少动效时 `snap_to` 直接跳终态；
- 只对 transform/opacity 做动画，避免每帧重排。

### 4.6 字体

- 镜像已有 Inter / JetBrains Mono / Noto Sans CJK SC；需要确认设计截图
  实际字体与字重（见 R1）。
- `aurora-text` 需要：字体回退顺序固定（Inter → Noto Sans CJK SC）、
  字重选择（Thin/Light/Regular/Medium/Semibold）、tabular numerals、
  CJK 全角标点、等宽字体；FreeType 的 hinting/抗锯齿设置要与设计基线
  校准。
- 锁屏 112px Thin/Light 时钟、设置 23px Semibold 标题、9px 标签、
  8.5px 等宽元信息要有 golden 测试。
- 不把字体文件放进仓库；用 Fedora 包或设计方提供的 OFL 字体包，
  在镜像里固定版本。

### 4.7 图标与壁纸

图标：

- 预渲染优先（不在运行时引入 `resvg`）：应用图标 16/24/32/48/64/128/
  256/512 PNG；系统图标 16/24/32/48 PNG，深色 `#EDF6F2`、浅色
  `#0B1A16` 两套。运行时按 (path,size,scale,theme) 缓存。
- 安装到 `/usr/share/icons/Aurora/`，写 `index.theme`；同时把应用图标
  链接到 `hicolor`，供 Flatpak/第三方读取。
- 13 个应用图标与 desktop id/Flatpak id 的映射由设计方给出（R2）；
  缺省仍保留字母色块兜底，但不再是默认视觉。
- 标题栏 16px、Dock 38px、启动器 56px、最近卡片 32px 都要有对应尺寸，
  避免从 256 缩小导致发虚。

壁纸：

- 安装到 `/usr/share/backgrounds/aurora/`；`aurora-comp` 的
  `ensure_wallpaper` 改为按 `(path,width,height,scale)` 加载/缓存 PNG，
  每输出 cover 裁切；加载失败回退现有 `wallpaper_pixels`。
- 深/浅主题各一张；是否“跟随主题”由 `Settings.wallpaper` 控制。
- 多输出共享缓存要有上限；4K 解码约 33MB/张，按输出尺寸缩放后缓存。
- 壁纸视差 `-30px` 与工作区切换同步。

### 4.8 多显示器

- 每输出一条丝带与一个 Dock，窗口可拖到另一输出（Q9，2026-12-08 已确认）。
- 全屏只作用于当前输出，其他输出丝带/Dock 保留。
- 概览覆盖当前输出；工作区在该输出内独立。
- shell 需要按输出维护 `Topbar/Dock/Launcher/SmartCentre` 状态，不能再用
  单例几何。

### 4.9 AI 服务（新增）

新增 `aurora-ai` 用户服务（不是 root），只接受类型化动作，绝不执行模型
生成的 shell 字符串：

```rust
pub enum AiAction {
    OpenApp { id: String },
    SearchFiles { query: String, roots: Vec<PathBuf> },
    MoveFiles { items: Vec<PathBuf>, destination: PathBuf },
    RenameFile { path: PathBuf, name: String },
    ToggleSetting { key: SettingKey, value: serde_json::Value },
    Screenshot { mode: ScreenshotMode, annotate: bool },
    Display { action: DisplayAction },
}

pub struct AiPlan {
    pub id: String,
    pub summary: String,
    pub actions: Vec<AiAction>,
    pub writes: Vec<PathBuf>,
    pub network: bool,
    pub undo: Option<String>,
}
```

- IPC：`$XDG_RUNTIME_DIR/aurora-ai.sock`，`SO_PEERCRED` 校验用户；只接受
  shell 的 `ai.*` 请求。
- 状态机：`Idle → Planning → AwaitingApproval → Executing → Done/Error/Cancelled`。
- 权限：执行前展示计划、范围、是否联网、撤销承诺；用户点“允许并执行”才
  拿 nonce；路径必须在 `AppSpace` 允许目录内；每次计划/执行写
  `aurora-appd` 审计链；失败也记。
- 模型输出是不可信输入：schema 校验、未知动作拒绝、限流、超时。
- 后端：先做本地确定性搜索/动作 + mock 计划；是否接本地模型/云端由 Q3
  决定。云端必须单独同意并显示“数据将离开设备”。
- UI：智能中心 AI tab（问候/输入/建议/最近完成/上下文/完整对话）、
  权限模态（520 宽）、执行进度、完成 toast、历史记录。

### 4.10 通知、快捷设置、日历、剪贴板

- 通知：扩展 `NotifyMessage` 的 `app_id/urgency/expire_ms/replaces_id/actions`；
  shell 维护最近 100 条历史（`$XDG_STATE_HOME/aurora/notifications.json`），
  DND 不弹 toast 但入历史，badge 为未读数；全屏/锁屏不弹 toast。
- 快捷设置：Wi-Fi（`aurora-net`）、蓝牙（`aurora-bt`）、勿扰（Settings）、
  深色（Settings）、投屏（portal/`aurora-screencast`）、节能（power-profiles
  或自定义）；亮度（backlight）、音量（PipeWire/wpctl）、媒体（MPRIS）。
  全部异步，draw 里不能阻塞 D-Bus；滑块拖动本地更新、release 提交、
  失败回滚 + toast。
- 日历：先做轻量 `aurora-calendar`（本地 `~/.local/share/aurora/calendar/*.ics`，
  只读，VEVENT），时钟弹层 324 宽；不做 CalDAV。
- 剪贴板：compositor 增加 `zwlr_data_control_v1`（若尚未 advertise），
  新增 `aurora-clipboard` 用户服务；首期只存文本，上限 50 条/7 天/256KB，
  权限 0600，可一键清空；AI 读取剪贴板必须单独许可；没有 data-control
  时只保留“shell 自身复制”的内存历史，不假装能读全局剪贴板。

### 4.11 设置与锁屏

设置：

- 侧栏 224，分组：个性化（外观/壁纸/锁屏）、系统（显示/声音/电源/更新）、
  连接（网络/蓝牙）、安全（权限/默认应用）、关于。
- 侧栏顶部搜索框 30px；可滚动；800×600 不溢出；无结果空态。
- 外观页：主题卡片（浅/深/跟随）、4 强调色、减少动效、减少透明；
  壁纸页：两张缩略图 + “跟随主题”；写入 `Settings`，mtime 热加载。
- 现有网络/蓝牙/声音/电源/更新/权限页面只换 token/布局，不重写业务。

锁屏：

- 壁纸与桌面一致；大时钟 112 Thin/Light；用户卡片 360 宽。
- 媒体（MPRIS）、通知摘要（最近 3 条）、Caps Lock 提示、错误抖动 350ms、
  解锁卡片上移 22px 淡出。
- 多用户：与既有“单用户锁屏”决策冲突（Q2）；1.0 建议单用户，保留布局，
  多用户 P7。
- 锁屏时所有快捷键继续被 compositor 拦截；媒体/通知不能成为逃逸入口。

### 4.12 性能与无障碍

- 只有弹簧未 settle 时才请求下一帧；空闲 0 帧重绘。
- 同一时刻最多一个全屏 backdrop-filter；抽屉/面板玻璃不嵌套两层。
- 60Hz 每帧 16.6ms；掉帧先降模糊/阴影，不降弹簧。
- 壁纸/图标/字体按 key 缓存，不在 draw 里重新加载。
- 焦点环 2px + 2px 偏移；最小点击区 32×32（图标按钮 34×34）；
  正文对比度 ≥ 4.5:1；减少动效只保留透明度；大字号 125/150% 需要
  按比例放大字号/行高/控件并重排，不能只缩放画布。
- AT-SPI 本期不承诺完整实现（自绘 Canvas 没有可访问树）；先保证键盘
  可达与可见焦点，AT-SPI 单独立项。

---

## 5. 分阶段开发计划

> 工期按 1 名主力工程师计，单位“周”；设计资源按第 6 节到位为前提。
> 每阶段结束跑 `just check` + 对应 `scripts/test-*.sh`，并更新
> `docs/status.md`、`docs/security-model.md`（涉及安全边界时）。

### P0 — 资产与主题基座（1.5 周）· **已完成 2026-12-04**

- ✅ `aurora-common::theme`：`Theme`、`Metrics`+`METRICS`、`ACCENTS`/
  `ACCENTS_LIGHT`、`on_accent`、`contrast_ratio`；玻璃/描边/状态色。
  `settings.rs` 的 `ACCENTS` 改为从 theme 再导出，旧调用点不变。
- ✅ Settings：新增 `wallpaper: Wallpaper{Auto,Dark,Light}` 与 `dnd`；
  默认 accent 改为薄荷（index 2），旧文件保留已选 index；旧文件迁移有测试。
- ✅ 字体：核查结论——镜像已有 Inter / Noto Sans CJK SC / JetBrains Mono
  （`fc-match` 三者命中），交付包里的 Inter/JetBrains 是 **WOFF2**，
  cosmic-text/fontdb 不解码，因此**不安装**交付字体，改为
  `install-assets.sh --only fonts` 校验字体家族存在，构建时若缺家族即失败。
- ✅ 打包图片入库：`resources/assets/`（572 个文件、18 MB）只含镜像用到的
  应用图标 PNG、系统图标 PNG 和 4 张壁纸；来源是设计仓库，设计仓库本身不进
  构建。SVG 源文件不入库：镜像里没有 SVG 解码器，`find_icon` 会先命中
  8 档 PNG，`scalable` 分支对该主题不可达。
- ✅ 图标主题：`scripts/install-assets.sh` 构建 `/usr/share/icons/Aurora`
  （8 档应用图标 + 6 个 legacy `Icon=` 别名 + 464 张系统图标到 `status/`
  + `index.theme`，不建 `scalable/`）；`find_icon` 优先搜 `Aurora`，
  PNG 先于 scalable，补了 512/24/16 档。
- ✅ 壁纸加载：`aurora-common/src/wallpaper.rs` —— 候选路径（用户目录 →
  `/usr/share/backgrounds/aurora`，4K 先于 2560）、cover 裁剪、失败回退
  程序化渐变；按 `WallpaperKey` 缓存，不逐帧解码。
- ✅ Settings 外观页：强调色与壁纸合并为一张卡（600px 窗口内完整可见）。
- ✅ 测试：`theme` 7 项（亮度边界、4 accent 对比度、正文 AA、玻璃不透明、
  度量自洽）、`settings` 4 项新增、`wallpaper` 7 项、`aurora-apps` 3 项
  图标查找、`scripts/test-design-assets.sh`（资产族/哈希/主题树/接缝）。
- ✅ 接入：Containerfile COPY + 安装 + 清理；`just design-assets`；
  CI "Design assets" 步骤；`test-image.sh` 覆盖两个安装器。

**验收**：workspace 319 单测通过、clippy `-D warnings` 干净、`test-shell`
/`test-settings`/`test-image`/`test-design-assets` 通过；壁纸 4K 显示
（`out/frame-wallpaper.png` 验证真实 PNG 解码）；无程序化 fallback 回归。

**遗留**：Q21 —— 壁纸 PNG 有一条横向栅格化接缝，需设计方重导出；
`test-design-assets.sh` 已按分级门禁监控（超阈值报警、恶化则失败）。

### P1 — Shell 骨架与窗口（3 周，关键路径）

- ✅ **面板拆面（2026-12-04）**：原 600×64 底部面板拆成两个常驻 layer
  surface —— 32px 顶部丝带（anchor top+left+right，exclusive zone 32）与
  62px 左侧 Dock（anchor top+left，margin top 76 / left 14）。几何放在
  `crates/aurora-shell/src/chrome.rs`（纯布局，13 项单测覆盖 chip 排布、
  右侧组右对齐、窄屏不越界、Dock 满配 505px 高度、图标居中、tooltip
  起止点）。Dock 的应用表 `chrome::PINNED_APPS` 是身份而非注册表查询，
  缺 Flatpak 时画首字母块而不是少一格。
- ✅ **输入区域**：Dock surface 是 62px pill + 右侧 160px 透明 tooltip 带
  （共 222px），会盖住工作区左上角。合成器 `layer_hit` 现在读
  `SurfaceAttributes::input_region`，shell 用 `Region` 把输入区限制在 pill
  内，因此 tooltip 带上的点击落到下面的窗口。这也是第一次让 layer 输入区
  真正生效（此前任何 layer 的空白处都会吞点击）。
- ✅ **图标尺寸选择**：新增 `aurora_apps::icon_for_size(name, dirs, target)`：
  取 ≥target 的最小档，没有则取最大档；`find_icon` 仍是"有没有"的查询。
  此前 Dock 用 512px 主图最近邻缩到 38px，细笔画被抹掉。
- ✅ 顶部丝带（32px）：工作区 chip（26×20，活动项 4px accent 圆点 + 1px
  内描边）、当前应用、搜索/概览、时钟（`12月4日 周五` / `15:08` 两行）、
  AI chip、Wi-Fi/音量/电池/铃（未读 badge）、头像。
- ✅ 左侧 Dock（62px）：启动器 orb（44，蓝紫薄荷 135° 渐变 + 星形）、
  分隔线、6 个固定应用（38，运行点 3.5px，聚焦全亮/后台半透明）、
  设置/废纸篓（34）/头像（26）；hover 上浮 2px + tooltip。
- ✅ **时钟已接线**：时钟打开日历弹层（见 P3 段的「日历弹层」）。
  AI chip 与铃分别要智能中心的 AI / 通知 tab，二者已是抽屉的一页；
  这条记录只在 P2 抽屉落地前成立，现已过时，保留作历史。
- 窗口装饰：34px 标题栏、34×34 四控件、10px 圆角、聚焦描边、阴影、
  应用图标 16px。
- 吸附：24px 阈值、WorkArea 矩形、7 区域、强调色预览；最大化/还原。
- ✅ **几何动画（2026-12-04）**：窗口新增 `size_w`/`size_h`/`chrome` 三个
  弹簧，和既有 `pos_x`/`pos_y` 组成同一条几何契约 —— 最大化、吸附、全屏
  都通过 `Window::set_geometry()` 设置目标，合成器把客户端最后一次纹理
  缩放进插值后的矩形，动画期间不重排客户端。`chrome` 从 1→0 时标题栏
  高度和描边一起收缩，全屏不是"一帧换装"。`reduce_motion` 走
  `set_geometry(.., snap=true)`。客户端提交的尺寸不再打断正在进行的动画
  （否则每次 commit 都会把过渡拉回旧尺寸）。
- ✅ **全屏状态机（2026-12-04）**：compositor 发 `FullscreenChanged`，
  shell 用 `chrome_fade` 弹簧把丝带/Dock 淡到 0 并弹出右上角 32px 控制
  capsule（应用图标 + 名称 + `Esc 退出` + AI）；退出时反向。输入区域在进入
  时立刻清空、退出时立刻恢复，不跟弹簧走 —— 点击落在哪一层必须由当时的
  顶层决定。**acrylic 是合成器单独画的四边形**，只淡 surface 会留下 Dock
  形状的模糊块，所以两份 acrylic 也随全屏开关。
  F11(xkb 95)/Escape(xkb 9) 只在**聚焦窗口就是全屏窗口**时被拦截，否则
  Esc 会到不了对话框和编辑器。修正了一个 off-by-eight：过滤器的 `code`
  是 xkb 键盘码（evdev+8），写 `code == 1` 永远匹配不到 Escape。
  capsule 建在 `Layer::Overlay`，点击 `Esc 退出` 走
  `ShellCommand::SetFullscreen{false}` 而不是本地清标志。
- ✅ **全屏元数据迟到**：客户端可以在首次 commit 之前就要求全屏，那时
  `app_id`/`title` 还是空的，capsule 会一直显示空名字。compositor 现在记住
  最后一次发布的全屏状态，元数据到达后重发一次；shell 收到同一窗口的第二个
  事件时原地刷新 capsule，不重建（重建会闪一下）。
- ✅ **多输出（2026-12-04）**：丝带改为**每输出一条**（`Ribbon` 结构各自
  持有 surface、pool、acrylic、命中区），Dock 只在主屏 —— 即 Q9 建议的
  1.0 策略。`output_index` 不再硬编码 0，改按 `OutputState::outputs()` 的
  位置；`WorkArea` 也变成每输出一份（副屏不扣 88px Dock 带，只扣 32px
  丝带），并按输出分别发布。修了两个真实缺陷：
  - `SetWorkArea` 的重排循环把**循环下标**和**输出下标**混用（前者遮蔽了
    后者），两块屏时一次发布会给错误的窗口重排；
  - 每次输出事件都会把所有 WorkArea 重发一遍，现在只发变化的。
- ✅ **全屏只影响本屏**：`chrome_fade` 与输入区域、acrylic 开关都按
  `FullscreenChanged` 的 output 索引判断，副屏丝带保持可见。
- **Q9 已按 1.0 落地**（每屏丝带、Dock 只在主屏）。若日后要每屏 Dock，
  把 `remember_output` 里的 `let dock = index == 0` 改成 `true` 即可，
  合成器侧不需要改动。

**验收**：窗口不盖丝带/Dock；最大化/吸附/全屏/还原状态正确；全屏隐藏并
恢复；桌面深/浅、最大化、全屏截图可对比；`test-fullscreen`、
`test-fullscreen-chrome`、`test-multi-output` 通过。

### P2 — 启动器、智能中心与通知（4 周）

- ✅ **启动器重做（2026-12-05）**：按设计 §7.4 重建。
  - 布局抽到 `chrome::launch_layout`（纯几何，8 项单测）：1040 内容列、
    86px 顶部、580×54 搜索、5 个 28px 分类 chip、4 张 56px 最近卡片、
    6 列网格、页脚。窗口小于设计尺寸时列宽收缩而不是裁切。
  - **应用来源只剩 `Registry`**：删掉了原来硬编码的 Terminal / Settings /
    Files / Test Client 四行，`LauncherAction` 只剩 `Desktop(index)` 加
    控制中心的动作。Test Client 作为开发二进制被过滤掉，不会出现在正式镜像
    的应用列表里。
  - 分类折叠在 `aurora_apps::launcher::category_of`：freedesktop 的
    `Office`/`Development` → 效率，`Graphics`/`AudioVideo`/`Game` → 创作，
    `Settings`/`System`/`Utility`/`Network` → 系统。
  - **最近使用**读 `~/.local/share/recently-used.xbel`（freedesktop 标准
    格式，GTK 应用和文件管理器本来就在写），解析器在
    `aurora_apps::launcher::parse_recent_xbel`，跳过不存在的文件和非
    `file://` URI，6 项单测覆盖百分比解码、XML 实体、坏条目。点击走
    `aurora-open` 按 MIME 找默认程序，启动器不猜。
  - **常用**按启动次数排序，计数存在 `Settings::launches`（`serde(default)`
    保证旧 settings 文件照常加载）。
  - 键盘：`←↑→↓` 按列移动（`chrome::grid_neighbour`，不环绕），
    `Home`/`End` 跳首尾，`Enter` 打开选中项，`Esc` 关闭。
  - 无匹配时画全宽渐变描边 AI 卡片「把「query」交给 Aurora AI」。
- ✅ **`Canvas::stroke_rounded_rect`（2026-12-05）**：原来只有直角的
  `stroke_rect`，16px 圆角的 tile 和 20px 的 Dock 用它会留下四角黑色楔形。
  新函数和 `fill_rounded_rect_with` 共用同一个 `rounded_coverage`，描边
  严格贴合填充边缘（2 项单测：四角必须是空的、环必须完全落在填充内）。
- ✅ **智能中心（2026-12-05）**：402px 右栏抽屉，全高、无圆角、左侧 1px
  描边，滑入 26px + 淡入（GENTRY 弹簧），左 veil 压暗整屏并吃掉点击。
  几何在 `chrome::drawer_layout`（7 项单测：402 宽、28px orb、三个等宽
  tab、pane 填满剩余高度、6 磁贴 3×2、`rows_that_fit` 只排整行、短屏不出
  负高度）。三个 tab：
  - **AI**：渐变描边卡片（问候 + 44px 输入 + 发送 + 3 个建议 chip + 权限
    说明）、最近 3 条 AI 记录、上下文卡。AI 后端未实现，卡片明说「本地 +
    云端 · 每次操作都会先确认」而不是假装能用。
  - **通知**：勿扰开关、今天/更早分组、行 52px、未读点、时间戳、
    全部标为已读、全部清除。tab 上带未读数。
  - **快捷设置**：6 磁贴（Wi-Fi/蓝牙/勿扰/深色/投屏/节能）、亮度/音量滑杆、
    连接状态、全部设置/锁定。Wi-Fi 和蓝牙读真实状态（`aurora-net` /
    `aurora-bt` status），勿扰/深色/节能是真实可切且写回 settings。
- ✅ **通知历史（2026-12-05）**：`aurora-common::notifications` ——
  `Notice`/`History`，上限 100 条，存
  `$XDG_STATE_HOME/aurora/notifications.json`（状态不是配置）。`today`/
  `earlier` 按 24 小时分组，`stamp` 今天给 `HH:MM`、更早给 `MM-DD`
  （自带 Hinnant 的 `civil_from_days`，不为此给 `aurora-common` 加日期
  依赖）。7 项单测。DND 只抑制 toast，历史照记 —— 开关的语义就是"别弹"，
  不是"别收"。Super+N 打开通知面板。
- ✅ **toast 栈（2026-12-05）**：336 宽、11 内边距、14 圆角、30px 渐变应用
  磁贴、10/8.5 两级文字、18px 关闭按钮、底部 2px 倒计时条；寿命 4.2s，
  最多 3 条（第 4 条立即挤掉最旧的），悬停暂停并从剩余时间续播，全屏和
  锁屏不弹（历史照记）。
  - **每张卡片一个 layer surface**：合成器的 acrylic 背景是每个 surface
    一个圆角区域（`set_region` 是 per-object 的），一个栈表面只能给一张卡
    做模糊，卡与卡之间的空隙会被一起模糊。
  - **栈位置是 layer margin**：`chrome::toast_stack` 纯几何给出每张卡的
    底部偏移（5 项单测：新卡贴角、越旧越高、空栈为空、单卡贴角、图标定
    下限）。入场动画挪的也是 margin（12px 上浮），不是画布内容 —— surface
    只比卡片高 6px，画布里挪会裁掉。
  - **悬停暂停用 `held` 记住剩余时间**：离开时从剩余量重新计时，否则
    悬停会白白延长卡片寿命。
  - **输入区域只含卡片**：6px 阴影环是透明的，留在输入区域里会吞掉下面
    窗口的点击 —— 和 Dock 提示条同一个缺陷。
  - 正文自动折行、两行封顶（`TextRenderer::wrap_lines`/`rasterize_wrapped`），
    卡片高度按折行数算，所以长正文不会被裁在半行上。
  - 场景测试 `scripts/test-toast-stack.sh` 五幕：单卡、四条（挤掉最旧一条）、
    悬停到 6.6s 仍在、全屏抑制、点 × 消失（命中区和画出来的 × 必须一致，
    阴影偏移多算或少算 6px 都会失败）。顺手修了三处已失效的断言：
    `test-notify.sh` 还在找右上角（设计把通知放在右下），`test-osd.sh` 还在
    数"强调蓝"像素（P0 之后强调色是薄荷绿），以及它第二幕检查的旧控制中心
    面板已被 Super+A → 快捷设置取代。
- ✅ **滑杆接真实音量/亮度（2026-12-05）**：快捷设置里的两条滑杆不再是
  静态 50%。
  - **音量**走 `aurora-audio`（新 crate）：读/写默认 sink 用 WirePlumber 的
    `wpctl`，不是链 `libpipewire`。链库要注册表往返 + 参数枚举 + 主循环，
    守护进程一挂就把调用方挂住；桌面只问"默认 sink 多少"，CLI 一行答完，
    镜像本来就装 WirePlumber。代价是每次查询一个进程，所以缓存 2s，拖拽
    按整百分点提交（一次拖拽几个进程，不是几百个）。
  - **亮度**读 `/sys/class/backlight/*/{brightness,max_brightness}`（世界可
    读），写在 `aurora-power brightness` 里走 logind
    `Session.SetBrightness`——sysfs 写入是 root-only，而本桌面从不直接以
    root 写 sysfs。会话路径按 PID 查（`GetSessionByPID`），不是硬编码，否
    则只在一个 boot 里正确。设备发现偏好 vendor 设备而非 `acpi_video*`
    （后者常是 0..10 的假刻度），零 `max_brightness` 的设备跳过。
  - **几何**在 `chrome::slider_track`/`slider_hit`/`slider_percent`/
    `slider_thumb_x`（6 项单测：行距、标签与读数留白、命中区比 4px 轨道
    高、两端映射到 0/100、拖动到拇指位置要原地不动、零宽轨道不除零）。
    画和命中用同一个函数，指针取到的值和画出来的值不可能不一致。
  - **拖拽**由 shell 自己跟踪（`SliderDrag`），起点是按下位置（点轨道中
    间就跳到那里，不等 motion），按整百分点提交，离开表面即结束。
  - **媒体键**：合成器把 XF86AudioRaiseVolume/Lower/Mute 和
    XF86MonBrightnessUp/Down 映射成 `ShellEvent::MediaKey`，shell 执行并弹
    OSD。拦截在合成器是有意的——焦点里的播放器不该和系统抢音量。
  - 场景测试 `scripts/test-quick-settings.sh` 三幕：真实电平（假 `wpctl`
    种子 40%、假 backlight 300/1200）、拖到 x=1206（≈92%，证明 motion 到
    了设备而不是只提交了按下的 46%）、媒体键到 OSD。测试写的时候抓到一个
    真 bug：滑杆的 pointer 分支放在"只处理 Press"的过滤器之后，motion 全
    被丢掉，拖拽只提交了按下那一下。
- ~~**未接线（P3 依赖）**：日历弹层仍是 P3。~~ **已完成**，见下。
- ✅ **日历弹层（2026-12-05，P3 遗留收尾）**：设计稿的 `.cal` 是 324 px
  的独立弹层，不是智能中心的一页（`position:absolute; top:38px;
  right:190px`）。实现：
  - 新增 `crates/aurora-shell/src/calendar.rs`：纯几何 + 月份网格。
    `month_grid` 生成「前置空白 + 月内日期 + 补齐整周」，`weekday` 用
    Hinnant 的 `days_from_civil` 反推（周一为 0，因为设计稿的星期行从
    「一」开始），闰年走格里高利规则。8 项单测：324×14 的面板尺寸与 326 px
    高度、每月 1 号落在自己的星期列、每个网格都是整周、2100 不是闰年、
    选中日与事件点来自数据而非装饰、跨年步进、面板挂在托盘下且不出屏、
    面板高度随事件数变化。
  - 新增 `CalendarEvent`（`aurora-common::settings`）：标题、`YYYY-MM-DD`
    日期、开始/结束 `HH:MM`。日期用字符串而不是 `SystemTime`，这样手写的
    设置文件可读，时区也不会把事件挪到另一天。畸形日期返回 `None` 而不是
    当成 1 月 1 日。2 项单测覆盖畸形日期与无结束时间的写法。
  - shell 侧：`Layer::Overlay` 的 324+2×12 px 表面，锚 TOP|RIGHT，输入区
    只覆盖面板本身（阴影环透明）。月份箭头切月、点日期选日、点外部关闭，
    mtime 变化时重新读事件。`AURORA_CALENDAR_OPEN=1` 是场景测试的钩子。
  - **建造中被截图抓到的三个真 bug**：
    1. 面板挂在时钟中心，把时钟整个盖住了；设计稿的截图里时钟必须是
       可读的。改为挂在托盘右缘。
    2. 无结束时间的事件把日期当结束时间显示（"18:00 · 2026-12-05"）。
    3. `CalendarEvent` 第一次被插进了 `Settings` 结构体中间——拼接锚点选错，
       serde 报了一串 "structs are not allowed in struct definitions"。
  - 场景测试 `scripts/test-calendar.sh` 三幕（设置文件里的两事件 / 空日历 /
    **只靠 `.ics` 文件**），已接 `just calendar`、`verify-all` 和 CI。
- ✅ **本地 ICS 读取（2026-12-05）**：计划 §4.10 定的是「轻量
  `aurora-calendar`，读 `~/.local/share/aurora/calendar/*.ics`，只读
  VEVENT，不做 CalDAV」。新增 `crates/aurora-ics`：
  - 解析折行（续行以空格或制表符开头）、`SUMMARY` 里的反斜杠转义
    （反斜杠、分号、逗号、换行），以及 `DATE` 与 `DATE-TIME`
    （含 `Z`，按本地时区换算并处理跨日）、单文件多事件、多文件合并排序。
  - **刻意不做**：`RRULE` 展开（周会会只出现在第一次，这是错答案而不是
    缺答案，计划里记了限制）、`TZID`（需要 tz 数据库和 DST 规则，按墙面
    时间读）、`VTODO`/`VALARM`。
  - 畸形事件跳过而不猜测：一个坏 `VEVENT` 不影响同文件里的其他事件；
    `2026-02-30` 会被 `NaiveDate` 拒绝，不会被摆到 3 月 2 日。
  - 12 项单测。其中折行那项的**测试本身**先写错过：Rust 的 `\` 续行会吃掉
    行首空白，所以 fixture 里根本没有折行，测试在未折行的字符串上通过、
    什么也没证明。改用 `concat!` 逐行拼接才真正覆盖。
  - shell 侧改为单一事件源 `calendar_events()`：`Settings::calendar` +
    `aurora_ics::load()` 合并后排序，月份事件点与当日列表都从它取，
    两者不可能再对同一天给出不同答案。
- ✅ **剪贴板历史（2026-12-05）**：计划 §4.10 的规格是「首期只存文本，上限
  50 条/7 天/256KB，权限 0600，可一键清空；没有 data-control 时只保留
  shell 自身复制的内存历史」。
  - `crates/aurora-clipboard`：历史存储与规则。`push` 的次序是有意的——
    空白与超 256 KiB 的内容不算历史；重复复制**最新一条**只刷新时间、
    不新增；重复复制**较旧的一条**把它移到队首（用户是特意回去取的，
    移到最前面才是有用的回应）；最后按 7 天与 50 条裁剪。
    `age_label` 按设计稿写「刚刚 / N 分钟前 / N 小时前 / N 天前」，`kind`
    从内容分类（链接/路径/命令/文本）供行首字形与第二行使用。
    文件在 `$XDG_STATE_HOME/aurora/clipboard.json`，**创建时就用 0600**
    （先创建后 chmod 会留下一个可被同机用户读到剪贴板的窗口），目录 0700；
    已被改成可读的文件在下次保存时收紧。12 项单测，含损坏文件按空历史处理。
  - `crates/aurora-shell/src/clipboard_watch.rs`：独立线程、独立 Wayland
    连接绑 `zwlr_data_control_v1`，把每次新的文本选区通过 calloop channel
    送回主循环。用独立线程是因为读选区是阻塞 roundtrip，放在主队列上会
    卡住 60 fps 的面板。只认 UTF-8 文本的几种 MIME；只有图片的选区跳过。
    管理器不可用（非受信构建）时线程立即结束并打一行日志——这就是计划里
    「不假装能读全局剪贴板」的那条路径。
  - 弹层：设计稿的 `.clip` 是 460 px 居中卡片，16 px 内边距、44 px 头部、
    52 px 行、底部隐私说明。`Super+V` 由合成器拦截并转成
    `ShellEvent::ToggleClipboard`（Evdev 47 = `v`）；Escape 关闭；点「清空」
    清空并落盘；点一行把它重新推到队首（协议没有「设置选区」这个请求，
    所以这里做的是**排序**而不是写入剪贴板——注释里写明了这一点，
    没有假装是粘贴）。
  - `clip_echo` 是必要的：弹层自己写回的选择会经 data-control 回来，
    不识别的话列表会在指针底下重排。
  - 场景测试 `scripts/test-clipboard.sh` 两幕（四条不同种类 / 空历史），
    已接 `just clipboard`、`verify-all` 和 CI。`test-capability-gate.sh`
    回归通过——data-control 仍然只给受信组件。
- 通知：历史 100 条、未读 badge、DND、分组、单条关闭、全部清除、
  toast 336 宽/4.2s/最多 3 条/悬停暂停。
- 快捷设置：6 磁贴 + 亮度/音量滑杆（真实设备）+ 媒体卡 + 连接状态 +
  全部设置/锁定。
- OSD：44 高、底部居中、1.2s；音量/亮度/静音。
- ~~日历弹层：324 宽、月视图、今天强调、2 条事件、打开日历。~~ **已完成**。
- 测试：启动器去重/搜索/键盘、通知 cap/DND、快捷设置真实电平/拖拽/媒体键。

**验收**：启动器无重复；键盘可完成搜索/启动；DND/历史/badge 正确；
快捷设置 provider 真实可用；截图 `launcher`、`smart-centre`、`quick-settings`、
`calendar` 对齐。

### P3 — 概览、设置、锁屏（3 周）

- ✅ **概览（2026-12-05）**：设计稿的四工作区列。原来的概览是"当前工作区
  的窗口排成网格"，现在按 `.ov` 重做：
  - 几何全部在 `aurora-comp::overview`（纯模块，9 项单测）：100px 左边距
    让开 Dock、右边 24、列间 12、列高 560（屏不够高时收缩）、标题行和
    页脚行、列内 11 padding、189px 缩略图 + 18px 标签（重叠 4px）。
  - 每列一个工作区，列头显示 `01 当前` / `02 2 个窗口` / `03 空`；活动列
    强调色底，空列画虚线投放框。
  - 点击列切换并关闭；点击缩略图聚焦（必要时先切工作区）；拖动缩略图到
    别的列即改工作区，拖动时被拖的那张画成 40% 幽灵、目标列高亮。
  - 缩略图在别的列也要画内容：`collect_window_elements_with` 在概览时连
    不可见窗口一起收集，否则被拖走的窗口只剩一个空卡片加标题——这是写
    拖拽测试时截图暴露出来的。
  - 圆角仍是方的：概览用 `draw_solid`，没有圆角着色器，所以设计稿的
    15/9px 圆角要等概览改走窗口那套圆角 shader；常数没有留成"待用"，
    免得看起来像已经做了。
  - 场景测试 `scripts/test-overview.sh` 两幕：四列/两张缩略图，以及真实
    指针拖拽（从合成器日志断言 `to=2`，从截图断言第三列从空变有内容）。
- ✅ **全屏控制条（2026-12-05）**：按设计稿 `.app-fs-chip` 重做。原来是一个
  常驻的 268px 胶囊，现在：
  - 几何在 `chrome::fullscreen_chip_layout`（4 项单测）：32 高、9px 圆角、
    距顶 10/距右 12、18px 应用磁贴 + 名称 + 淡色「全屏」+ `Esc 退出全屏`
    按钮 + 1px 分隔 + AI。宽度是各段之和（299），定宽——胶囊浮在用户正在
    看的应用上，宽度随标题变化会让退出按钮在指针下移动。
  - **召唤**：设计说「指针移到屏幕上缘」。但隐藏时胶囊的输入区域为空（那正
    是它不挡应用点击的原因），所以它自己收不到靠近事件。合成器看得到指针，
    因此由它发 `ShellEvent::FullscreenEdge { top }`，按带跨越边沿触发（一次
    进入一次离开，而不是每像素一次）。两条进程共用
    `aurora_common::theme::pointer_at_top_edge`，召唤带不会两边漂移。
  - **3 秒隐藏**：指针静止 3 秒后淡出（不是在离开召唤带时——否则从边缘移
    到胶囊按钮的路上就消失了）。隐藏时输入区域清空，淡出期间也立即变成
    点击穿透，最后 200ms 不该吞点击。
  - 场景测试第四幕：5 秒后截图，胶囊必须不见，且 shell 日志有
    `fullscreen chip hidden`。前 150 帧那幕用 `AURORA_CHIP_HOLD` 钉住，
    因为 3 秒会在截图前到期。
  - 写测试时踩到两个 bash 坑：`VAR=1 func` 不会把变量导出进函数体（只有
    外部命令才继承），以及 shell 的日志跟合成器的日志是两份文件——把
    「胶囊隐藏了」的断言读到合成器日志上会永远失败。
- ✅ **设置重写（2026-12-05）**：按设计稿的 12 页导航 + 1120×720 参考页。
  关键决定是**不重排、只缩放**——设计规范的原话是
  「视口小于参考尺寸时整页等比缩放、不出现横向滚动
  （`zoom = min(1, vw/W, vh/H)`）」，所以每一页都在 1120×720 上排版，
  渲染时整页缩进窗口。这让"设置页永不溢出"成为构造性质，而不是靠逐页
  逐尺寸检查——旧代码按窗口高度排版，外观页在 600 高时第 3 张卡片就在窗口
  外面。
  - 几何在 `aurora-settings::layout`（11 项单测）：240px 导航、搜索框、
    5 个分组、30px 行、28px 内容内边距、缩放、居中、指针反算、12 页不重复
    且每组非空；导航内容高 532px 被钉死，以后加页把导航挤出窗口会在这里
    失败。
  - 导航：搜索框（`/` 聚焦，输入即过滤，Enter 打开第一个匹配）、五个分组
    （个性化/系统/连接/安全/关于）、12 页（新增**壁纸**页：两张 150px
    预览 + 跟随主题开关）。搜索匹配中文名、英文名和关键词（"wifi" 也能
    找到网络页）。
  - 新 `Canvas::blend_canvas_scaled`（2 项单测）：缩小用盒式滤波而非最近
    邻——0.71× 时 10px 标签会被最近邻吃掉笔画，和当年启动器图标那个缺陷
    同源。1.0 时精确走原 `blend_canvas`。
  - 一次性修掉三处**已失效**的设置测试断言：`test-settings-policy.sh` 的
    固定点击点、`test-settings-display.sh` 的"强调蓝"计数和裁剪框、
    `test-settings-bluetooth.sh` 的"强调蓝"计数和两处坐标。`test-settings.sh`
    加了页面结构断言（ink 与文字像素）。
  - 顺带修了一个真 bug：缩放的 blit 一开始按 RGBA 字节序写 wl_shm，
    `Argb8888` 在小端是 B,G,R,A——截图里强调色球红蓝互换了。
- 工作区切换：GENTLE + 壁纸 −30px 视差；三指手势保留。
- ✅ **锁屏重做（2026-12-05）**：按设计稿 `.lock` 重画。
  - 几何在 `aurora-lock::layout`（9 项单测）：360 宽卡片、54 头像、38 密码框、
    112px 时钟、22/24 的顶部标记、280×54 媒体卡、右下用户圆点；短屏
    （480 高）下卡片不会溢出，时钟也不会压到卡片。
  - 视觉：锁屏复用桌面的 Studio PNG 与壁纸选项。按原型 `.lock-wp` 居中铺满，
    放大至 104% 并模糊 1px，再叠加 `.lock-veil` 的深色 22%→58% 或浅色
    26%→62% 遮罩。每个输出配好尺寸后缓存背景。缺少可读取的 PNG 时沿用主题渐变。
    `test-lock.sh` 在 1440×900 对照实际 PNG 和遮罩像素，覆盖明暗、显式壁纸选择、
    四强调色、减少动效与减少透明。锁屏前景显示顶部渐变方块、
    加宽字距的 `AURORA STUDIO`、彩色时钟和日期、玻璃卡片、渐变头像、
    「输入密码」占位、媒体卡与通知摘要、用户圆点。
  - **错误态**：密码错误时卡片按设计稿的 `-5/+5/-3/+3` 抖 350ms，边框
    变红并一直保持到下一次按键（抖动是"错了"的信号，红边是"还是错的"
    状态），错误行显示「密码不正确」。抖动期间主循环切到 16ms 帧，
    结束后回到 250ms 空闲。
  - **Caps Lock**：从 `update_modifiers` 读 `caps_lock`，按下即更新，
    卡片里显示琥珀色「大写锁定已开启」——错密码里最常见的一种自找的。
  - **空密码不进 PAM**：`submission_is_empty` 在 UI 层拒绝，因为空密码对
    某些账户是合法提示。
  - 多用户：用户圆点的数量来自 `/etc/passwd` 里 uid ≥ 1000 且有正常 shell
    的账户（上限 5）。切换用户还没实现，所以不画三个假圆点——设计稿的
    三个圆点是原型。
  - 测试：`test-lock.sh` 加第三幕（错误密码：会话保持锁定、卡片边框变红、
    对照帧没有红），`_lock-card.png` 的截图核对过。
- ✅ **解锁动画（2026-12-05）**：设计稿的 420ms 退场——卡片上移 22px 并
  淡出，锁对象在动画结束后才释放。缓动是 ease-out cubic（近似设计稿的
  `cubic-bezier(.16,1,.3,1)`），2 项单测覆盖端点、单调性和"半程已走完
  大部分位移"。动画期间整块锁屏一起淡出，所以桌面像是从卡片后面透出来，
  而不是卡片滑过不透明背景。
  - **一个诚实的限制**：软件渲染器（llvmpipe）下 420ms 只够画几帧，
    实测记录到的时长是 144ms——循环在下一帧 deadline 检查时就已超过
    420ms。所以测试断言的是"动画跑过"（时长 > 0），不是"跑满 420ms"；
    `unlock_progress` 的数学由单测钉死。
- ✅ **设置页卡片系统 + 锁屏页（2026-12-05，P4 起点）**：`layout` 新增
  `card`/`row`/`card_height`（5 项单测：卡片在标题下方堆叠、行不重叠且
  给右侧控件留位、控件贴卡片内边、卡片高度与行数一致、三张三行卡片装得进
  参考页）。这套几何是后续 10 页共用的基础——原来每页都把 y 坐标写死。
  新增**锁屏**页（设计稿有、代码没有）：三个开关（媒体控制、通知摘要、
  多用户）写 `Settings::lock`，以及一行「无操作后锁定」链接到电源页
  （同一个计时器不放两处控件）。
  - `Settings::lock`（`LockSettings`，三个 bool 默认全开）是**真的接通**的：
  锁屏客户端启动时读设置文件，关掉媒体卡后左下角就没有卡片了。场景测试
  第四幕用独立 `XDG_CONFIG_HOME` 关掉三项，断言两个角空了而时钟还在。
- ✅ **设置页全部 13 页统一到设计卡片系统（2026-12-05，P4 收尾）**：新增
  `widgets` 模块，把设计稿 CSS 里的 `.card`/`.row`/`.sw`/`.badge`/
  `.button`/`.select`/`.seg`/`.slider`/`.empty`/`.note` 各实现一次，页面
  只写"有哪些行"，不再写 y 坐标。外观/壁纸/锁屏/显示/指针/电源/更新/
  网络/蓝牙/声音/权限/默认应用/关于 13 页全部重排，界面文案一并对齐设计稿
  的中文（`aurora-apps` 的 14 个文件类型名也译了，测试同步）。
  - **页标题块修正**：设计稿 `h1` 是 23px/34px 行盒 + 4px 间距 + 10px/15px
    副标题，共 69px；旧代码按字号相加（23+4+10）少了 16px，第一张卡片比
    设计稿低一行。`HEAD_H1_LINE`/`HEAD_SUB_LINE`/`HEAD_GAP` 现将这三个数
    分开命名，并有单测钉住"第一张卡片落在 93px、三行卡片高 198px"——这两个
    数字是从 `permissions-dark.png` 量出来的。
  - **两个真缺陷**：
    1. 侧栏常量是 232，而导航行按 `layout::NAV_W`（240）排——分隔线穿过了
       导航行的最后一列。现在 `SIDEBAR = layout::NAV_W`，一处定义。
    2. `TextRenderer::rasterize` 返回的位图宽度**等于传入的 max_width**，
       不是文本宽度。所有"按 `bitmap.width` 右对齐"的徽标/标题注记因此整块
       左移了一个栏宽。新增 `TextRenderer::measure`（真正的 shaping 宽度，
       1 项单测），`widgets` 里的右对齐与居中全部改用它。
  - **About 页读真实机器**：新增 `machine` 模块从 `/proc` 读内核、CPU 型号
    （去掉频率后缀、数线程）、内存（按量级取整）、图形驱动名；读不到就显示
    「不可用」。5 项单测覆盖真实 `/proc` 格式。设计稿里的 "AMD Ryzen 7"
    是示例硬件，照抄会变成一句谎。
  - **诚实的未接线项**（页面上直接说明，不假装可点）：
    - 电源模式三张卡只是预览：镜像里没有 power-profiles-daemon，没有后端可切。
    - 指针页的自然滚动/轻点即点击是「已启用」徽标而非开关：libinput 侧没接线。
    - 声音页的音量滑条是读数：实时音量归 Shell 的快捷面板。
    - 更新通道是只读分段控件：通道烧在镜像里，改它要 `aurora-updated` 写系统态。
    - 关于页的两个按钮是禁用态：许可查看器和隐私子页都还没做。
  - **场景测试修复**（5 个测试的裁剪/点击坐标是 P4 前的，改版后全部落在
    壁纸或空行上）：`test-settings-display.sh` 的"排列图"断言改成"显示器
    预览面板"（按与窗口色的距离计数，不绑定 accent）；`test-settings-network.sh`
    与 `test-settings-bluetooth.sh` 的裁剪从 x=40 的壁纸移到 x=300 的卡片；
    `test-settings-policy.sh` 的点击从 843,331 改为 851,403；`test-defaults.sh`
    的"展开行是否有变化"从数一小块墨迹改成比较整张卡片（候选行替换的是
    一整行，墨迹量相近，旧断言在改版前也只是勉强通过）。
  - **一个早已失效的断言**：`test-settings-live.sh` 一直在 grep `#22C58A`，
    那是 P0 之前的旧绿色，P0 把 accent 2 换成 mint 后这个断言永远匹配 0 像素。
    现改为读 mint 的实际值（浅色 `#0E9B6C`，实测 1600 px）。
  - 测试：469 项单测（+9）、clippy `-D warnings`、fmt；场景
    settings / settings-system / settings-display / settings-network /
    settings-bluetooth / settings-updates / settings-permissions /
    settings-policy / settings-live / defaults 全通过。
- ✅ **MPRIS 媒体卡（2026-12-06）**：新增 `aurora-mpris`（zbus 5
  blocking），枚举 `org.mpris.MediaPlayer2.*`，按 Playing > Paused >
  Stopped 选择，解析 metadata/`mpris:artUrl`/`Can*`，支持
  play/pause/next/previous。shell 后台线程 1s 轮询并在轮询线程解码
  34px 的 `file://` 封面；快捷设置按 `.media-card`（54px、34×34、23/25px
  控制）和 `.media-empty`（52px 虚线、26×26 system 音符、无控制）绘制。
  锁屏 `.lock-media` 为 280×54、32×32 渐变、1px 边框、11/9px 控制图标，
  支持指针操作。`just mpris` 用私有 bus 上的 mock 播放器覆盖
  空态/播放/暂停/切歌/无封面/锁屏。已知偏差：空态正文九语言 key 缺失
  （暂用无播放器行）；禁用态、锁屏空态、hover/pressed 设计未定义；
  长标题截断两套规范冲突；锁屏 blur 未实现；目前只有深色基线。
- ✅ **工作区切换视差（2026-12-05）**：设计稿的"整屏 −1440px + 壁纸
  −30px"。`workspace_parallax` 是纯函数（3 项单测：0/半程/全程的映射、
  弹簧过冲被夹住、无方向时不动），两条渲染路径都用它；切换时记录这个值
  供场景测试断言。壁纸纹理是输出尺寸，滑动后前缘会露一条，露的是主题背景
  （帧先清成背景色），不是黑边。
- 测试：概览 4 列/拖拽、设置缩放/12 页、锁屏错误态与解锁动画、工作区视差。

**验收**：概览可拖拽分配；全屏控制条可退出；设置不溢出；锁屏 PAM 错误/
Caps/解锁动画正确；截图 `overview`、`fullscreen`、`lock`、`settings-light`
对齐。

### P4 — 应用视觉重制（4–6 周，依赖设计交付）

- ✅ **四个应用接上共享主题（2026-12-05）**：Files、Editor、Store 三个应用
  从来不读 `Settings`——它们各自硬编码了一套 `#0F1116` 调色板，而系统其它
  部分是 `#0C1216`。这意味着**浅色主题下它们会是一个黑窗口**，正好是 P4
  验收里「深/浅主题下无未适配白块」要拦的问题。现在三个应用都：
  - 在 `App` 上持有 `Theme`，主循环按 mtime 轮询设置文件（和合成器、
    Shell、设置窗口同一套做法），改主题后开着的窗口自己重绘；
  - 颜色全部来自 token：`surface`/`surface_2`/`text`/`text_2`/`text_3`/
    `accent`/`on_accent`/`danger`/`warning`/`hairline`/`accent_soft`；
  - `Theme::card()` / `Theme::card_hover()` 是新增的复合色（5 % / 8 % 的
    文字色叠在 `surface` 上），替代三个应用各自的卡片灰。设置窗口的
    `widgets::card_colour` 现在只是这两个函数的 wrapper。
  - Terminal 的背景从自选的 `#0F1116` 改成 `surface_2`，与设计稿
    `.term` 的层次一致；Editor 的 toolbar/gutter 取 `titlebar`/`surface_2`。
- ✅ **Files 按设计稿重排**：侧栏 216 → 178 px（`--files-side`），三组
  带标题的收藏/位置/其他，底部显示当前路径；工具栏 92 → 40 px，面包屑
  从 chip 改成设计稿的文字行，加了前进/后退箭头、分段视图切换和强调色
  「新建」；列表行 34 → 37 px，四列表头可排序，类型列显示类型；网格模式
  不画表头，文件夹用几何图形（带标签页的圆角块）而不是字符——Inter 没有
  `▰` 这个字形，第一版每个文件夹都显示成一个点。
  - 状态栏按设计稿拼成「N 个项目 · 已选择 M 项 · X 可用」。可用空间来自
    `statvfs`（新增 `libc` 依赖），不是常量。列表刷新时不再写一份状态串：
    旧代码存了 "6 items"，与状态栏新文案叠在一起画了两遍。
  - 侧栏的下载/图片/文稿读 `user-dirs.dirs`（本地化系统里是 `~/Téléchargements`），
    缺失时回退到英文名。
  - 「最近」行不可点：本仓库的文件管理器没有最近文件索引，画成禁用而不是
    打开一个任意目录。
- ✅ **Editor 按设计稿重排**：窗口内工具栏改成设计稿的标签条（文档名 +
  已保存/未保存 + 强调色下划线），不再重复窗口标题；状态栏中文化
  （第 N 行，第 M 列 · N 行 · 已保存）。查找条的无匹配文案也译了。
- ✅ **Terminal**：底色与文字接 token，ANSI 调色板保持不变（它本来就
  同时适配深浅两种背景）。
- **Store**：P4 这一轮只把底色、卡片、强调色接 token；完整重排见 P6
  「Store 主窗口重排（P6 D）」——设计交付没有整窗稿，按用户授权推导并记录
  偏差。它的截图在无 catalogue 的环境里不映射窗口是既有行为
  （`maintain()` 后台跑），不是本次改动引入的。
- ~~Settings 其余 10 页：按设计方补稿重排；未补稿前只做 token 替换。~~
  **已完成**：13 页全部走 `layout::card`/`row` + `widgets`，见上方 P3/P4 段。
- 安装器/首次启动：按 Q17 决定是否本期重做；否则 token 对齐。
- 应用图标映射/默认应用/Open With 对话框统一视觉。

**验收**：每个应用在深/浅主题下无未适配白块；Files/Editor/Terminal/Store
截图与设计一致；800×600/窄栏不折行；`test-files*`、`test-editor`、
`test-store` 通过。

**本轮状态**：`test-files`、`test-files-ops`、`test-editor`、`test-store`、
`test-term-input` 全通过；`test-editor` 的工具栏墨迹阈值从 300 降到 150，
因为工具栏从两行（标题+快捷键）变成一行标签条，实测 260 px。

- ✅ **Editor 资源管理器侧栏（2026-12-05）**：设计稿的 `.ed-rail` 是 178 px
  （不是早先估的 224——那是原型全屏态 `.fs` 的宽度），旧编辑器完全没有
  侧栏。现在：
  - 侧栏从工具栏下沿到窗口底部（状态栏在右侧 pane 内），顶部一行
    「资源管理器」加当前目录名，标题 uppercase；
  - 两级树：当前目录的子目录与文件，目录在前、忽略大小写排序；点目录
    展开其子项（缩进一级），点文件打开并把它所在目录设为新的根；
  - 当前文档在树里用 `accent-soft` 高亮，与设计稿的 `.ed-item.on` 一致；
  - 点文件失败会写状态栏（`无法打开 xxx`），不会静默；
  - 隐藏点文件：设计稿的侧栏是精选的项目树，不是原始目录列表。
  - 行高用 30 而非设计稿的 27：27 px 会切掉带 `g` 的名字的下缘。
  - **编辑器内部坐标全右移 RAIL**：行号槽、代码区、光标、状态栏、以及
    点击映射（`text_left` 加了 `RAIL`）——否则点第 10 列会落到第 2 列。
  - 标签条横跨整个窗口，位于 `.ed-main` 上方；活动标签带面板底色、
    图标和关闭 ×。状态栏在 `.ed-pane` 内，左内边距 13 px（RAIL+13），
    左侧 Text/UTF-8/LF，右侧文件名；错误用 danger 色。
  - 5 项单测：目录在前/文件在后、展开插入子项且深度为 1、根不存在时
    返回空而不是崩、点文件不进树、命中矩形是半开区间（相邻行不能都
    声明同一个点击）。
- ~~**待办**：Store 的详情页布局还没有按设计稿逐像素核对。~~ **P6 D 已做**：
  `states/` 只给 330 px 缩略框，整窗布局由用户授权按交付语言推导；详见
  P6「Store 主窗口重排」，偏差（无权限行、字母块图标、无整窗稿）已记录。

### P5 — 新功能（5–7 周）

- 🚧 **`aurora-ai` 服务（2026-12-05，协议/规划器先落地）**：智能中心 AI
  tab、权限模态和执行进度还没接；这一轮把设计要求的「先计划、再允许、
  每一步审计」变成了真实进程边界。
  - `crates/aurora-ai`：`AiAction`/`AiPlan`/`AiRequest`/`AiResponse` 全部
    serde 标签化；本地规划器只接受「打开应用 / 搜索文件 / 切换显示设置」，
    其它任务明确返回「还没有接入」而不是猜一个计划。
  - `$XDG_RUNTIME_DIR/aurora-ai.sock`：0600，`SO_PEERCRED` 校验 uid，
    非本用户直接断开且不回错误（不泄露计划内容）；行协议上限 64 KiB。
  - 审批：`Plan` 返回 `nonce`，`Execute` 必须带同一 `nonce`，状态机
    `AwaitingApproval → Executing → Done/Cancelled`，nonce 只能消费一次，
    计划 5 分钟过期；`Cancel` 之后不能执行。
  - 执行器：`OpenApp` 走 appd 启动并记一次常用计数；`SearchFiles` 用
    `aurora-search` 的 `FileIndex` 只读统计；`ToggleSetting` 写共享
    `settings.json`。`MoveFiles`/`RenameFile`/`Screenshot`/`Display`
    明确报「本地执行器未接入」，规划器也不会生成它们。
  - 审计：计划、执行开始、执行结果各写一条 `event:"ai"` 到 appd 的
    hash chain（`~/.local/state/aurora/audit/apps.log`）；审计写失败时
    计划不返回、执行不开始。撤销值（旧设置）随 `Done.undo` 返回。
  - 历史：`$XDG_STATE_HOME/aurora/ai-history.json`，0600、最多 50 条；
    `resources/systemd/user/aurora-ai.service` 与镜像安装清单已接。
  - 测试：`aurora-ai` 16 项（规划器、nonce/TTL、取消、审计链、历史上限/
    权限、`..` 越界）；`scripts/test-ai-protocol.sh` 真 socket 跑通
    「浅色计划 → 错误 nonce 拒绝 → 正确 nonce 写设置 → 重放拒绝 → 搜索 →
    取消 → 不存在的任务被拒」。
  - ✅ **AI tab 与 520 px 权限模态（2026-12-05）**：Shell 连上
    `aurora-ai.sock`（嵌套会话里找不到服务时启动 sibling 二进制），读线程
    通过 calloop 送回事件。AI tab 按 `prototype.html` 的 `.ai-*`：28 px
    orb、`你好，aurora` 10.5/650、44 px 输入、26 px 渐变发送、三个 22 px
    建议 chip、151 px 渐变描边卡、`Started/Progress` 进度条、真实服务历史
    （最多 3 条，页脚展开到 8 条）、当前聚焦窗口的上下文卡。权限模态按
    `screens/ai-permission.png`：520 px、18 px 内边距、20 px 圆角、32 px
    orb、10.5 px 原样 query、34 px 步骤行、shield 说明、30 px
    「取消 / 允许并执行」；Esc/关闭取消，Return/允许发 nonce。完成后
    关闭模态、写历史并弹 toast。`scripts/test-ai-ui.sh` 在 1440×900
    渲染三幕并断言设置文件与历史真的写入。
  - **仍待做**：三个设计建议里只有「切换设置/搜索/打开应用」由本地规划器
    支持，另外两个会明确返回「未接入」；完整对话视图、剪贴板读取许可
    和文件移动/重命名/截屏/显示执行器还没有接。
- ✅ `aurora-calendar` 应用已落地，见顶部独立日历记录。
- `aurora-clipboard` 已落地（历史存储 + data-control 监听 + 460 px 弹层，见 P5 段）；AI 授权待 AI 服务。
- ✅ **全局搜索（2026-12-05）**：应用/文件/设置/最近，结果分组。
  - `crates/aurora-search` 是索引与排序，纯逻辑、无 Wayland：应用按名称
    前缀 > 名称包含 > id/注释/分类包含排序，同分时常用次数优先；设置页
    按中文名/英文名/关键词打分；文件只按文件名，最近使用过的文件在同分
    时优先。
  - **设置页元数据搬到 `aurora-common::pages`**：13 页的标签、英文名、
    关键词和 `--flag` 现在是一张表，`aurora-settings` 用它排导航和过滤，
    Shell 用它把搜索结果直接开成 `aurora-settings --network`。之前两份
    标签的写法会让“搜到的页”和“打开的页”慢慢分叉；`layout` 里新增一项
    测试钉住两边顺序和 `Tab` 映射。
  - 文件索引是**有界的**：只扫 `user-dirs.dirs` 里的桌面/文档/下载/图片
    （缺失时回退英文目录名），最多 3 层、2000 个文件，跳过隐藏项和符号
    链接。首字符不查文件——一次按键就扫整个家目录是不值得的；从第二个
    字符起才建立索引，索引在每次打开启动器时丢弃重建。
  - 启动器：输入为空仍是设计稿的图标网格；非空则换成 44px 行、按
    「应用 / 设置 / 文件」分组的列表。行数由 `chrome::search_layout` 按
    输出高度分配，画出来的和可点击的、键盘能选中的是同一批矩形。
    `↑↓` 行移动，`Enter` 打开，`Esc` 关闭；被高度裁掉的结果在页脚显示
    「还有 N 个结果」，而不是静默丢弃。
  - 行首图标：应用用真实图标，缺图标时画首字母块（与网格一致）；设置和
    文件用系统图标主题里的 `settings`/`files`。
  - 测试：`aurora-search` 12 项（分组、排序、分类只筛应用、上限、隐藏项/
    符号链接/深度、`user-dirs` 解析、`~` 缩短）；`chrome` 4 项搜索列表
    几何；`scripts/test-launcher-global.sh` 四幕——「report」同时出应用和
    文件分组、「wifi」出设置分组、`Enter` 打开 `--network`、`Enter` 打开
    索引到的文档。
- ✅ **排版底座与启动器几何（2026-12-05）**：设计稿和当前 UI 的最大差距
  不是缺组件，而是字重/字距没传进 CPU 渲染器。
  - `aurora-text::TextStyle`（字号/行高/字体/字重/字距/表格数字）+
    `draw_styled`/`rasterize_styled`/`measure_styled`；`WEIGHT_THIN(250)`、
    `BODY(400)`、`MEDIUM(500)`、`LABEL(600)`、`TITLE(650)`、
    `STRONG(700)`。`letter_spacing_opt` 直接对应 CSS 的 em；
    `tnum` 走 `FontFeatures`。新增单测钉住「650 比 400 墨量多」和
    「0.2em 字距变宽」。
  - **修正 `rasterize` 位图宽度等于 max_width 导致的居中 bug**：启动器
    chip、应用名、描述、最近卡片、锁屏、版本号此前都按位图宽度居中，
    实际文字都从框左边开始。现在先 `measure_styled` 再定位。
  - 启动器：标题 19/650/-0.01em；应用名 11.5/600；分组标题 11/650，
    右侧补「最近 7 天」「共 N 个」；chip 46px、选中 600；`Ctrl K`/
    `Esc` 改成设计稿的 `.kbd` 键帽（mono 8.5、card 底、hairline 边），
    `Esc` 旁补「关闭」；footer 改为网格后 18px，不再钉在屏幕底部；
    分页点只在真的需要翻页时出现并跟随网格。
  - 设置：页标题 23/650/-0.01；卡片标题 11.5/650；行标签 10.5/600；
    导航分组 8.5/650/.12em；导航项按设计保持 400，只靠颜色区分选中。
  - 锁屏：时钟 112/250/-0.04em/tabular；日期改为「12月5日 星期五 ·
    已锁定」；姓名 600；`AURORA STUDIO` 10/.18em；媒体标题 600。
  - 顶栏：当前应用 600、时钟 tabular、AI 9.5/650、工作区数字按测量居中。
  - ✅ **交付字体在构建时转换**：`resources/assets/fonts/` 入库
    InterVariable.woff2 / NotoSansSC-VF.ttf / JetBrainsMono-{Regular,Bold}.woff2
    与 OFL；`install-assets.sh` 用 `woff2_decompress` 转 TTF，用 fontTools 把
    variable 源里的 family `Inter Variable` 改成 `Inter`，装到
    `/usr/share/fonts/aurora`；Containerfile 装 `woff2-tools` +
    `python3-fonttools`、跑 `fc-cache`、不再安装发行版 Inter/Noto CJK/
    JetBrains。`aurora-text` 只用这四份文件建库（locale zh-CN），
    cosmic-text/swash 直接应用真实 `wght` 轴，250/550/650 不再是静态近似。
  - ✅ **四个应用内部排版扫描**：Files 侧栏标题 8.5/650/.12em、行 11/400、
    当前面包屑 600、新建 10/650、右键菜单 9.5、状态栏居中；Editor
    12/1.95 Mono 代码、44px gutter、27px rail 行、10/400 标签、8.5 Mono
    状态栏、rail 标题 650 且 uppercase；全宽标签条的活动标签带面板底色、
    图标与关闭 ×，状态栏左侧 Text/UTF-8/LF、右侧文件名、错误用 danger；
    Terminal 11.5/1.64 Mono + 设计稿 16/13 内边距；Store 标题/详情/按钮
    全部用 token 字重。
  - **仍待做**：完整对话视图、剪贴板 AI 许可、Move/Rename/Screenshot/
    Display 执行器，以及 P6 的逐场景 1440×900 diff。
- Alt-Tab 缩略图、工作区命名（若确认）。
- 多用户锁屏（若 Q2 选择做）。
- 测试：AI schema/越界/审计/撤销、日历解析、剪贴板上限/权限、
  搜索排序。

**验收**：AI 计划→允许→执行→审计→撤销全链路；剪贴板默认关闭且 AI 需
单独许可；日历可读本地事件；搜索覆盖应用/文件/设置；安全测试通过。

### P6 — 保真、性能、无障碍、多屏（3 周）

- 与 `screens/` 逐场景 diff，两轮设计评审；修复几何/颜色/文字/动效差异。
- ✅ **布局基座（2026-12-06，P6 A）**：`aurora-text::layout` 只实现交付实际
  用到的 CSS 子集：`Rect`/`Edges`/`Align`/`Justify`/`Item`、`row`/`column`/
  `grid_columns`（border-box、padding、gap、固定项、`flex:1`、溢出按比例
  收缩、尾部 spacer 等价 `margin-left:auto`、交叉轴居中/拉伸、整数像素边界
  不越界）。文本定位用 `measure_styled` 的真实 shaping 宽度和 line box 高度，
  `text_rect`/`draw_styled_aligned` 支持 Start/Center/End；栅格位图宽度等于
  画布宽度，不能用于居中。`AURORA_LAYOUT_DUMP=1` 时 `LayoutDump`/`dump_rect`
  输出 `layout name=… x=… y=… w=… h=…`，供后续场景测试；13 项单测覆盖固定
  项+gap、剩余分配、chip 居中、右对齐、footer 钉底、3 列余数、分数边界、
  收缩不越界和测量与画布宽度无关。
- ✅ **标题栏保真（2026-12-06，P6 B）**：窗口几何改成
  `content + 36`（顶边框 1 + 标题栏 34，其中内容 33 + 底发丝线 1 + 底边框 1），
  内容原点 `(X+1, Y+35)`。标题栏按 `prototype.html:117-128`：图标 16 在
  `(X+12, Y+9)`、标题 `X+35` / 11.5 / 600 / 行高 17 / 最大宽 `W-188` 单行
  省略、控件簇无 gap `4×34=136` 从 `W-145` 起、cell 高 33、10 px 字形在
  `(cell.x+12, Y+12)`。四枚字形优先取主题 16 px PNG 的 alpha，Triangle
  缩到目标尺寸后按颜色预烘纹理；缺资源时用交付 24 视图缩放到 10 px、0.75 px
  描边的矢量兜底。应用图标按 app_id 去 `.desktop`、取最后一段小写后经
  `aurora_apps::icon_for_size` 解析并缓存；解析不到保留 16+7 空槽、标题仍在
  `X+35`，不画占位块。颜色全部走 `Theme::titlebar/surface/text/text_2/accent`
  与 `card()`，关闭 hover 用两主题一致的 `#FF6B6B`；聚焦改为 1 px
  accent-line（深 42% / 浅 35%），删除旧的 2 px 底部强调线；非聚焦只把标题
  文字 alpha 降到 80%。hover 记录在 `Window::hovered_control`，指针移动时更新
  并触发重绘。
  - 9 项 `titlebar` 单测钉住 700/1352 与交付给的绝对 rect（142/159、
    165/159/512/17、685/719/753/787/151/34/33、697/…/162/10/10 等）。
  - `scripts/test-titlebar.sh` / `just titlebar` 在 1440×900 下截深/浅、
    聚焦/非聚焦、hover max/close、1352 最大化共 7 张，断言内容从 y+35 开始、
    图标有像素、四字形标准差不为零（非实心块）、控件靠右、聚焦描边色、hover
    底色、关闭红字形且无红底。
  - 几何改动使 `test-double-click`、`test-mica`、`test-minimize`、
    `test-restore` 的旧像素/固定点击坐标失效：双击改查 y=32 描边与 y=130
    内容；mica 的标题栏下限按新 token 从 35 调到 19；最小化改用
    `--test-click-control min`（真实命中路径），恢复测试改用
    `org.aurora.Files` 并点左 Dock 第一个格子。golden 在 WSL/llvmpipe 下用
    `AURORA_GOLDEN_UPDATE=1` 重生成（差异来自标题栏几何与图标/字形）。
- ✅ **标题栏逐像素保真（2026-12-06，P6 B2）**：设计复核对着
  `screens/maximized.png`/`desktop-dark.png` 发现 6 处偏差，本次按交付修正：
  - **窗口框不透明（D1）**：删除 SSD 窗口的 Mica/`frame_opacity`（原 0.72
    会把标题栏 (16,25,29) 抬到 (18,29,34)、发丝线压暗 5–9）。窗口框的
    `--win`/`--titlebar`/边框/发丝线/hover/字形 alpha 全部固定 1.0；Mica 只
    作为 shell 面板的丙烯效果保留（`test-acrylic.sh` 仍覆盖）。
  - **hover 复合色（D2）**：新增 `Theme::titlebar_hover()`，按 `.win-controls
    button:hover{background:var(--card)}` 把 `--card` 叠在标题栏上：深色白
    6.5% → (32,40,44)，浅色 `#0B1A16` 4.5% → (234,238,236)，不再用叠在
    `--win` 上、偏暗的 `card()`。
  - **边框与聚焦环（D3）**：新增 `Theme::glass_border`（深
    `rgba(255,255,255,.10)`、浅 `rgba(11,26,22,.09)`），四边始终画 1 px 中性
    玻璃边框；聚焦时在窗口**外**再加 1 px `--accent-line`（深 42% / 浅 35%），
    屏幕边缘自然裁掉，右边缘同样保留中性边框。
  - **发丝线底（D3 补充）**：`.titlebar` 背景覆盖整个 34 px（含 1 px
    `border-bottom`），所以发丝线必须叠在 `--titlebar` 上。只铺 33 px 会让
    发丝线落在 `--win` 上，实测 (31,37,40) vs 设计 (35,43,47)；现在标题栏
    底色铺满 34 px，控件 cell 仍 33 px。
  - **最大化/全屏方角（D4）**：`Window::radius()`/`X11Window::radius()` 在
    最大化、全屏时返回 0，替换渲染路径里的 `WINDOW_RADIUS` uniform；最大化的
    (88,32) 现在是 1 px 玻璃边框而不是壁纸弧。阴影圆角随之同步。吸附仍没有
    独立状态，后续补 `.window.snapped{border-radius:0}`。
  - **字形（D5/D6）**：16 px PNG 缩到 10 px 后墨迹整体高 1 px，绘制时下移
    1 px（布局盒仍在 y+12）；最小化 PNG 缩出来只有 6 px 横线，改为按交付
    `M5 12h14` + 0.75 px 描边解析绘制，实测 8 px 宽、2 行、端像素 30%、
    两行 68%，与设计 175/53 的像素一致。
  - `scripts/test-titlebar.sh` 的场景用 800×520 client（802×556 外框；合成器
    对新 toplevel 固定 configure 800×520，`--width 698` 会被覆盖，700×470
    的几何由单测 `the_designs_700x470_window_is_698x434_of_client_plus_frame`
    钉住），并新增 8 张场景断言：不透明标题栏/发丝线、玻璃边框、窗外 1 px
    强调环、最大化四边方角与左侧外环、hover (32,40,44)/(234,238,236)、
    字形墨迹行、最小化 8 px；`test-mica.sh` 改为断言窗口标题栏不透明且窗外
    棋盘清晰。这是保真修复，不是功能删除。
- ✅ **Files 侧栏保真（2026-12-06，P6 C）**：侧栏从手写 y 坐标改为
  `aurora-files::sidebar` 纯布局 + `aurora-text::layout`：
  - 178 px 固定宽（含 x=177 的 1 px 右边线），`padding:11px 9px`、子项
    gap 2；标题块 26（上 9 + 行高 12.325 + 下 5，流式推进保留小数），
    条目 28、圆角 6、x=9..169；图标 13 在 x=17，文字 11/400 在 x=38，
    footer 当前目录在 `H-31`（H=434→403，H=832→801）。
  - 7 个条目补齐系统图标：home/clock/star/download/image/monitor/trash。
    图标只取 16 px PNG 的 alpha，Triangle 缩到 13，按行色 tint；深/浅两套
    不再直接乘 RGB。Recent/Starred 仍无索引，按 `.disabledrow` 42% 禁用，
    保留 clock/star 图标、不注册点击区。
  - 绘制与命中共用同一 `sidebar::Layout`；`AURORA_LAYOUT_DUMP=1` 输出
    `files.sidebar`/`files.item.*`/`files.foot`；`scripts/test-files.sh`
    重写为 1440×900 深/浅两幕，断言 178/177、标题 26、七个 y、图标像素、
    active 薄荷 pill、footer H-31（旧脚本第一处裁剪实际落在合成器标题栏）。
- ✅ **Store 主窗口重排（2026-12-06，P6 D）**：设计交付没有完整 Store
  窗口（只有 `states.html` 的 330 px 状态卡），按用户授权用交付语言补齐，
  保持 master-detail 与安装流程不变：
  - 新 `aurora-store::layout` 纯几何：header 120（标题 23/650、状态 11、搜索
    320×38、刷新 30）、chips 28 高/0 12 内边距/圆角 9/11px/gap 6、list
    `round(0.46w)` clamp 320..480、row 62 pitch/58 高/42 图标、detail
    thumb 120/info 12 gap/标题 20、status 24。其余尺寸走公式，不按 1280/1440
    硬编码。
  - **chips 真正居中**：宽度固定用 11/600 测量 `ceil(m)+24`，文字用当前
    字重的实测宽度 `(chip_w - m)/2` 定位；选中不再回流。旧代码的
    `max(52, m+24)` + 固定左 12 是 `ALL` 左偏的直接原因。
  - 搜索框改为 card 底 + 圆角 10 + 1 px hairline 的静息外观，不再常驻
    绿色焦点框；`Installed`/Refresh/Install/Remove/Cancel 的绘制宽度加 2 px
    余量，消除 End-ellipsis 吃掉最后一个字形。
  - `scripts/test-store.sh` 全部 crop 改为内容原点 (97,131) 并新增 layout
    dump 断言（chip 左右空白差 ≤1、list/detail 分界、row pitch、thumb/
    actions）；`test-term-store-i18n.sh` 同步。`test-store` 全场景通过，
    `test-term-store-i18n` Store 六语言通过。
  - 已知偏差：无完整窗口设计稿，值为推导；catalogue 无权限数据，未新增
    `states.html` 的权限行；应用图标继续首字母块；详情空态位置无稿可依。
- 性能：16.6ms 帧预算、空闲 0 帧、玻璃层数、壁纸/图标缓存、多输出。
- 无障碍：焦点环、键盘遍历、对比度、大字号 125/150%、减少动效。
- 多显示器：双屏丝带/Dock/全屏；跨屏拖动；每输出工作区。
- 恢复/异常：shell 崩溃 WorkArea 复位、全屏状态恢复、通知持久化。
- 测试：golden 截图集、交互脚本、性能采样。

**验收**：设计方签字；diff 报告在阈值内；性能达标；a11y 清单通过；
双屏截图正确。

### P7 — 打包、镜像、验收（2 周）

- 资产进镜像：图标主题、壁纸、字体确认、desktop 文件、默认应用。
- 更新 `image/install-aurora.sh`、`image/Containerfile`、`just` 目标。
- 重建 v3 镜像/ISO（含本方案 + 既有 deploySerial/P4/polkit 修复），
  签名、发布、BIOS/EFI VM 验收。
- 文档：`docs/status.md`、`docs/security-model.md`、用户指南、发布说明。
- 回归：`just verify-all`、VM 安装/升级/商店/锁屏/AI 权限/多屏。

**验收**：v3 镜像/ISO 可安装、可升级；所有场景在 BIOS/EFI VM 通过；
发布说明列明 accent 迁移与已知差异。

### 5.1 里程碑

| 里程碑 | 内容 | 累计工期（1 人） |
|---|---|---:|
| M1 外壳可见 | P0+P1：主题/丝带/Dock/窗口/全屏 | 4.5 周 |
| M2 桌面完整 | +P2+P3：启动器/智能中心/概览/锁屏/设置 | 11.5 周 |
| M3 应用统一 | +P4：Files/Editor/Terminal/Store | 15.5–17.5 周 |
| M4 新功能 | +P5：AI/日历/剪贴板/搜索 | 20.5–24.5 周 |
| M5 1.0 候选 | +P6+P7：保真/性能/多屏/打包验收 | 25.5–29.5 周 |

> 两名工程师（一人 comp/shell，一人 apps/services）可把 M4 压到约
> 16–20 周；设计交付延迟会直接推迟 P4/P5。

---

## 6. 设计资源需求清单

按优先级排列。**R1–R4 是 P0/P1 的阻塞项**；其余可并行补。

### R1 字体基线（阻塞 P0）

需要设计方确认/提供：

1. 生成 `screens/*.png` 时实际使用的字体：Inter 哪个版本/字重？中文是
   Noto Sans CJK SC 还是微软雅黑？等宽是 JetBrains Mono 还是 Cascadia？
2. Inter 的静态/可变字体文件与字重清单（250/300/400/500/600/650/700），
   以及 `cv11`、tabular numerals、字距设置。
3. Noto Sans CJK SC 版本/字重；JetBrains Mono 版本/字重。
4. 若截图用了 Segoe UI/微软雅黑：请用 Inter + Noto Sans CJK SC 重新渲染
   12 张 1440×900 截图，作为可合法复现的 golden 基线；否则请书面同意
   “字形按 Linux 字体渲染，布局/颜色/尺寸一致”。
5. 字体许可证（OFL）与是否允许随镜像分发；若用 Fedora 包，请确认版本。

### R2 图标补全与映射（阻塞 P0/P1）

1. 13 个应用图标：16/24/32/48/64/128/256/512 PNG（透明底），
   以及 SVG 源文件；16/24 需要简化版（24 网格 1.75 描边在 16px 会糊）。
2. 58 个系统图标：16/24/32/48 PNG，深色 `#EDF6F2` 与浅色 `#0B1A16`
   两套；或提供可复现的栅格化脚本 + 字体/颜色参数。
3. 图标命名映射 CSV：设计名 → desktop id / Flatpak id / AppImage；
   13 个应用 + 默认 Flatpak（Chromium、Loupe、Showtime、Decibels、
   Thunderbird、Calculator 等）。
4. `index.theme` 的目录/尺寸/上下文命名；是否提供 symbolic 变体。
5. 许可证/原创声明。

### R3 缺失页面与状态（阻塞 P2–P4）

每个页面请给 **1440×900 PNG（深/浅各一）**，有交互的再给 Figma/HTML：

- 设置：外观（已有）、壁纸、锁屏、显示、声音、电源、更新、网络、蓝牙、
  权限、默认应用、关于；搜索无结果、800×600 窄屏。
- Files：列表/网格、选中、右键菜单、重命名、删除确认、复制/移动进度、
  搜索、回收站、空目录、错误、属性、拖放目标。
- Editor：标签栏、资源管理器折叠、查找替换、未保存、打开/保存对话框、
  错误提示、全屏。
- Terminal：配色、选中、选项卡（若有）、滚动条、链接 hover、错误输出。
- Store：首页/分类/搜索/详情/安装进度/安装完成/卸载确认/错误/离线/
  已安装作用域。
- 启动器：空查询、搜索有结果、搜索无结果 AI 卡、分类选中、键盘焦点、
  最近为空、超过 12 项滚动。
- 智能中心：AI 空态/对话/执行中/错误/完成；通知空/未读/分组/DND；
  快捷设置各开关开/关、滑杆拖动、媒体播放/暂停/无媒体、连接断开。
- 锁屏：默认、密码错误、Caps Lock、媒体播放/暂停、通知折叠/展开、
  多用户（若做）、解锁动画关键帧。
- 窗口：聚焦/非聚焦、拖动、7 个吸附预览、最大化、全屏控制条显示/隐藏、
  resize 光标。
- 概览：空、1/2/3 窗口、拖拽目标、键盘焦点、空列。
- 日历：月视图、上/下月、今天、事件 0/1/2/溢出、打开日历。
- 剪贴板：文本/链接/图片、空、清空确认、AI 读取授权。
- AI 权限：只读/写入 App Space/移动/联网、执行中、成功、失败、撤销。
- 通知：1/2/3 条堆叠、操作按钮、critical、DND、超时。
- OSD：音量/亮度/静音、0/50/100%。
- 对话框：关机/重启 30s 倒计时、退出确认、覆盖确认、错误。
- 多显示器：双屏丝带/Dock、全屏只在当前输出、跨屏拖动。
- 浅色主题：以上所有页面都要有浅色版（目前只有桌面/设置浅色）。

### R4 动效参考（阻塞 P1/P2）

- 每个场景 60fps 录屏（MP4/GIF）：窗口打开/关闭/最小化/最大化/吸附/
  还原、启动器、智能中心、通知、OSD、概览进入/退出、工作区切换、
  全屏进入/退出、锁屏解锁、日历、AI 权限。
- 每个动效给：起始/结束状态、弹簧参数、是否可打断、打断后的行为、
  减少动效版本。
- 特别需要：最大化/吸附的几何过渡（尺寸变化）参考；当前实现只动位置。

### R5 壁纸与裁切（P0 可先做，P6 前补）

- 确认 16:9 / 16:10 之外是否支持 21:9、32:9、竖屏；若要支持，请提供
  对应尺寸或裁切规则。
- 深/浅壁纸与主题的绑定规则（是否自动跟随、设置里是否可单独选）。
- 壁纸许可证/署名。

### R6 光标与音效（P1 前确认）

- 光标主题：是否沿用系统默认（Adwaita）？若要设计，请给 24/32/48
  的 arrow/text/hand/resize/wait 等。
- UI 音效：通知、锁屏、错误、开关是否有声音？没有请书面确认“无音效”。

### R7 安装器/首启/商店（P4 前确认）

- 设计规范写明本期不重做；请确认：
  1. 本期只做 token 对齐（深/浅、强调色、圆角、字体），还是
  2. 设计方补安装器/首启/Store 详情页的完整视觉稿。

### R8 品牌与内容（P0/P4）

- Aurora wordmark、启动 orb、锁屏 AURORA STUDIO 字标的 SVG/PNG。
- 头像 3 个（多用户演示）、专辑封面、示例文件/项目缩略图。
- 启动器/最近使用的示例数据（中英文各一套），用于 golden 截图。

### R9 无障碍（P6 前）

- 高对比主题、焦点环在深浅背景上的取值、125%/150% 大字号布局、
  最小点击区、减少动效逐场景说明。
- 若不做 AT-SPI，请确认本期只要求键盘可达 + 可见焦点。

---

## 7. 待确认问题（按影响排序）

> 每条给出建议；确认后我会把结论写回本文件并开始对应阶段。

**Q1 范围：本期重制哪些界面？**
建议：P0–P3 做 Shell/窗口/启动器/智能中心/概览/锁屏/设置；P4 做
Files/Editor/Terminal/Store；安装器/首启/Store 详情页先 token 对齐，
等设计补稿再完整重做。若要求“所有界面一次到位”，需要 R3/R7 全部先交付，
工期 +4–6 周。

**Q2 锁屏多用户：设计有多用户入口，但此前已确认 1.0 单用户。**
建议：1.0 保持单用户（只显示当前用户卡片，隐藏切换用户），多用户
greeter 放 P7；这样与既有产品决策一致，也避免引入 logind 会话切换的
安全面。若必须按设计做多用户，需增加用户列表/切换/会话管理，+2 周。

**Q3 AI 后端：本地模型、云端、还是先做 UI + 确定性动作？**
建议：先做 `aurora-ai` 协议 + 本地确定性搜索/动作 + mock 计划/审计，
AI tab 在无模型时明确显示“本地助手/未配置云端”；本地模型（llama.cpp）
或云端 API 作为可插拔后端，由你决定是否在 1.0 内置。不要把模型输出
直接变成 shell 命令。

**Q4 默认应用映射：设计里的 12 个应用哪些是真实应用？**
建议映射：
- Browser → Chromium（本地 Flatpak 仓库）
- Photos → Loupe（Flatpak）
- Music → Decibels（音频）；视频用 Showtime（设计里没有视频图标，
  可复用 Music/Photos 或补一个）
- Mail → Thunderbird（Flatpak）
- Calendar → 新原生 `aurora-calendar`
- Calculator → GNOME Calculator（Flatpak）或原生小应用
- Aurora AI → 新原生 `aurora-ai`
- Files/Terminal/Editor/Store/Settings → 现有原生应用
请确认；若 Mail/Photos/Music 不做真实应用，启动器里应显示“未安装”
而不是假入口。

**Q5 设置/应用缺失页面：等设计补稿，还是先按 token 外推？**
建议：等 R3 补稿再重排，避免做完再返工；补稿前只做 Theme/Metrics
替换，不改信息架构。若你希望先看到效果，我可以先做“外观/壁纸/锁屏”
三页，其余保持现状。

**Q6 字体：设计截图到底用的哪套字体？**
这是“一模一样”的最大变量。建议设计方用 Inter + Noto Sans CJK SC +
JetBrains Mono 重新出 12 张基线图；否则我们只能保证布局/颜色/尺寸，
字形按 Linux 渲染。请确认是否接受。

**Q7 “一模一样”的验收标准：是否接受第 3 节的 5 层定义？**
建议接受：几何 ≤1px、纯色 ΔE00 ≤2、文本布局 ≤1px、动效 settle ±5%、
设计并排签字。若要求逐像素 RGB 完全一致，需要固定渲染器/字体/抗锯齿，
在原生 Canvas 上不现实。

**Q8 强调色顺序与默认值：设计默认薄荷，当前默认蓝色（index 0），
且 index 2 从绿 #22C58A 变为薄荷 #3DDBA0。**
建议：新装默认薄荷（index 2），老用户保留已选 index；发布说明写清
“绿色→薄荷”的视觉迁移。若不想改变老用户，可新增第 5 个强调色而不是
替换 index 2。

**Q9 多显示器（2026-12-08 已确认）**
每屏都有 Dock，允许把窗口拖到另一屏。工作区按各输出的本地坐标保留
左侧 88 px 与顶部 32 px。全屏只影响窗口所在的输出。

**Q10 全屏 Esc：设计写 Esc 退出，开发者指南写“不要全局抢 Esc”。**
建议：F11/Super+F 作为通用退出；Esc 只对 Aurora 自家应用生效；
第三方全屏应用不抢 Esc。请设计方确认这一例外。

**Q11 工作区：固定 4 个，还是可命名/增删？**
设计规范正文写“可命名/增删（正式）”。建议 1.0 固定 4 个、可命名，
增删放 P7；避免概览/手势/持久化复杂度。

**Q12 关闭窗口 = 退出应用还是隐藏？**
设计写“关闭后从 Dock 再次打开恢复上次位置”。建议：关闭 = 退出应用；
compositor 记住最后几何，下次启动恢复；不实现“隐藏到后台”（会带来
进程/资源/安全复杂度）。请确认。

**Q13 快捷设置的“投屏/节能”后端：**
建议：投屏 = 打开 `aurora-screencast` portal 的输出选择（或启动
gnome-network-displays 类应用）；节能 = `power-profiles-daemon` 的
power-saver（若镜像有）/或自定义 CPU governor。请确认可接受的功能
范围，避免磁贴是空按钮。

**Q14 日历数据源：**
建议：本地 ICS（`~/.local/share/aurora/calendar/*.ics`）只读，不做
CalDAV/EDS；日历应用提供“导入 ICS”。请确认。

**Q15 剪贴板历史：**
建议：只存文本、50 条/7 天/256KB、0600、可清空；图片后续；AI 读取
单独许可；没有 data-control 时只记录 shell 自身复制。请确认是否接受
“默认不记录全局剪贴板，除非协议可用”。

**Q16 终端内容：截图里的 zsh 提示符/命令输出是演示数据还是产品默认？**
建议：保留用户 shell，不改 prompt；只统一字体/配色/标题栏。示例内容
只用于 golden 截图。请确认。

**Q17 安装器/首启/Store 详情：本期是否重做？**
见 Q1/R7。建议本期 token 对齐，下一轮完整重做。

**Q18 光标/音效：**
建议沿用现有光标，不做 UI 音效；若设计有要求请提供 R6。

**Q19 无障碍：AT-SPI 是否必须本期？**
建议本期只做键盘/焦点/对比度/大字号/减少动效；AT-SPI 单独立项（自绘
Canvas 需要暴露 role/name/state，工作量大）。请确认。

**Q20 发布：重制完成后是否直接切 v3 镜像/ISO？**
建议：P7 切 v3（包含本方案 + deploySerial + P4 + polkit），签名发布，
BIOS/EFI VM 验收；旧 v1 保留回滚。请确认发布窗口。

**Q21（新，2026-12-04 落地 P0 时发现）壁纸 PNG 有一条横向接缝。**
`wallpapers/studio-{dark,light}-3840x2160.png` 与 `-2560x1600.png` 在
y = 72.2 % 处有一个**单行、横贯整幅**的跳变：深色版整行亮约 6.7 个灰阶，
浅色版整行暗约 0.65。两档尺寸按同一比例出现，说明不是导出时的分块，而是
SVG 栅格化时某一次颜色空间换算在 tile 边界上不一致。SVG 源里 y=630 附近
没有元素边界，因此问题在导出管线，不在设计稿。

在 1440×900 的桌面上这表现为一条可见的浅色横线（`out/frame-wallpaper.png`）。
**代码侧不做修补**：掩盖它等于把交付资产的缺陷固化进产品。请设计方按
`wallpapers/studio-*.svg` 重新导出 4 档 PNG（建议一次栅格化、关闭分块），
我方用 `scripts/test-design-assets.sh` 的接缝检查验收。

在资产修好前，P0 的壁纸加载按现状接入：加载失败或文件缺失时回退程序化渐变，
桌面不会黑屏。

---

## 8. 功能缺失与新增功能开发计划

> 工期是独立工作量估算，已包含在对应阶段；不要与阶段工期重复相加。

| ID | 功能 | 现状 | 新增工作 | 阶段 | 估算 |
|---|---|---|---|---|---:|
| F1 | AI 助手 | 无 | `aurora-ai` 服务、类型化动作、计划/审批/审计/撤销、AI tab、权限模态、后端适配 | P5 | 3–4 周（+本地模型 2–3 周） |
| F2 | 通知中心 | 只有 toast | 历史 100 条、未读 badge、DND、分组、关闭/清除、持久化、全屏抑制 | P2 | 1.5 周 |
| F3 | 快捷设置 | 只读状态 + 外观开关 | Wi-Fi/蓝牙/勿扰/深色/投屏/节能磁贴、亮度/音量滑杆、媒体卡、真实 provider、失败回滚 | P2 | 2 周 |
| F4 | 全局搜索/最近 | 启动器只搜应用 | 应用+文件+设置索引、结果分组、最近使用、AI 兜底 | P2/P5 | 1.5 周 |
| F5 | 日历 | 无 | `aurora-calendar` 应用、ICS 解析、324 弹层、月视图 | P5 | 2 周 |
| F6 | 剪贴板历史 | portal 按需 | compositor data-control、`aurora-clipboard`、历史 UI、AI 授权、上限/清理 | P5 | 2 周 |
| F7 | 概览/工作区 | 当前工作区 2/3 列 | 4 列、缩略图、跨列拖拽、GENTLE、键盘、Alt-Tab 缩略图 | P3 | 2 周 |
| F8 | 全屏控制 | 全屏无 shell 联动 | FullscreenChanged、隐藏/恢复丝带/Dock、控制条、按输出 | P1/P3 | 1.5 周 |
| F9 | 锁屏增强 | 时钟/密码 | 壁纸、媒体、通知摘要、Caps、错误抖动、解锁动画；多用户按 Q2 | P3 | 2 周 |
| F10 | 设置 IA | 232 固定 11 tab | 224 分组、搜索、滚动、壁纸页、800×600 | P3 | 2 周 |
| F11 | 应用视觉 | 现有原生应用 | Files/Editor/Terminal/Store 按设计重排；安装器/首启 token 对齐 | P4 | 4–6 周 |
| F12 | 窗口装饰/吸附 | 36/12/12、12px 阈值 | 34/34/10、四控件、WorkArea、7 区域预览、几何动画 | P1 | 2.5 周 |
| F13 | 主题/资产 | 分散调色板/程序化壁纸/字母图标 | Theme/Metrics、on-accent、图标主题、壁纸加载、字体 | P0 | 1.5 周 |
| F14 | 多显示器 | 单输出假设 | 每输出丝带/Dock、全屏按输出、概览按输出 | P1/P6 | 1.5 周 |
| F15 | 无障碍 | 无 | 焦点环、键盘遍历、对比度、大字号、减少动效；AT-SPI 另立 | P6 | 1.5 周 |
| F16 | 性能 | 60Hz 全量提交 | damage-driven、空闲 0 帧、模糊预算、缓存 | P6 | 1.5 周 |

### 8.1 AI 功能的分级落地（建议）

1. **A0（UI + 本地确定性）**：搜索应用/文件/设置，执行打开应用/切换设置；
   计划/审批/审计/撤销协议完整；无自然语言模型。
2. **A1（本地模型）**：llama.cpp/ggml 小模型做意图解析，仍只输出类型化
   动作；镜像 +1–2GB，需要硬件评估。
3. **A2（云端）**：显式同意、网络标识、脱敏；企业/隐私场景默认关闭。
建议 1.0 先 A0，A1 作为可选组件；A2 由用户/组织配置。

### 8.2 应用缺口

| 设计应用 | 当前 | 计划 |
|---|---|---|
| Files | 有原生 | 视觉重制（P4） |
| Terminal | 有原生 | 视觉重制（P4） |
| Editor | 有原生 | 视觉重制（P4） |
| Store | 有原生（P4 功能完成） | 视觉重制（P4） |
| Settings | 有原生 | 信息架构 + 视觉（P3/P4） |
| Browser | 无 | Chromium Flatpak（本地仓库） |
| Photos | 无 | Loupe Flatpak |
| Music | 无 | Decibels/Showtime Flatpak |
| Mail | 无 | Thunderbird Flatpak |
| Calendar | 无 | 新原生 `aurora-calendar` |
| Calculator | 无 | GNOME Calculator Flatpak 或原生小应用 |
| Aurora AI | 无 | 新原生 `aurora-ai` |

> 若某些应用只作为演示图标、不打算真实提供，请在 Q4 明确；启动器应显示
> “未安装”或隐藏，不能保留假入口。

---

## 9. 测试与验收

### 9.1 自动化

- 单元：Theme/on_accent、WorkArea/snap/maximize/fullscreen 状态、IPC serde
  兼容、启动器去重/排序/键盘、通知 cap/DND、AI schema/越界/审计/撤销、
  日历 ICS、剪贴板上限。
- Golden：`out/capture-ui.sh` 扩展为 1440×900 场景集；深/浅 × 4 accent ×
  桌面/启动器/智能中心/概览/全屏/最大化/锁屏/设置/日历/剪贴板/AI 模态；
  800×600 设置；双屏；减少动效终态。
- 脚本：`test-fullscreen`、`test-multi-output`、`test-launcher*`、
  `test-notify`、`test-lock`、`test-files*`、`test-editor`、`test-store`、
  `test-app-grid`、`test-golden` 全部纳入 `just verify-all`。
- CI：headless 截图 diff；字体/图标/壁纸哈希；无网络也能跑。

### 9.2 人工/VM

- BIOS/EFI VM：安装、首启、锁屏 PAM、设置外观、商店安装/卸载、
  更新 Apply（polkit agent）、全屏/概览/多工作区。
- 双屏（VM 虚拟输出）：丝带/Dock/全屏按输出。
- 设计评审：两轮并排签字；差异记录在 `out/ui-diff/`。

### 9.3 性能

- 120Hz p95 ≤ 8.3ms、60Hz ≤ 16.6ms；空闲 <1% CPU、0 帧重绘；
  内存目标 <300MB（不含应用）。
- 玻璃/模糊：同一时刻最多一个全屏 backdrop-filter；掉帧先降模糊。
- 壁纸 4K、3 窗口、概览、抽屉、通知同时打开的采样。

---

## 10. 风险与应对

| 风险 | 影响 | 应对 |
|---|---|---|
| 设计截图用了不可分发的字体（Segoe UI/雅黑） | 无法 1:1 | R1 重新出基线；或用 OFL 字体并接受字形差异 |
| 缺失页面/状态靠外推 | 返工、风格漂移 | R3 先补稿；未补稿页面只做 token 替换 |
| 多用户锁屏与既有决策冲突 | 范围/安全面扩大 | Q2 先定；1.0 单用户 |
| AI 范围蔓延 | 工期失控 | A0 先落地；模型/云端可插拔；类型化动作 |
| 几何动画 + acrylic 性能 | 掉帧 | 旧纹理缩放、单层模糊、掉帧降级 |
| 每屏 Dock/WorkArea 复杂 | 多屏错位 | Shell 按输出发布 WorkArea |
| 图标尺寸/命名不统一 | 发虚/缺图标 | R2 映射表 + 预渲染尺寸 + 兜底 |
| 设计稿与原型行为不一致 | 实现反复 | 以 design-spec 为准，prototype 仅参考；Q10/Q12 等先定 |
| 设计交付延迟 | P4/P5 阻塞 | P0–P3 先做不依赖稿的部分；应用重制排后 |

---

## 11. 文件级改动索引（预估）

| 文件/目录 | 改动 |
|---|---|
| `crates/aurora-common/src/theme.rs`（新） | Theme/Metrics/on_accent/ACCENTS_LIGHT |
| `crates/aurora-common/src/settings.rs` | wallpaper/dnd/默认 accent/迁移 |
| `crates/aurora-common/src/ipc.rs` | WorkArea/Fullscreen/Overview/AI/通知字段 |
| `crates/aurora-comp/src/main.rs` | WorkArea、装饰、状态机、概览 4 列、全屏通知、壁纸加载、data-control、几何动画、按输出 |
| `crates/aurora-shell/src/main.rs` + 新模块 | 丝带/Dock/启动器/智能中心/通知/OSD/日历/剪贴板 |
| `crates/aurora-settings/src/main.rs` | 224 分组、搜索、滚动、壁纸页、外观页 |
| `crates/aurora-lock/src/main.rs` | 壁纸/媒体/通知/Caps/动画；多用户按 Q2 |
| `crates/aurora-files/src/main.rs` | Studio 视觉重排、右键菜单/状态 |
| `crates/aurora-editor/src/main.rs` | 标签/资源管理器/状态栏/查找 |
| `crates/aurora-term/src/main.rs` | 字体/配色/标题栏/选中 |
| `crates/aurora-store/src/main.rs` | 详情/进度/错误/作用域视觉 |
| `crates/aurora-ai/`（新） | 服务、协议、审计、撤销、UI 适配 |
| `crates/aurora-calendar/`（新） | ICS 解析、月视图、应用入口 |
| `crates/aurora-clipboard/`（新） | data-control 监听、历史、清理、AI 授权 |
| `resources/icons/`（新） | Aurora 图标主题（应用 13 + 系统 58） |
| `resources/backgrounds/`（新） | Studio Dark/Light 壁纸 |
| `resources/systemd/user/` | aurora-ai/clipboard/calendar 会话单元 |
| `image/install-aurora.sh` | 安装图标/壁纸/desktop/默认应用/字体确认 |
| `image/Containerfile` | 字体/依赖（backlight/MPRIS/power-profiles 等） |
| `scripts/test-*.sh`、`justfile` | golden/交互/性能/多屏目标 |
| `docs/status.md`、`docs/security-model.md` | 进度与安全边界更新 |

---

## 12. 下一步

1. 用户确认第 7 节的 Q1–Q5（范围/锁屏/AI/应用映射/缺失页面）。
2. 用户把第 6 节 R1–R4 发给设计方，拿到字体基线、补尺寸图标、缺失页面、
   动效视频。
3. 我按 P0 开始：Theme/Metrics、字体/图标/壁纸接入、golden 基线；
   不依赖缺失稿的部分先做。
4. P1 开始前冻结 WorkArea/IPC 契约；之后每个阶段按第 5 节验收并更新
   `docs/status.md`。

> 本文件会随确认结果更新；未确认前不开始 P4 应用重制与 P5 AI 后端。

---

## 13. 系统多语言（i18n）

### 13.1 范围

- 1.0 提供 **九种界面语言**：简体中文（默认）、English、日本語、Italiano、
  Deutsch、Français、Español、Русский、Português (Brasil)；设置里可切换，
  保存到共享 `settings.json` 的 `language` 字段，其它进程按 mtime 热加载。
  使用设计交付已有的 Inter/Noto Sans SC（含日文假名与西里尔）即可覆盖，
  不引入设计交付之外的字体；因此这份清单不含需要谚文字体的韩语。
- **不做** RTL（阿拉伯语/希伯来语）和完整 AT-SPI；不做机器翻译。未翻译的
  字符串回退到 English 并记录一次，不显示键名。
- 第三方应用的界面语言不在本轮：桌面条目的 `Name[zh_CN]`/`Comment[zh_CN]`
  已经由 `aurora-apps` 读取，本轮把会话的 `LANG`/`LANGUAGE` 与用户设置
  对齐，之后启动的应用自动拿到正确 locale。
- 设计交付里**没有语言设置页**；先按现有 `.card` / `.row` / `.seg` 组件
  新增一页，待设计方补稿后再逐像素对齐（这是唯一一处主动外推，理由和
  待补稿状态都记在这里）。

### 13.2 阶段

- **I1 核心 + 设置页（已完成）**
  - `aurora-common::i18n`：`Language` 九种取值、`TextKey`、`t()`、全局
    `set_language`（原子变量，进程内切换）；`Language` 与 `serde` 用
    BCP-47 标签（`zh-CN`/`en`/`ja`/`it`/`de`/`fr`/`es`/`ru`/`pt-BR`）。
  - `Settings::language`（默认 `ZhCn`，旧文件 `serde(default)` 不变）。
  - 设置新增「语言」页（个性化组）：一张卡、九行语言（本名 + 标签），
    写入 settings 并立即重绘。
  - 设置的 14 页导航标签、5 个分组、页标题/副标题、语言页本身全部走
    `t()`；这是完整迁移的第一块表面，也是验收用的可见面。
  - 测试：`i18n` 键非空/中英不同、`Settings` 迁移、设置页切换后
    `settings.json` 与界面文字都变化。
- **I2 Shell（已完成）**
  - 丝带（工作区/全屏/托盘/AI/通知 badge）、Dock tooltip、启动器
    （标题/占位/分类/最近/全部应用/footer/AI 卡）、智能中心三 tab 与
    通知/快捷设置、日历、剪贴板、OSD、toast、全屏 capsule、锁屏入口。
  - 日期/时间/数字按语言格式化（`chrono` 的 locale 只用于展示，存储仍是
    机器格式）；搜索同时匹配中文与英文关键词。
  - 实现说明：启动器分类 chip 与快捷设置滑块标签按测量宽度增长（中文仍是
    设计稿的 46/60 px），否则英文会裁切；设置搜索结果在 shell 里按目录
    重新取标题/分组。`scripts/test-i18n.sh` 覆盖设置页、启动器、丝带、
    AI/通知/快捷设置、日历和剪贴板的双语截图。
- **I3 会话与系统表面（已完成）**
  - `aurora-lock` 读 settings 的语言：日期、按钮、PAM 错误、Caps 提示。
  - `aurora-ai` 读 settings 的语言：计划 `summary`/`steps`/`scope`、执行
    进度与错误按语言生成；历史条目保留写入时的语言，不重写旧记录。
  - `aurora-firstrun` 的语言步骤写入 settings（中文 locale → 简中，其余 →
    英文），并同步 `environment.d`；安装器当前是英文 kiosk、设计里没有语言
    步骤，补稿后再接，不自行发明一步。
  - 会话启动时把 `LANG`/`LANGUAGE` 写进 systemd user `environment.d`，
    让新启动的第三方应用拿到同一语言；已在运行的进程不重启。
  - 实现说明：`LANG` 保留首启向导选的具体 locale（如 `en_GB.UTF-8`），
    `LANGUAGE` 跟随 settings 的界面语言，故区域格式与界面语言可以不同；
    `test-lock.sh` 增加英文场景，`test-ai-protocol.sh` 在同一连接里切换
    settings 后断言英文计划文字。
- **I2.5 九种语言（已完成）**
  - `Language::ALL` 九项；设置语言页改为九行单选，首启向导的 locale
    映射、`environment.d` 的 `LANGUAGE` 优先级和日历/锁屏日期/相对时间
    都按九种语言生成。
  - 201 个现有键全部有七种新增译文；目录测试要求每个键、每种语言非空，
    回退到 English 只作为将来新增键的过渡。
  - 字体沿用交付的 Inter/Noto Sans SC：日文假名、西里尔字母已验证有字形；
    不含韩语（交付无韩文字体，避免 tofu，等设计补字体后再加）。
  - `test-i18n.sh` 增加日语场景，并继续覆盖设置页、启动器、丝带、
    AI/通知/快捷设置、日历和剪贴板的双语截图。
- **I4 第一方应用（已完成 2026-12-06）**
  - Files 74 键、Editor 25 键、Terminal 1 键、Store 49 键、Settings 240 键，
    全部九语言；每个应用启动时读 `settings.json` 的 `language`，并在原有
    mtime 轮询里热更新。窗口标题、侧栏/标签/工具栏、右键菜单、提示、
    空态、状态栏全部走 `aurora-common::i18n_apps`。
  - Store 的目录字段用 `locales`/`LocalizedApp` 按
    `exact locale → language → en → base` 逐字段回退，搜索也匹配译文；
    终端只翻译自己的 chrome，shell 输出与 OSC 标题保持原样。
  - Files 的 Open With 排除文件管理器自身；新建文件夹提示的标题改用
    `PromptName`，不再与预填值重复。状态栏不再拼接半句中文，而是
    「项目/选择/可用空间」四种组合、废纸篓两种组合等独立模板；
    `human_size` 按语言使用逗号小数。
  - Settings 语言页按 `settings.html:366-380 / 425-444` 重做：导航移到
    系统组末项（9/14），`.lang-row` 42 px、1 px 间隔、10 px 内边距、
    8 px 圆角、11/600 本名、8.5 JetBrains Mono BCP、14 px 勾、8 px
    「默认」、9×11 提示条、2 px 焦点环、方向键/Enter；1120×720 画布在
    800×600 窗口内等比缩放。`zh-Hans` 只作显示标签，持久化仍是 `zh-CN`。
- **I5 质量（已完成 2026-12-06）**
  - `AURORA_PSEUDO_LOCALE=en-XA` 是**进程级渲染模式**，在按语言取到文本
    之后再变换；它不是 `Language` 变体，不进 `Language::ALL`，不改变
    `Language::language()`/`index()`。拉丁文本加变音并追加约 40% 的 `·`，
    `{}` 占位符保持原样。
  - 每个 `i18n_apps` 模块都有九语言非空覆盖测试；每个应用新增
    `scripts/test-<app>-i18n.sh`，在参考尺寸下覆盖
    zh-CN/en/de/ru/ja + en-XA。
  - 日期格式按 `localization.md` §5 修正：英文短月与锁屏年份、日文全角
    括号、德文缩写句点、西/葡的 `de`、俄文主格/属格两套。
  - `just check` 通过；受影响场景中 21 个在 root 套件通过；`term` 另以
    非 root 的 `aurora` 用户跑通（root 的 bash 提示符是红色，不含测试要找
    的 `8FC265`，属环境差异）。
  - **已知偏差**：
    - 默认应用页保留功能性 14 行 MIME 表，没有采用交付的 4 行
      「类型/默认应用/操作」+ 应用图标 +「恢复默认」表；后者需要
      Settings 引入图片解码依赖并在 `aurora-apps` 新增 reset API，属于
      独立的 IA/功能改动。
    - 800×600 截图包含合成器 SSD 标题栏，因此不是交付的整窗等比缩放
      基线；页面画布本身已按 zoom 规则缩放且内容完整。
    - `localization.md` §5 写的「周起始日」覆盖项在 `settings.html` 和
      语言页截图里都不存在；shell 继续按语言决定周起始，等设计补行后
      再接，不在语言页自行发明控件。

### 13.3 文件级改动

| 文件 | 改动 |
|---|---|
| `crates/aurora-common/src/i18n.rs`（新） | `Language`、`TextKey`、目录、原子语言、测试 |
| `crates/aurora-common/src/settings.rs` | `language` 字段与默认值 |
| `crates/aurora-common/src/pages.rs` | 语言页元数据；本地化 label/group |
| `crates/aurora-settings/src/{main,layout,widgets}.rs` | 语言页、导航/标题迁移、segmented |
| `crates/aurora-shell/src/main.rs` | I2 表面迁移 |
| `crates/aurora-lock/src/main.rs` | I3 锁屏 |
| `crates/aurora-{files,editor,term,store}` | I4 应用 chrome |
| `crates/aurora-common/src/i18n_apps/`（新） | 按表面的九语言目录：files/editor/term/store/settings |
| `crates/aurora-store`、`aurora-apps` | Store chrome、catalogue 的 locale 回退与译文搜索 |
| `scripts/test-i18n.sh`、`test-{files,editor,term-store,settings}-i18n.sh`、`justfile` | en-XA、九语言截图、just recipe |
| `docs/ui-redesign-plan.md`、`docs/status.md` | 本轮完成记录与已知偏差 |
