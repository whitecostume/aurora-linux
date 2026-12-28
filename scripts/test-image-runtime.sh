#!/usr/bin/env bash
# Host staging cannot tell whether the Fedora image provides the same shared
# libraries as the build host or whether RPM installed the greeter PAM stack.
set -euo pipefail

image="${AURORA_IMAGE:-ghcr.io/whitecostume/aurora:dev}"
# Root can stat private release assets even when the IME cannot open them.
podman run --rm --pull=never --network none --read-only -i --user 65534:65534 \
    --entrypoint /usr/bin/bash "$image" -seu <<'CHECK'
for asset in rime_ice.schema.yaml rime_ice.dict.yaml cn_dicts/base.dict.yaml \
    luna_pinyin.schema.yaml lua/date_translator.lua wanxiang-lts-zh-hans.gram \
    build/default.yaml build/rime_ice.schema.yaml build/rime_ice.prism.bin \
    build/rime_ice.table.bin; do
    path="/usr/share/aurora/rime-data/$asset"
    [[ -s "$path" && -r "$path" ]] || { echo "Missing or unreadable Rime data: $asset" >&2; exit 1; }
done
CHECK

podman run --rm --pull=never --network none --read-only -i \
    --entrypoint /usr/bin/bash "$image" -seu <<'CHECK'
set -o pipefail
bootc --version
for name in aurora-shell aurora-portal aurora-screencast aurora-lock aurora-ime aurora-ime-panel aurora-ai; do
    aurora-appd verify-trust --public-key /etc/aurora/trust.pub --name "$name" \
        --binary "/usr/bin/$name" --manifest "/usr/lib/aurora/trust/$name.trust"
done
rpm -q greetd fcitx5 fcitx5-rime fcitx5-chinese-addons librime-lua librime-octagram librime-tools
rpm -q NetworkManager-wifi bluez pipewire-pulseaudio wireplumber mesa-dri-drivers linux-firmware
rpm -q gvfs gvfs-smb gvfs-fuse udisks2 btrfs-progs
rpm -q cups cups-client cups-pk-helper
systemctl is-enabled cups.socket
for entry in /etc/xdg/autostart/{xdg-user-dirs,geoclue-demo-agent}.desktop; do
    if [[ -f "$entry" ]]; then grep -Eq '^NotShowIn=([^;]+;)*Aurora;' "$entry"; fi
done
for tool in lpstat lpoptions lpadmin cancel lp; do command -v "$tool"; done
for tool in wpctl nmcli bluetoothctl efibootmgr lsblk ssh python3; do
    command -v "$tool"
done
for helper in gvfsd-smb gvfsd-sftp gvfsd-fuse gvfs-udisks2-volume-monitor; do
    test -x "/usr/libexec/$helper" || { echo "missing $helper" >&2; exit 1; }
done
python3 -I -c 'import tarfile, zipfile'
for tool in /usr/sbin/{useradd,usermod,userdel,chpasswd} /usr/bin/{gpasswd,getent}; do
    test -x "$tool"
done
test -s /usr/share/polkit-1/actions/org.aurora.accounts.policy
# The first-run locale is also exported to shells and user services.
locales=$(locale -a)
for name in en_US en_GB zh_CN zh_TW ja_JP it_IT de_DE fr_FR es_ES ru_RU pt_BR; do
    grep -Fqx "$name.utf8" <<<"$locales" || { echo "Missing locale $name" >&2; exit 1; }
done
[[ $(id -u greetd) -ne 0 ]]
for service in greetd greetd-greeter aurora; do
    test -s "/etc/pam.d/$service"
done
for name in greetd systemd-cat logger loginctl flock aurora-greeter aurora-session; do
    test -x "/usr/bin/$name"
done
for vt in {1..5}; do
    test -s "/etc/greetd/aurora-tty$vt.toml"
done
[[ ! -e /etc/greetd/aurora-tty6.toml ]]
systemd-analyze verify --man=no aurora-login@tty1.service aurora-login@tty5.service
manifest=$(/usr/lib/aurora/install-aurora.sh --list-binaries)
test -n "$manifest"
libs=$(/usr/lib/aurora/install-aurora.sh --list-libraries)
test -n "$libs"
while read -r lib; do
    test -s "/usr/lib/aurora/$lib"
    lib_deps=$(ldd -r "/usr/lib/aurora/$lib" 2>&1) || { echo "$lib: $lib_deps" >&2; exit 1; }
    if grep -Eq 'undefined symbol|not found' <<<"$lib_deps"; then
        echo "$lib: $lib_deps" >&2
        exit 1
    fi
done <<<"$libs"
test -s /usr/share/licenses/aurora/LICENSE_SKIA
readelf -d /usr/bin/aurora-shell | grep -q 'Shared library: \[libaurora-skia\.so\.[0-9]\+\]'
readelf -d /usr/bin/aurora-shell | grep -qF 'Library runpath: [$ORIGIN/../lib/aurora]'
count=0
while read -r binary; do
    test -x "/usr/bin/$binary"
    deps=$(ldd "/usr/bin/$binary" 2>&1) || { echo "$binary: $deps" >&2; exit 1; }
    if grep -Fq 'not found' <<<"$deps"; then
        echo "$binary: $deps" >&2
        exit 1
    fi
    ((++count))
done <<<"$manifest"
echo "Fedora image runtime passed: $count executables, shared Skia library, login units, greeter account and PAM files"
CHECK
