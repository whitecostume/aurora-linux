#!/usr/bin/env bash
# Host staging cannot tell whether the Fedora image provides the same shared
# libraries as the build host or whether RPM installed the greeter PAM stack.
set -euo pipefail

image="${AURORA_IMAGE:-ghcr.io/whitecostume/aurora:dev}"
podman run --rm --pull=never --network none --read-only -i \
    --entrypoint /usr/bin/bash "$image" -seu <<'CHECK'
set -o pipefail
bootc --version
for name in aurora-shell aurora-portal aurora-screencast aurora-lock aurora-ime aurora-ai; do
    aurora-appd verify-trust --public-key /etc/aurora/trust.pub --name "$name" \
        --binary "/usr/bin/$name" --manifest "/usr/lib/aurora/trust/$name.trust"
done
rpm -q greetd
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
echo "Fedora image runtime passed: $count executables, login units, greeter account and PAM files"
CHECK
