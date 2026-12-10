# Aurora 开发计划

### 2026-12-08 第三阶段

- 继续开发独立日历、无障碍、多屏与视觉保真。第二阶段继续暂停。
- 双屏行为已确认：每屏都有丝带和 Dock，窗口可拖到另一屏，全屏控制条在窗口所在的屏幕。
- 独立日历原生实现已落地。无障碍的界面规范、交互原型和截图已在设计仓库交付，
  系统级实现与多屏的剩余范围见 `docs/ui-redesign-plan.md`。
- 独立日历、丝带日历、剪贴板历史、启动器与统一搜索、快捷设置、通知中心、智能中心 AI 面板、
  锁屏及设置的「显示」「语言」已补齐大字号和键盘场景。接下来覆盖其余设置页和第一方应用。

### 2026-12-08 桌面交互收尾

- 启动本轮第一阶段：Alt+Tab 窗口切换、剪贴板历史恢复和现有桌面交互回归。
- 暂停本轮第二阶段的大模型接入与多轮对话开发。
- Alt+Tab 与剪贴板的设计和 PNG 基准已交付到 `Aurora_Design/aurora-studio/screens/desktop-overlays/`。
  实现与场景验收见 `docs/ui-redesign-plan.md` 顶部记录。

### 2026-12-07 AppImage 安装器

用户授权后已在设计仓库补齐八状态、深浅主题及变体，并实现原生确认、替换、进度、
成功/失败和取消流程。文件管理器双击接入固定系统安装器，解析 Type 2 数据时不运行下载文件。
安装任务在私有临时目录准备，取消或失败保留旧版本；应用启动继续经过 appd。
具体状态和验收记录见 `docs/status.md` 与 `docs/ui-redesign-plan.md` 顶部。

> 状态：已确认（2026-12-03）——第 5 节的四个问题均已答复，见第 0 节。
>
> 来源：新增需求 + `docs/status.md` 的全部遗留项 + `docs/security-model.md`
> 的 planned 项 + `README.md` 中的性能/测试缺口。

## 0. 已确认决策

1. **默认 Flatpak 应用进镜像的方式**：镜像内置本地 Flatpak 仓库，预置
   Chromium + 四个默认应用，首启离线 `preinstall`；镜像约 +1.5GB。
2. **默认文本编辑器**：原生 `aurora-editor`（系统级、可控），不把 Flatpak
   编辑器作为默认。
3. **开机锁屏**：先做单用户锁屏（当前会话用户），多用户 greeter 留到
   post-1.0。
4. **电源**：1.0 只做睡眠（logind `Suspend`）；休眠（hibernate）因需要
   swap ≥ RAM，移到 post-1.0。
5. **Vulkan**：先做 3–5 天可行性 spike，再决定是否投入 4–8 周实现；不预先
   承诺。
6. **商店配置**：仓库内 `store/index.json` + GitHub raw，设置里可覆盖
   URL；安装走 Flathub。
7. **计划确认**：P0–P7 的顺序、范围与工期按本文档执行（2026-12-03 确认）。
8. **公开发布**：签名镜像使用公共 registry `ghcr.io/whitecostume/aurora`。
9. **1.0 边界**：portal v2（S13/S15/S20）、多用户 greeter（S7）、休眠、
   per-plane scan-out/多 GPU（D7）统一放到 post-1.0（P7），不阻塞 1.0。
10. **验证硬件**：目前没有真机（Intel/AMD GPU、触摸板、Wi-Fi/蓝牙）。
    P6 的硬件项按"代码完成、待硬件验收"处理，不以真机结果阻塞发布；
    相关测试脚本保持可在有硬件时直接运行。

## 1. 完整待办总表

### 1.1 新增功能（N）

| ID | 需求 | 阶段 |
|---|---|---|
| N1 | 开机进入单用户锁屏，PAM 解锁后再起 Shell；首启向导排在首次解锁后 | P0 |
| N2 | 电源菜单：锁屏/重启/关机/睡眠（不含休眠） | P0 |
| N3 | 安装器去掉标题栏与关闭按钮，全屏/kiosk，忽略 close 请求 | P0 |
| N4 | Plymouth 开机/关机图形画面，隐藏 systemd 命令行；发布 ISO 去掉 `console=ttyS0` | P0 |
| N5 | 共享输入框组件：闪烁光标、鼠标/Shift 选区、Ctrl+C/X/V | P0 |
| N6 | 应用列表（Launchpad 式全屏网格）：系统 + Flatpak + AppImage，图标/搜索/分页 | P1 |
| N7 | 镜像内置本地 Flatpak 仓库：Chromium + Loupe（图）+ Showtime（视频）+ Decibels（音频）+ TextEditor（文本），首启离线 preinstall | P1 |
| N8 | 原生 `aurora-editor`：打开/保存/另存/撤销/查找/光标选区，注册 `text/plain` | P1 |
| N9 | 默认文件打开方式 + Open With + 无默认应用弹窗；双击带文件路径启动（Flatpak 用 `--file-forwarding`） | P1 |
| N10 | Flatpak 安装器：双击 `.flatpakref`/`.flatpak`，显示名称/图标/权限/进度 | P1 |
| N11 | AppImage 安装器：复制到 `~/.local/share/aurora/appimages`，提取 icon/appname，清单合并进应用列表，`--appimage-extract-and-run` 运行 | P1 |
| N12 | 文件管理器 Win11 化：侧栏/面包屑/前进后退、列表/网格、右键菜单、复制剪切粘贴、重命名/删除/新建/多选/搜索/缩略图/拖放 | P2 |
| N13 | 网络设置 + Wi-Fi（扫描/连接/保存/断开）+ 面板网络状态 | P3 |
| N14 | 蓝牙设置（适配器/扫描/配对/连接）+ 面板状态（仅检测到适配器时显示） | P3 |
| N15 | 鼠标灵敏度/加速设置，libinput 实时生效并持久化 | P3 |
| N16 | 电源设置（仅睡眠）：显示器关闭时间、自动睡眠、阻止睡眠；无 hibernate/swapfile | P3 |
| N17 | 应用商店：精选/分类/搜索/详情/安装/卸载；`store/index.json` 从 GitHub raw 拉取，可配置 URL；系统更新跳转现有 Updates | P4 |
| N18 | Vulkan 可行性 spike（Smithay 0.7 只有底层 instance/device，无渲染器），产出结论后再决定是否投入 | P5 |

### 1.2 `status.md` 遗留项（S）

| ID | 遗留项 | 处理阶段 |
|---|---|---|
| S1 | 锁屏每次重绘分配 SlotPool buffer | P6（低优先优化） |
| S2 | 锁屏测试依赖 headless 帧时序 | P6（测试硬化） |
| S3 | 会话恢复只发一次 configure | P6（低优先） |
| S4 | 集成测试默认假设 accent 颜色 | P6（测试隔离） |
| S5 | `/mnt/c` 构建慢 | P6（构建环境/CI） |
| S6 | btrfs `subvol=root` 布局未端到端验证 | P6（安装器测试） |
| S7 | 单席位 `TTYPath=/dev/tty1`，无多用户图形登录 | P7（post-1.0） |
| S8 | 安装器密码 `String` 未 zeroize | P0（顺手修） |
| S9 | 触摸板手势需真实硬件验证 | P6（硬件） |
| S10 | cgroup identity 需真实 systemd 主机验证 | P6（硬件/真机） |
| S11 | Flatpak root 更新路径（system + runuser）需真机验证 | P6（真机） |
| S12 | Flatpak 更新计数只用缓存元数据，Check 不联网 | P4（商店负责刷新元数据） |
| S13 | RemoteDesktop v1 缺 touch/绝对指针/keysym/EIS | P7（portal v2） |
| S14 | RD 前端测试依赖 python3-dbus/PyGObject | P6（测试依赖） |
| S15 | Clipboard 单 owner、无 FileTransfer、10s 超时 | P7（portal v2） |
| S16 | 签名更新仅在 EFI/local HTTP 验证；BIOS 仅测试路径 | P6（发布验证/BIOS 矩阵） |
| S17 | origin 查找依赖 bootc JSON schema；异常回退需 `AURORA_IMAGE_REF` | P6（兜底/文档） |
| S18 | 验收用 live ISO 早于最终 image，需用最终 v1 重建 | P6（发布产物） |
| S19 | `bootc status` 可能返回合成 `ghcr.io/<machine-id>` 引用 | 已文档化，无需改码 |
| S20 | ScreenCast v1 单输出/隐藏光标/30fps/shm/无窗口区域/音频 | P7（portal v2） |
| S21 | fcitx5 输入法开箱配置

### 1.3 安全模型 planned（X）

| ID | 事项 | 阶段 |
|---|---|---|
| X1 | 镜像路径之外的 admin-only policy 目录、防篡改审计转发 | P6 |
| X2 | 可信二进制签名校验（当前仅路径 + cgroup） | P6 |
| X3 | App OOM +500、compositor -900、剩余 global 的 cgroup 过滤、io_uring/userfaultfd seccomp 收紧 | P6 |
| X4 | fcitx5 会话监督单元 + 引擎签名策略 | P6 |
| X5 | `bootc upgrade --check` 退出码契约在固定 bootc 版本上验证 | P6 |

### 1.4 性能、里程碑与测试缺口（D）

| ID | 事项 | 阶段 |
|---|---|---|
| D1 | 1% idle CPU 目标：damage-driven 帧调度（当前每 60Hz 都提交） | P6 |
| D2 | 真机性能目标：120Hz p95 8.3ms / <1% idle / <300MB | P6（硬件） |
| D3 | M6/M7 缺口：公开发布的签名镜像 + 公共 registry | P6（发布） |
| D4 | 硬件/render-node 启动测试（DRM 真机） | P6（硬件） |
| D5 | XWayland polish | P6 |
| D6 | ~~未跑测试~~ 已在本机跑通（`ime-fcitx`、`settings-live`、`settings-policy`、`save-file`、`doc-lifecycle`、`capability-gate`）；`drm-host`/`vm-drm*` 仍需真实 GPU 或 QEMU | P6 |
| D7 | per-plane scan-out、多 GPU | P7（硬件） |
| D8 | Flatpak runtime 字体注入 | P1（默认 Flatpak 应用依赖） |
| D9 | CI/构建脚本/发布流水线 | P6 |

> 休眠（hibernate）按已确认决策移到 P7/post-1.0；1.0 只做 sleep。

## 2. 阶段计划

### P0 — 体验底座（约 2 周）

- N1 单用户开机锁屏（复用 `aurora-lock`，新增 `--spawn-lock` 启动模式）
- N2 电源菜单（Lock/Restart/Shut down/Sleep，logind D-Bus）
- N3 安装器去装饰/全屏
- N4 Plymouth + Aurora 主题 + `rhgb quiet splash`；发布 ISO 去串口 console
- N5 `TextInput` 共享组件（闪烁/选区/复制粘贴），替换安装器/首启/设置输入框
- S8 密码 zeroize

**验收**：重启→锁屏→解锁→桌面；电源项可用；安装器无关闭按钮；开关机无
命令行；所有输入框光标闪烁、可选中复制。

### P1 — 应用生态（约 5 周）

- 新 crate `aurora-apps`：系统/Flatpak/AppImage 统一注册表、图标、MIME、启动
- N6 应用列表（Launchpad）
- N7 本地 Flatpak 仓库构建脚本 + `aurora-local` remote + `preinstall.d`
  （Chromium + 4 应用 + 共享 runtime，镜像约 +1.5GB）
- N8 原生编辑器
- N9 默认打开方式/Open With/无应用弹窗
- N10 Flatpak 安装器
- N11 AppImage 安装器
- D8 Flatpak 字体注入

**验收**：新装机离线可用 Chromium 与四个默认应用；Launcher 显示全部应用
图标并可启动；双击各类文件打开正确应用；无默认应用弹窗；AppImage 安装后
出现在应用列表且图标/名称正确。

### P2 — 文件管理器（约 3 周）

- 导航：侧栏（主目录/桌面/文档/下载/图片/音乐/视频/回收站/磁盘）、前进
  后退上级、面包屑
- 视图：列表/网格、排序、状态栏、缩略图/文件类型图标
- 操作：右键菜单、Ctrl+C/X/V、F2、Delete、新建文件夹、多选（Ctrl/Shift）、
  拖放、回收站、属性
- 打开：双击默认应用、Open With、搜索
- S1 锁屏 buffer 复用（顺手）

**验收**：Win11 常用操作全覆盖；跨目录复制/剪切/粘贴；删除进回收站；
默认应用打开正确。

### P3 — 设置与硬件（约 4 周）

- N13 NetworkManager D-Bus：有线/Wi-Fi 扫描/连接/保存/断开；面板状态
- N14 BlueZ：适配器开关/扫描/配对/连接/已配对；面板状态（有适配器才显示）
- N15 鼠标灵敏度/加速（Settings + libinput 实时）
- N16 电源（仅睡眠）：显示器关闭、自动睡眠、阻止睡眠
- 默认应用页（N9 的设置入口）
- 镜像补包：`bluez`、`wpa_supplicant`、`wireless-regdb`、`linux-firmware`
  （如缺）、`plymouth`、`squashfs-tools` 等

**验收**：VM/真机 Wi-Fi 连接、蓝牙耳机配对；鼠标滑杆即时生效；睡眠/唤醒
正常；面板状态实时。

### P4 — 应用商店（约 3 周）

- `store/index.json`（本仓库，GitHub raw）；设置可覆盖 URL；镜像内置同一份，
  断网或仓库不可读时兜底
- 商店 UI：精选/分类/搜索/详情/安装/卸载/已安装，并显示安装作用域
- 安装走 `flatpak --user install -y --noninteractive flathub <id>`：系统级
  安装要 polkit agent，而会话里没有；默认应用仍由镜像本地仓库装成系统级
- 启动时补 Flathub 用户 remote 并刷新 appstream（S12）；系统更新跳转 Updates
- 失败降级/缓存/离线提示

**验收**：从商店安装/卸载（真实 Flathub）；断网有提示；改配置无需改代码。

### P5 — Vulkan spike（约 1 周，决策点）

- 评估 Smithay 0.7 + ash 在 DRM/GBM 上实现 Vulkan 渲染与 scan-out 的可行性
- 评估把 `GlesRenderer` 抽象为 `Renderer` trait 的改动量
- 产出：结论 + 工期 + 是否继续；**不预先承诺 4–8 周实现**
- 短期先做“渲染后端选择/失败诊断”框架，GLES 为主

### P6 — 发布与硬化（约 4–6 周）

- D3 公开发布签名镜像（公共 registry + 文档 + 发布脚本）
- S18 用最终 image 重建 live ISO；S6 btrfs 安装测试；S16 BIOS/EFI 升级矩阵
- D4/D2/S9/S10/S11 真机/硬件验证（DRM、性能、触摸板、cgroup、Flatpak root）
- D1 damage-driven 帧调度；D5 XWayland polish；D6 测试补齐
- X1–X5 安全硬化；S2/S3/S4/S5/S14/S17 测试与构建整理；D9 CI
- polkit 认证代理：会话级 `aurora-polkit-agent` + setuid helper，GUI 的
  系统更新/系统级安装可以真正完成认证（Flatpak 安装器本身已改为用户作用域）

### P7 — Post-1.0（不阻塞 1.0）

- S7 多用户 greeter；S13/S15/S20 portal v2（RD touch/绝对/EIS、
  Clipboard FileTransfer、ScreenCast 多屏/窗口/区域/音频/DMA-BUF）
- 休眠（swapfile）
- D7 per-plane scan-out/多 GPU
- Vulkan 实现（若 P5 结论为可行）

## 3. 排期与里程碑

| 里程碑 | 内容 | 预计 |
|---|---|---|
| MVP | P0 + P1 | 约 7 周 |
| 1.0 可用 | P0–P4 + P6 核心 | 约 21–23 周 |
| Vulkan | P5 spike 1 周；实现另计 4–8 周 | 决策后 |
| Post-1.0 | P7 | 另排 |

建议每阶段结束做一次 EFI VM 安装/升级回归；P1 结束做一次带默认 Flatpak
应用的完整 ISO 验收。

## 4. 风险与依赖

1. **Vulkan**：Smithay 0.7 没有现成 Vulkan 渲染器，当前 8000+ 行代码强绑定
   `GlesRenderer`；spike 结论可能是不建议做，或需要 4–8 周重构。
2. **本地 Flatpak 仓库**：镜像 +~1.5GB；需要新增构建脚本与 `preinstall`
   首次启动服务；Chromium/Flatpak runtime 的构建机网络与磁盘要预留。
3. **Wi-Fi/蓝牙**：需要镜像补 firmware/bluez/wpa_supplicant/rfkill，且最终
   验收依赖真机无线/蓝牙硬件；VM 只能验证 USB 直通或模拟。
4. **单用户锁屏**：会话进程在解锁前已以该用户运行；这是“防旁路操作”的
   锁屏，不是多用户登录隔离；多用户 greeter 放 P7。
5. **公开发布镜像**：registry 已定为 `ghcr.io/whitecostume/aurora`；签名
   密钥的生成与保管流程在 P6/D3 落地时补齐。
6. **P6 硬件项**：当前无真机。DRM 真机、触摸板、120Hz 性能目标、cgroup
   身份与 Wi-Fi/蓝牙验收标记为“代码完成、待硬件验收”，不阻塞发布；
   `scripts/check-drm-host.sh`、`test-touchpad-gestures.sh` 等在有硬件时
   可直接运行。

## 5. 已答复事项（2026-12-03）

1. P0–P7 的顺序、范围和工期：**确认**，按本文档执行。
2. 公开发布 registry：**`ghcr.io/whitecostume/aurora`**。
3. 1.0 边界：portal v2、多用户 greeter、休眠、per-plane scan-out 放
   post-1.0（P7）：**同意**。
4. P6 真机验证：**目前没有真机**；相关项标记为“代码完成、待硬件验收”。
