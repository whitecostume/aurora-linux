#!/usr/bin/env bash
# Runs in the Fedora bootc build root, whose kernel differs from the host's.
set -euo pipefail
shopt -s nullglob

variant="${1:?specify the NVIDIA image variant}"
if [[ "$(rpm -E '%fedora:%{_arch}')" != 44:x86_64 ]]; then
    echo "NVIDIA package sources require Fedora 44 on x86_64" >&2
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

add_repo() {
    local id="$1" baseurl="$2"
    printf '[%s]\nname=%s\nbaseurl=%s\nenabled=1\ngpgcheck=1\ngpgkey=file://%s/key.pub\n' \
        "$id" "$id" "$baseurl" "$repos" > "$repos/$id.repo"
}

dnf=(dnf -y --setopt="reposdir=$repos")

# Fedora's updates repository can retire the headers before Quay's base
# image is rebuilt. In that case move the kernel and headers together.
kernel_format='%{version}-%{release}.%{arch}'
headers="$("${dnf[@]}" -q repoquery --available --queryformat "$kernel_format" "kernel-devel-$kver")"
if [[ -z "$headers" ]]; then
    headers="$("${dnf[@]}" -q repoquery --available --arch=x86_64 --latest-limit=1 \
        --queryformat "$kernel_format" kernel-devel | sort -u)"
    if [[ ! "$headers" =~ ^[0-9][0-9.a-z_-]*\.fc44\.x86_64$ ]]; then
        echo "Cannot resolve a Fedora 44 kernel with headers: $headers" >&2
        exit 1
    fi
    echo "Headers for $kver have rotated out; using Fedora kernel $headers"
    "${dnf[@]}" install "kernel-$headers" "kernel-devel-$headers"
    old_kernel_packages="$(rpm -qa --qf '%{NAME} %{VERSION}-%{RELEASE}.%{ARCH}\n' | \
        awk -v kver="$kver" '$1 ~ /^kernel(-|$)/ && $2 == kver { print $1 "-" $2 }')"
    if [[ -n "$old_kernel_packages" ]]; then
        mapfile -t old_packages <<< "$old_kernel_packages"
        "${dnf[@]}" remove --no-autoremove "${old_packages[@]}"
    fi
    kver="$headers"
    kernels=(/usr/lib/modules/*/vmlinuz)
    if (( ${#kernels[@]} != 1 )) || [[ "${kernels[0]}" != "/usr/lib/modules/$kver/vmlinuz" ]]; then
        echo "Expected only the new bootc kernel $kver" >&2
        exit 1
    fi
fi

case "$variant" in
    nvidia-580)
        # NVIDIA's Fedora 44 repository starts after R580. RPM Fusion's
        # 580xx packages carry NVIDIA's R580 stack and its proprietary kmod.
        rpmfusion=https://download1.rpmfusion.org/nonfree/fedora
        key_url='https://rpmfusion.org/keys?action=AttachFile&do=get&target=RPM-GPG-KEY-rpmfusion-nonfree-fedora-2020'
        key_sha=7ac65a8dfeced70c8c335862b5f0696d57abac378deda34c4af78cd2220e3de6
        add_repo aurora-rpmfusion-nonfree "$rpmfusion/releases/44/Everything/x86_64/os/"
        add_repo aurora-rpmfusion-nonfree-updates "$rpmfusion/updates/44/x86_64/"
        driver=xorg-x11-drv-nvidia-580xx
        packages=(akmod-nvidia-580xx "$driver" "$driver-cuda" "$driver-power")
        expected_license=NVIDIA
        # A build machine without a Pascal GPU defaults to the open module.
        printf '%%_without_kmod_nvidia_detect 1\n' > /etc/rpm/macros.aurora-nvidia
        ;;
    nvidia-open)
        nvidia=https://developer.download.nvidia.com/compute/cuda/repos/fedora44/x86_64
        key_url="$nvidia/73CD9B30.pub"
        key_sha=9221458f62030a18d5a28eecf44496016ff9c11548492ac2ce428f75c7513cab
        add_repo aurora-nvidia "$nvidia/"
        driver=nvidia-driver
        packages=(nvidia-open kmod-nvidia-open-dkms)
        expected_license='Dual MIT/GPL'
        ;;
    *) echo "Unknown NVIDIA image variant: $variant" >&2; exit 2 ;;
esac

curl -fsSL --retry 3 "$key_url" -o "$repos/key.pub"
printf '%s  %s\n' "$key_sha" "$repos/key.pub" | sha256sum --check
"${dnf[@]}" install "kernel-devel-$kver" "${packages[@]}"
version="$(rpm -q --qf '%{VERSION}' "$driver")"

case "$variant" in
    nvidia-580)
        [[ "$version" == 580.* ]]
        akmods --force --kernels "$kver" --akmod nvidia-580xx
        rm -- /etc/rpm/macros.aurora-nvidia
        systemctl mask akmods.service akmods-shutdown.service
        ;;
    nvidia-open)
        dkms install --force -m nvidia -v "$version" -k "$kver"
        systemctl mask dkms.service
        ;;
esac

depmod -a "$kver"
for module in nvidia nvidia_modeset nvidia_drm nvidia_uvm; do
    module_version="$(modinfo -k "$kver" -F version "$module")"
    vermagic="$(modinfo -k "$kver" -F vermagic "$module")"
    if [[ "$module_version" != "$version" || "${vermagic%% *}" != "$kver" ]]; then
        echo "$module does not match Fedora kernel $kver and NVIDIA userspace $version" >&2
        exit 1
    fi
done
license="$(modinfo -k "$kver" -F license nvidia)"
if [[ "$license" != "$expected_license" ]]; then
    echo "Unexpected NVIDIA module license for $variant: $license (expected $expected_license)" >&2
    exit 1
fi

# Both the bootc deployment and the Live ISO generate their initramfs from
# this root. Keep Nouveau from binding the same device during early boot.
install -d /etc/dracut.conf.d /usr/lib/modprobe.d
# Explicitly include the dependencies so dracut also copies their firmware.
printf 'force_drivers+=" nvidia_drm "\nadd_drivers+=" nvidia nvidia_modeset nvidia_uvm "\nomit_drivers+=" nouveau "\n' \
    > /etc/dracut.conf.d/20-aurora-nvidia.conf
printf 'blacklist nouveau\noptions nvidia_drm modeset=1 fbdev=1\n' \
    > /usr/lib/modprobe.d/90-aurora-nvidia.conf

# Build tools may generate signing keys even though no enrolled key is needed
# to assemble the image. Private keys must never enter an image layer.
rm -rf /var/lib/dkms /var/cache/akmods /etc/pki/akmods/private
dnf clean all
echo "Installed $variant $version for $kver"
