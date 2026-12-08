#!/usr/bin/env bash
# Package the release key material for off-machine storage.
#
# The archive contains the three secrets (cosign.key, its password, trust.seed),
# both public keys, a Chinese README and restore-keys.sh. It is written under
# out/ (gitignored) and is NOT encrypted: encrypt it with your own password
# before storing it anywhere, and keep the password away from the archive.
#
#   ./scripts/make-release-key-backup.sh
#
# Called by `just key-backup`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

KEY_DIR="${AURORA_RELEASE_KEY_DIR:-$HOME/.config/aurora-release}"
STAMP="$(date -u +%Y%m%d)"
NAME="aurora-release-keys-$STAMP"
STAGE="$ROOT/out/backup/$NAME"
TRUST_PUB="$ROOT/image/aurora-trust/trust.pub"

for f in cosign.key password trust.seed cosign.pub; do
    [[ -f "$KEY_DIR/$f" ]] || {
        echo "missing $KEY_DIR/$f (was the key created on this host?)" >&2
        exit 1
    }
done
if [[ ! -f "$TRUST_PUB" ]]; then
    echo "missing $TRUST_PUB: run scripts/build-image.sh once, or extract it from" >&2
    echo "a published image with: podman run --rm IMAGE cat /etc/aurora/trust.pub" >&2
    exit 1
fi

COSIGN_SHA="$(sha256sum "$KEY_DIR/cosign.pub" | cut -d' ' -f1)"
TRUST_HEX="$(tr -d '[:space:]' <"$TRUST_PUB")"

rm -rf "$STAGE"
mkdir -p "$STAGE"
install -m 0600 "$KEY_DIR/cosign.key" "$STAGE/cosign.key"
install -m 0600 "$KEY_DIR/password" "$STAGE/password"
install -m 0600 "$KEY_DIR/trust.seed" "$STAGE/trust.seed"
install -m 0644 "$KEY_DIR/cosign.pub" "$STAGE/cosign.pub"
install -m 0644 "$TRUST_PUB" "$STAGE/trust.pub"

cat >"$STAGE/README.txt" <<DOC
Aurora 发布密钥备份
生成日期：$STAMP
生成主机：$(hostname)

一、文件清单
  cosign.key       EC P-256 私钥（加密），给镜像的 manifest digest 签名
  password         上面私钥的口令（环境变量 COSIGN_PASSWORD 用它）
  trust.seed       Ed25519 32 字节种子（64 位十六进制），签 5 个组件的 .trust
  cosign.pub       镜像签名公钥（与仓库 image/cosign.pub 相同）
  trust.pub        内容信任公钥（构建时会烧进镜像 /etc/aurora/trust.pub）
  restore-keys.sh  在新机器上一键恢复
  README.txt       本文件

二、公钥指纹（用于核对，不是秘密）
  cosign.pub sha256 = $COSIGN_SHA
  trust.pub         = $TRUST_HEX

三、恢复到新机器
  1) 解压本 zip
  2) bash restore-keys.sh
  3) 看到 "MATCH：私钥与公钥配对，恢复成功" 即可

四、安全要求
  - 本 zip 未加密：保存前请用你自己的密码重新加密
    （7z / BitLocker / VeraCrypt / 密码管理器附件）
  - password 最好与 cosign.key 分开存放
  - 不要提交到 git、不要贴到聊天或 issue、不要放明文网盘
  - 仓库里只应该有公钥

五、丢失的后果
  - 丢 cosign.key 或 password：已安装的系统只认镜像里烧入的公钥，
    无法再为它们签新版本（只能重装或走密钥轮换），这是最关键的备份
  - 丢 trust.seed：可以重新生成，新镜像带新的 trust.pub，旧系统不受影响
  - 丢公钥：无影响，仓库和任意镜像里都有
DOC

cat >"$STAGE/restore-keys.sh" <<'SH'
#!/usr/bin/env bash
# Aurora 发布密钥恢复：把本目录的密钥安装到 ~/.config/aurora-release/
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
dir="$HOME/.config/aurora-release"

mkdir -p "$dir"
chmod 700 "$dir"
for f in cosign.key password trust.seed; do
    [[ -f "$here/$f" ]] || {
        echo "缺少 $f" >&2
        exit 1
    }
    install -m 0600 "$here/$f" "$dir/$f"
done
install -m 0644 "$here/cosign.pub" "$dir/cosign.pub"
install -m 0644 "$here/trust.pub" "$dir/trust.pub"

echo "已安装到 $dir："
ls -l "$dir"

if command -v cosign >/dev/null 2>&1; then
    derived="$(COSIGN_PASSWORD="$(cat "$dir/password")" cosign public-key --key "$dir/cosign.key" | tr -d ' \n')"
    expected="$(tr -d ' \n' <"$dir/cosign.pub")"
    if [[ "$derived" == "$expected" ]]; then
        echo "MATCH：私钥与公钥配对，恢复成功"
    else
        echo "MISMATCH：恢复的文件不完整或口令不对" >&2
        exit 1
    fi
else
    echo "提示：未安装 cosign，跳过配对自检；安装后运行："
    echo "  cosign public-key --key $dir/cosign.key"
fi
SH
chmod 0755 "$STAGE/restore-keys.sh"

rm -f "$ROOT/out/backup/$NAME.zip"
python3 -m zipfile -c "$ROOT/out/backup/$NAME.zip" "$STAGE"

echo "=== $ROOT/out/backup/$NAME.zip"
python3 -m zipfile -l "$ROOT/out/backup/$NAME.zip"
sha256sum "$ROOT/out/backup/$NAME.zip"
echo "note: this archive is not encrypted; encrypt it before storing it"