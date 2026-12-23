#!/usr/bin/env bash
# Build the true Aurora live installer ISO.
#
# Unlike bootc-image-builder's `--type iso` (which is an Anaconda installer),
# this builds a live root from the Aurora image: the rootfs becomes
# LiveOS/squashfs.img, `aurora-installer.service` is enabled in
# graphical.target, and /var/lib/aurora-oci (an OCI layout) is the bootc
# install source.
#
# Requires root, podman/skopeo with the image in rootful storage, and
# grub-mkrescue/xorriso/mksquashfs/mtools/dosfstools on the host. The build
# scratch is /tmp/aurora-live and is removed by scripts/clean-build.sh.
#
#   sudo ./scripts/build-live-iso.sh
#   sudo AURORA_IMAGE=ghcr.io/... AURORA_LIVE_BUILD=/tmp/... ./scripts/build-live-iso.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=scripts/lib-image-variant.sh
source "$ROOT/scripts/lib-image-variant.sh"
IMAGE="${AURORA_IMAGE:-ghcr.io/whitecostume/aurora:dev}"
BUILD="${AURORA_LIVE_BUILD:-/tmp/aurora-live}"
OUT_DIR="${AURORA_ISO_DIR:-$ROOT/out/iso}"
LABEL="${AURORA_LIVE_LABEL:-AURORA}"
# A serial console is a debugging aid, not a release feature: it keeps the
# kernel talking to ttyS0, which can steal the console from Plymouth.
if [[ "${AURORA_LIVE_SERIAL_CONSOLE:-0}" == "1" ]]; then
    BOOT_ARGS="console=tty0 console=ttyS0,115200 plymouth.enable=0"
else
    BOOT_ARGS="console=tty0 rhgb quiet splash plymouth.ignore-serial-consoles loglevel=3 rd.systemd.show_status=false systemd.show_status=false vt.global_cursor_default=0"
fi

if [[ "$(id -u)" != 0 ]]; then
    echo "build-live-iso needs root (podman export, chroot and loop mounts)" >&2
    exit 1
fi
for tool in podman skopeo grub-mkrescue xorriso mksquashfs curl mcopy mkfs.vfat; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "missing build tool: $tool" >&2
        echo "install: grub-pc-bin grub-efi-amd64-bin xorriso squashfs-tools mtools dosfstools podman skopeo" >&2
        exit 1
    fi
done
if ! podman image exists "$IMAGE" >/dev/null 2>&1; then
    echo "the image $IMAGE is not in rootful podman storage; build/load it first:" >&2
    echo "  just image" >&2
    echo "  podman save -o /tmp/aurora.tar $IMAGE && sudo podman load -i /tmp/aurora.tar" >&2
    exit 1
fi
release_update_ref="$(podman image inspect --format '{{with index .Labels "org.aurora.update-ref"}}{{.}}{{end}}' "$IMAGE")"
image_variant="$(podman image inspect --format '{{with index .Labels "org.aurora.image-variant"}}{{.}}{{end}}' "$IMAGE")"
TARGET_IMAGE="${AURORA_TARGET_IMGREF:-${release_update_ref:-$IMAGE}}"
if [[ -n "$release_update_ref" && "$TARGET_IMAGE" != "$release_update_ref" ]]; then
    echo "The installer target must match the image update source: $release_update_ref" >&2
    exit 2
fi

# A test build can deliberately omit the repository. A normal installer
# guarantees that its embedded image already has every default deployment.
if [[ "${AURORA_SKIP_FLATPAK_REPO:-0}" != "1" ]] &&
    ! podman run --rm --network none --pull=never --entrypoint /usr/bin/sh "$IMAGE" -c \
        '/usr/bin/aurora-flatpak-preinstall --check'; then
    echo "The image is missing default Flathub deployments. Build the default Flatpak installation first." >&2
    exit 1
fi

umount_live() {
    for dir in "$BUILD/rootfs/run" "$BUILD/rootfs/sys" "$BUILD/rootfs/proc" "$BUILD/rootfs/dev"; do
        mountpoint -q "$dir" 2>/dev/null && umount "$dir" 2>/dev/null || true
    done
}

container=""
iso_tmp=""
cleanup() {
    umount_live
    if [[ -n "$container" ]]; then podman rm -f "$container" >/dev/null || true; fi
    if [[ -n "$iso_tmp" ]]; then rm -f -- "$iso_tmp"; fi
}

rm -rf "$BUILD"
mkdir -p "$BUILD/rootfs" "$BUILD/iso/LiveOS" "$BUILD/iso/images" \
    "$BUILD/iso/boot/grub" "$BUILD/iso/boot/grub2"
trap cleanup EXIT

echo "exporting $IMAGE into $BUILD/rootfs"
container="$(podman create "$IMAGE")"
podman export "$container" | tar -xpf - -C "$BUILD/rootfs"
podman rm -f "$container" >/dev/null
container=""

echo "copying the bootc install payload"
# Ship an unpacked OCI layout, not an archive. `oci-archive:` makes
# containers/image extract the whole image into /var/tmp first, which is the
# live root's RAM-backed overlay and cannot hold a 3 GB image; `oci:` reads
# the blobs in place from the squashfs.
skopeo copy "containers-storage:$IMAGE" "oci:$BUILD/rootfs/var/lib/aurora-oci:$IMAGE"
if [[ "${AURORA_EPHEMERAL_RELEASE:-0}" == 1 ]]; then
    # The extracted root and embedded OCI layout are the only remaining
    # inputs to the live ISO. The job-local image store can be reclaimed.
    podman rmi "$IMAGE"
    df -h -- "$BUILD"
fi

# Live-only wiring: the installed image enables no session, and install-to-disk
# masks the installer on the target. The live root does the opposite.
mkdir -p "$BUILD/rootfs/etc/systemd/system/graphical.target.wants" \
    "$BUILD/rootfs/etc/systemd/system/aurora-installer.service.d"
ln -sfn /usr/lib/systemd/system/aurora-installer.service \
    "$BUILD/rootfs/etc/systemd/system/graphical.target.wants/aurora-installer.service"
cat >"$BUILD/rootfs/etc/systemd/system/aurora-installer.service.d/live.conf" <<EOF
[Service]
Environment=AURORA_SOURCE_IMGREF=oci:/var/lib/aurora-oci:$IMAGE
Environment=AURORA_TARGET_IMGREF=$TARGET_IMAGE
Environment=AURORA_ROOTFS=xfs
# Keep the smaller installer mode for software-rendered guests elsewhere.
ExecStart=
ExecStart=:/usr/bin/sh -c 'mode=1280x800; if [ "\$(systemd-detect-virt --vm)" = oracle ]; then mode=1920x1080; fi; exec /usr/bin/aurora-comp --backend drm --drm-mode "\$mode" --spawn-installer'
EOF
rm -f "$BUILD/rootfs/etc/systemd/system/multi-user.target.wants/aurora-updated.service"
rm -f "$BUILD/rootfs/etc/systemd/system/multi-user.target.wants/aurora-accountsd.service"
# The installer uses its embedded OCI payload. Defer the offline Flatpaks to
# the installed system and avoid shipping a second copy in the live root.
rm -f "$BUILD/rootfs/etc/systemd/system/multi-user.target.wants/aurora-flatpak-preinstall.service"

RELEASE="$(sed -n 's/^VERSION_ID=//p' "$BUILD/rootfs/etc/os-release" | tr -d '"')"
DRACUT_VERSION="$(chroot "$BUILD/rootfs" rpm -q --qf '%{VERSION}-%{RELEASE}' dracut)"
DRACUT_RPM="dracut-live-${DRACUT_VERSION}.x86_64.rpm"
echo "installing $DRACUT_RPM (dmsquash-live)"
if ! curl -fsSL -o "$BUILD/dracut-live.rpm" \
    "https://dl.fedoraproject.org/pub/fedora/linux/updates/${RELEASE}/Everything/x86_64/Packages/d/${DRACUT_RPM}"; then
    curl -fsSL -o "$BUILD/dracut-live.rpm" \
        "https://dl.fedoraproject.org/pub/fedora/linux/releases/${RELEASE}/Everything/x86_64/os/Packages/d/${DRACUT_RPM}"
fi
cp "$BUILD/dracut-live.rpm" "$BUILD/rootfs/tmp/dracut-live.rpm"
# The module only needs the dmsquash scripts; fuse/parted are optional for the
# RAM overlay, so the --nodeps install is intentional.
chroot "$BUILD/rootfs" rpm -i --nodeps /tmp/dracut-live.rpm
rm -f "$BUILD/rootfs/tmp/dracut-live.rpm"

kernels=("$BUILD/rootfs"/usr/lib/modules/*/vmlinuz)
if (( ${#kernels[@]} != 1 )) || [[ ! -f "${kernels[0]}" ]]; then
    echo "Expected one bootable kernel in the Live ISO root" >&2
    exit 1
fi
kernel_dir="${kernels[0]%/vmlinuz}"
KVER="${kernel_dir##*/}"
echo "building the initramfs for $KVER"
mkdir -p "$BUILD/rootfs/boot" "$BUILD/rootfs/run"
mount --bind /dev "$BUILD/rootfs/dev"
mount -t proc proc "$BUILD/rootfs/proc"
mount -t sysfs sys "$BUILD/rootfs/sys"
mount -t tmpfs tmpfs "$BUILD/rootfs/run"
# The release runner's TMPDIR is a host path. Use the live root's scratch
# directory so dracut can resolve it after chroot on the build volume.
TMPDIR=/tmp chroot "$BUILD/rootfs" dracut --force --no-hostonly \
    --add dmsquash-live --kver "$KVER" /boot/initramfs-live.img
if [[ ! -s "$BUILD/rootfs/boot/initramfs-live.img" ]]; then
    echo "dracut did not produce /boot/initramfs-live.img" >&2
    exit 1
fi
if [[ "$image_variant" == nvidia-* ]]; then
    chroot "$BUILD/rootfs" lsinitrd /boot/initramfs-live.img | aurora_check_nvidia_initramfs "$image_variant"
fi
cp "$BUILD/rootfs/boot/initramfs-live.img" "$BUILD/iso/images/initramfs.img"
rm -f "$BUILD/rootfs/boot/initramfs-live.img"
umount_live
cp "$BUILD/rootfs/usr/lib/modules/$KVER/vmlinuz" "$BUILD/iso/images/vmlinuz"

# Keep the squashfs small: no dnf caches or transient logs.
rm -rf "$BUILD/rootfs/var/cache/dnf" "$BUILD/rootfs/var/cache/yum" \
    "$BUILD/rootfs/var/tmp"/* "$BUILD/rootfs/tmp"/* 2>/dev/null || true

echo "building LiveOS/squashfs.img"
mksquashfs "$BUILD/rootfs" "$BUILD/iso/LiveOS/squashfs.img" \
    -comp zstd -noappend -quiet -e usr/share/aurora/flatpak-repo var/lib/flatpak
if [[ "${AURORA_EPHEMERAL_RELEASE:-0}" == 1 ]]; then
    # Release the uncompressed tree before allocating the final ISO.
    rm -rf --one-file-system -- "$BUILD/rootfs"
    df -h -- "$BUILD"
fi

cat >"$BUILD/iso/boot/grub/grub.cfg" <<EOF
set timeout_style=hidden
set timeout=2
set default=0
# Keep a graphics framebuffer available across the GRUB to Linux handoff.
if loadfont /boot/grub/fonts/unicode.pf2; then
    insmod all_video
    insmod gfxterm
    if terminal_output gfxterm; then
        set gfxpayload=keep
    fi
fi
menuentry 'Aurora Live Installer' {
    # SELinux stays enabled in permissive mode. With selinux=0 the kernel does
    # not register the security.selinux xattr handler, so the installer cannot
    # label the account files it writes to the target; the installed system
    # then fails in enforcing mode (dbus-broker cannot read /etc/passwd).
    #
    linux /images/vmlinuz root=live:CDLABEL=$LABEL rd.live.image rd.live.overlay.overlayfs=1 enforcing=0 $BOOT_ARGS
    initrd /images/initramfs.img
}
EOF
cp "$BUILD/iso/boot/grub/grub.cfg" "$BUILD/iso/boot/grub2/grub.cfg"

echo "assembling the ISO"
# The live filesystem can exceed the ISO 9660 level 1/2 single-file limit.
mkdir -p "$OUT_DIR"
iso_tmp="$(mktemp "$OUT_DIR/.aurora-live.XXXXXX")"
grub-mkrescue -o "$iso_tmp" -iso-level 3 "$BUILD/iso" -- -volid "$LABEL"
chmod 0644 "$iso_tmp"
mv -f -- "$iso_tmp" "$OUT_DIR/aurora-live.iso"
iso_tmp=""
sha256sum "$OUT_DIR/aurora-live.iso"
ls -lh "$OUT_DIR/aurora-live.iso"
echo "built $OUT_DIR/aurora-live.iso"
echo "free the scratch with: $ROOT/scripts/clean-build.sh"
