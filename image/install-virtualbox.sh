#!/usr/bin/env bash
# Runs in the Fedora bootc build root (see the `virtualbox` image variant).
#
# Installs the VirtualBox Guest Additions userspace from RPM Fusion. The kernel
# side (vboxguest, vboxsf, vboxvideo) is built into Fedora's kernel, so no
# module is compiled here and nothing has to be rebuilt when the kernel moves.
# RPM Fusion is enabled only for this step: the repository files live in a
# temporary reposdir and never reach the image.
set -euo pipefail
shopt -s nullglob

if [[ "$(rpm -E '%fedora:%{_arch}')" != 44:x86_64 ]]; then
    echo "The VirtualBox variant requires Fedora 44 on x86_64" >&2
    exit 1
fi

kernels=(/usr/lib/modules/*/vmlinuz)
if (( ${#kernels[@]} != 1 )); then
    echo "Expected one kernel in the bootc image" >&2
    exit 1
fi
modules_dir="${kernels[0]%/vmlinuz}"
kver="${modules_dir##*/}"

repos="$(mktemp -d)"
trap 'rm -rf -- "$repos"' EXIT
fedora_repos=/etc/yum.repos.d
if [[ -d /etc/aurora-build-repos ]]; then
    fedora_repos=/etc/aurora-build-repos
fi
cp "$fedora_repos"/*.repo "$repos/"
dnf=(dnf -y --setopt="reposdir=$repos")

# Trust anchor: the RPM Fusion key ships in Fedora's own signed
# distribution-gpg-keys package, so no key is downloaded over the network
# and no checksum has to be guessed.
"${dnf[@]}" install distribution-gpg-keys
key=/usr/share/distribution-gpg-keys/rpmfusion/RPM-GPG-KEY-rpmfusion-free-fedora-44
if [[ ! -s "$key" ]]; then
    echo "distribution-gpg-keys has no RPM Fusion free key for Fedora 44: $key" >&2
    exit 1
fi

rpmfusion=https://download1.rpmfusion.org/free/fedora
for entry in \
    "aurora-rpmfusion-free|$rpmfusion/releases/44/Everything/x86_64/os/" \
    "aurora-rpmfusion-free-updates|$rpmfusion/updates/44/x86_64/"; do
    id="${entry%%|*}"
    printf '[%s]\nname=%s\nbaseurl=%s\nenabled=1\ngpgcheck=1\ngpgkey=file://%s\n' \
        "$id" "$id" "${entry#*|}" "$key" > "$repos/$id.repo"
done

"${dnf[@]}" install virtualbox-guest-additions

# Fail the build rather than ship an image whose "guest additions" are inert.
for binary in VBoxService VBoxClient; do
    command -v "$binary" >/dev/null || {
        echo "virtualbox-guest-additions did not install $binary" >&2
        exit 1
    }
done
depmod -a "$kver"
for module in vboxguest vboxsf vboxvideo; do
    modinfo -k "$kver" "$module" >/dev/null 2>&1 || {
        echo "Kernel $kver has no $module module" >&2
        exit 1
    }
done

# The package's autostart entry runs the X11 helper script VBoxClient-all.
# Under Aurora, aurora-appd would start it inside an app space, where it can
# open neither /dev/vboxuser nor the compositor's data-control global; the
# session's aurora-vboxclient.service user unit runs the Wayland clipboard
# bridge instead. Keep the entry for other desktops, hide it from Aurora.
autostart=/etc/xdg/autostart/vboxclient.desktop
if [[ ! -f "$autostart" ]]; then
    echo "virtualbox-guest-additions no longer ships $autostart; recheck the clipboard wiring" >&2
    exit 1
fi
if grep -q '^NotShowIn=' "$autostart"; then
    sed -i 's/^NotShowIn=\(.*\)$/NotShowIn=\1;Aurora;/; s/;;/;/g' "$autostart"
else
    printf 'NotShowIn=Aurora;\n' >> "$autostart"
fi

# VBoxService provides time sync, host-side shutdown and memory ballooning.
# Enable it explicitly: a bootc image has no preset step on first boot.
systemctl enable vboxservice.service

# The session must be able to load these early for the VMSVGA console and
# Plymouth; vboxvideo is already in the initramfs driver list.
install -d /etc/dracut.conf.d
printf 'add_drivers+=" vboxguest vboxvideo "\n' > /etc/dracut.conf.d/20-aurora-virtualbox.conf

# VirtualBox 7.2 HDA (STAC9221) on Windows WASAPI stalls under PipeWire's ALSA
# timer-based scheduling (tsched): the DMA hw_ptr stays at 0, hanging both pure
# audio streams and browser video synchronized to the audio clock (VB6).
# Period-driven scheduling avoids the stall without affecting non-VirtualBox
# hardware or generic images.
install -d /usr/share/wireplumber/wireplumber.conf.d
cat > /usr/share/wireplumber/wireplumber.conf.d/51-aurora-virtualbox-hda.conf <<'EOF'
monitor.alsa.rules = [
  {
    matches = [
      {
        node.name = "~alsa_output.*"
        alsa.driver_name = "snd_hda_intel"
        cpu.vm.name = "oracle"
      }
    ]
    actions = {
      update-props = {
        api.alsa.disable-tsched = true
      }
    }
  }
]
EOF
chmod 0644 /usr/share/wireplumber/wireplumber.conf.d/51-aurora-virtualbox-hda.conf

# VirtualBox EFI/VMSVGA guests cannot reliably wake from Linux s2idle or ACPI
# suspend through virtual PS/2 input or the ACPI power button; logind reads
# sleep.conf.d before reporting CanSuspend and executing Suspend(), so disabling
# suspend here prevents both manual Sleep and idle auto-suspend from deadlocking
# the VM without affecting bare-metal or generic images.
install -d /usr/lib/systemd/sleep.conf.d
cat > /usr/lib/systemd/sleep.conf.d/51-aurora-virtualbox-no-suspend.conf <<'EOF'
[Sleep]
AllowSuspend=no
EOF
chmod 0644 /usr/lib/systemd/sleep.conf.d/51-aurora-virtualbox-no-suspend.conf

dnf clean all
echo "Installed VirtualBox Guest Additions for $kver"
