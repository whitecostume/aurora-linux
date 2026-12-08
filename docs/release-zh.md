# Aurora 构建、发布与密钥指南

本篇是 [release.md](release.md) 的中文操作版：三组凭据是什么、换电脑怎么恢复、
怎么编译镜像并发布到仓库、怎么构建 live ISO。命令与脚本一一对应，可以直接复制执行。

当前发布（2026-12-04）：

| 项目 | 值 |
|---|---|
| 镜像 | `ghcr.io/whitecostume/aurora:v1` |
| digest | `sha256:a1500ca6caea2aa920aa18e1834d2c69ce28e0f83f477d97ee30b28937c36f78` |
| 签名 | 同一仓库中的 cosign 签名 artifact |
| live ISO | 3.1 GiB，sha256 `610cfca5692ecbcf1eb339be56bd8cd65bc5932160ea2277c7999f505d56c697`（本地产物，未上传） |
| VM 验收 | BIOS 和 EFI 各从 ISO 安装一次；`check` → `download` → `apply`（v2 测试镜像 `sha256:9bb900eb…`）→ `rollback` 全部通过，SELinux Enforcing、无 failed units |

## 1. 三组凭据

| 文件（`~/.config/aurora-release/`） | 作用 | 对应公钥 | 丢失后果 |
|---|---|---|---|
| `cosign.key`（653 B，加密的 EC P-256 私钥） | 给镜像的 manifest digest 签名 | 仓库 `image/cosign.pub`，镜像内 `/usr/share/aurora/cosign.pub` | 已安装系统只认烧进镜像的公钥，**无法再为它们签新版本** |
| `password`（44 B 随机口令） | 解密 `cosign.key`（`COSIGN_PASSWORD`） | — | 与私钥同等重要 |
| `trust.seed`（64 位十六进制 = 32 字节 Ed25519 种子） | 签 5 个组件的 `<name>.trust`（sha256 + 签名） | 构建时生成 `trust.pub`，烧进镜像 `/etc/aurora/trust.pub` | 可重新生成；新镜像带新公钥，旧系统不受影响 |

当前公钥指纹（公开信息，可用于核对）：

```
cosign.pub sha256 = d15a56b3f1d358a4140f11d0c0703ac1f4630f0137765951785d475f4bcfe031
trust.pub         = cf3b35d53f0e1d9fcbd141ea2c915a603596cd5526b780c6319cdee39b8b599b
```

这三样只在本机，**不在 git、不在镜像、没有上传**。仓库里只有公钥。

## 2. 备份与换电脑恢复

备份包内容（`out/backup/aurora-release-keys-<日期>.zip`，不在仓库里）：

```
cosign.key  password  trust.seed  cosign.pub  trust.pub
restore-keys.sh   README.txt
```

生成方式：`./scripts/make-release-key-backup.sh`（或 `just key-backup`）。脚本从
`~/.config/aurora-release/` 和 `image/aurora-trust/trust.pub` 收集，输出到
`out/backup/`。**zip 本身未加密**，存起来之前请用你自己的密码重新加密
（7z / BitLocker / VeraCrypt / 密码管理器附件），并且口令与私钥分开存放。

换电脑（或重装 WSL）后：

```bash
# 1. 解压备份
unzip aurora-release-keys-20261204.zip
cd aurora-release-keys-20261204

# 2. 一键恢复（写入 ~/.config/aurora-release/，密钥 0600、公钥 0644）
bash restore-keys.sh
# 看到 MATCH：私钥与公钥配对，恢复成功 即完成
```

手动核对（没有 cosign 时先装）：

```bash
ls -l ~/.config/aurora-release          # 私钥/口令/seed 必须是 -rw-------
COSIGN_PASSWORD="$(cat ~/.config/aurora-release/password)" \
    cosign public-key --key ~/.config/aurora-release/cosign.key
# 输出必须与 image/cosign.pub 完全一致
```

不要做：把密钥提交进 git、贴到聊天或 issue、放明文网盘；`password` 和
`cosign.key` 尽量分开放。

## 3. 新机器准备

```bash
# 系统依赖（Ubuntu 24.04 / WSL）
sudo apt install -y podman skopeo unzip python3 build-essential pkg-config \
    libpam0g-dev libclang-dev
./scripts/setup-dev.sh          # 项目自己的开发依赖（Rust 组件、字体、python 模块等）

# cosign：与镜像内保持一致（3.1.6，校验和见发行页 cosign_checksums.txt）
curl -fsSL -o /usr/local/bin/cosign \
    https://github.com/sigstore/cosign/releases/download/v3.1.6/cosign-linux-amd64
sudo chmod 0755 /usr/local/bin/cosign

# ISO 打包工具（构建 live ISO 才需要）
sudo apt install -y grub-pc-bin grub-efi-amd64-bin xorriso squashfs-tools \
    mtools dosfstools
```

登录镜像仓库（需要带 `write:packages` 的 GitHub token）：

```bash
podman login ghcr.io -u whitecostume      # 提示 Password 时粘贴 token
podman login --get-login ghcr.io          # 应输出 whitecostume
```

注意：podman 的凭据默认存在 `$XDG_RUNTIME_DIR/containers/auth.json`，是**会话级**的，
重启或退出登录后要重新 `podman login`。cosign 会复用这份凭据（已实测），不需要再配
docker config。

可选环境变量：

```bash
export CARGO_TARGET_DIR=$HOME/aurora-target        # 构建目录（默认就是仓库内 target/）
export LIBCLANG_PATH=/usr/lib/llvm-18/lib          # bindgen 找不到 clang 时
export AURORA_DNF_MIRROR=https://mirrors.aliyun.com # 下载慢时固定 Fedora 镜像
```

`AURORA_DNF_MIRROR` 只在构建期生效：仓库配置写在 `/etc/aurora-build-repos`，装完即删，
镜像里仍是 Fedora 官方 metalink。

## 4. 编译并发布镜像

`just image --development=true` 构建开发镜像。启动器应用右键菜单显示
「以开发模式打开」，应用的标准输出和标准错误实时显示在 Aurora Terminal
窗口中，应用退出后终端保留。常规构建可使用 `just image --development=false`，
这也是默认值。发布脚本显式使用 `false` 构建，推送前检查镜像的
`org.aurora.development=false` 标签，包括复用现有镜像的 `--no-build` 路径。

```bash
# 发版前先跑测试
just check

# 一条命令：构建 → push → 取 digest → 签名 → 验证 → 写记录
AURORA_RELEASE_IMAGE=ghcr.io/whitecostume/aurora:v2 ./scripts/release.sh --push
```

脚本内部步骤：

1. `scripts/build-image.sh`：按 `image/install-aurora.sh --list` 的清单 `cargo build
   --release`，strip 后放进 `image/aurora/`；
2. 用 `trust.seed` 为 `aurora-shell`、`aurora-portal`、`aurora-screencast`、
   `aurora-lock`、`aurora-ime` 生成 `.trust` 并在构建前自检（没有 seed 会打印
   `note: no trust seed`，这种镜像**不可发布**）；
3. 构建 Flatpak 字体扩展和本地 Flatpak 仓库（离线时降级，只警告）；
4. `podman build -f image/Containerfile .`；
5. `podman push` 后用 `skopeo inspect --format '{{.Digest}}'` 取 **manifest digest**；
6. `cosign sign` 签这个 digest，再用 `image/cosign.pub` `cosign verify`；
7. 写 `out/release/release-<UTC时间>.json`（`image`、`digest`、`signed_with`、
   `recorded_at`，带 `--iso` 时还有 ISO 路径与 sha256）。

发布一个已经构建好、演练过的镜像（不重新编译，digest 不变，已构建的 ISO 继续有效）：

```bash
podman tag localhost:5000/aurora:v7 ghcr.io/whitecostume/aurora:v1
AURORA_RELEASE_IMAGE=ghcr.io/whitecostume/aurora:v1 ./scripts/release.sh --push --no-build
```

本地演练（HTTP registry，仅本机）：

```bash
AURORA_RELEASE_IMAGE=localhost:5000/aurora:rehearsal \
    ./scripts/release.sh --push --insecure --iso
```

`--insecure` 会给 podman/skopeo 加 `--tls-verify=false`、给 cosign 加
`--allow-http-registry --allow-insecure-registry`；**正式发到 ghcr 不要加这个参数**。

发布后的验证：

```bash
# 1. 签名（任何人都能做，私钥不参与）
cosign verify --key image/cosign.pub ghcr.io/whitecostume/aurora:v1

# 2. 镜像内的内容信任（私有包需先 podman login）
podman run --rm ghcr.io/whitecostume/aurora:v1 \
    aurora-appd verify-trust --public-key /etc/aurora/trust.pub \
    --name aurora-shell --binary /usr/bin/aurora-shell \
    --manifest /usr/lib/aurora/trust/aurora-shell.trust
# 对 aurora-portal / aurora-screencast / aurora-lock / aurora-ime 各跑一次
```

包的可见性在 GitHub 网页上改：Profile → Packages → `aurora` → Package settings。
默认 private；改 public 后任何人可拉取并匿名验签，保持 private 则使用者需要
`read:packages` 的 token。

## 5. 构建 live ISO

公开发行版的完整 ISO 由私有发布工作流上传到
`ghcr.io/whitecostume/aurora-iso`。公开仓库的 Release 页面提供版本说明、
按 digest 拉取的 `oras pull` 命令和 `SHA256SUMS.txt`。
本地演练继续使用下面的构建步骤。

前提：root 权限；镜像已经在 **rootful** podman 存储里；装了 `grub-mkrescue`、
`xorriso`、`mksquashfs`、`mtools`、`dosfstools`。

```bash
# 把已发布的镜像放进 root 的 podman 存储
podman save -o /tmp/aurora.tar ghcr.io/whitecostume/aurora:v1
sudo podman load -i /tmp/aurora.tar

# 构建（约 8–15 分钟，产物约 3.1 GiB）
sudo env AURORA_IMAGE=ghcr.io/whitecostume/aurora:v1 ./scripts/build-live-iso.sh
```

输出 `out/iso/aurora-live.iso`，脚本会打印 sha256。也可以让发布脚本一次做完
（自动 `podman save`/`sudo podman load` 再构建）：

```bash
AURORA_RELEASE_IMAGE=ghcr.io/whitecostume/aurora:v2 ./scripts/release.sh --push --iso
```

规则（S18）：**镜像一变就必须重建 ISO**；只有 digest 完全相同时，已构建的 ISO 才能
继续对应这个发布。ISO 不会上传，需要自己保存或分发。

## 6. 常见问题

| 现象 | 原因与处理 |
|---|---|
| `denied: permission_denied` | token 缺 `write:packages`，重新生成 |
| `unauthorized` | 登录过期或用户名不匹配：`podman login --get-login ghcr.io` 后重新登录 |
| 构建卡在下载 | `export AURORA_DNF_MIRROR=https://mirrors.aliyun.com` 后重跑 |
| 签名失败/口令错误 | 检查 `password`；用 `cosign public-key` 自检配对 |
| 构建日志出现 `no trust seed` | 镜像没有内容信任清单，不可发布；恢复 `trust.seed` 后重跑 |
| 私有包别人拉不到 | 改包可见性为 public，或给使用者 `read:packages` token |
| `download` 报 `MANIFEST_UNKNOWN ... /manifests/latest` | v1 的 `aurora-updated` 把 origin 文件名写死成 `.0.origin`；部署序号不是 0 时读不到 origin，退回默认的 `:latest` 去验签（该 tag 不存在）。v1 上临时用 drop-in `Environment=AURORA_IMAGE_REF=<origin>` 后重启服务；源码已按 `deploySerial` 修复，下一次镜像构建带上 |
| dracut 打印 `ERROR: installing '/root'` | 已知现象，不影响 live 模块；`lsinitrd` 能看到 `dmsquash-live-root` |
| 镜像内文件不能写 | 正常：bootc 的 `/usr` 只读，配置改 `/etc` |

## 7. 发布检查清单

- [ ] `just check` 通过
- [ ] `podman login ghcr.io` 有效（`--get-login` 输出正确用户名）
- [ ] `~/.config/aurora-release/` 三件套齐全，`cosign public-key` 与 `image/cosign.pub` 一致
- [ ] `release.sh --push` 完成，记录里的 digest 与 `skopeo inspect` 一致
- [ ] `cosign verify --key image/cosign.pub` 通过
- [ ] 镜像内 5 个组件 `verify-trust` 全部 `trust ok`
- [ ] ISO 从同一个 digest 构建（`--iso` 或先 `podman save`+`load` 再 `build-live-iso.sh`），记下 sha256
- [ ] GitHub 包可见性已确认
- [ ] VM/真机安装 + `aurora-update check/download/apply/rollback` 验收

## 8. 相关文档

- [release.md](release.md)：英文发布手册（凭据、密钥轮换、Do not 列表）
- [status.md](status.md)：每次验收记录（digest、ISO 校验值、环境限制）
- [security-model.md](security-model.md)：二进制内容信任与镜像签名在系统里的作用
