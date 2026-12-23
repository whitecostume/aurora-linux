#!/usr/bin/env bash
# Build a bootable Aurora installation image.
#
# bootc images are installable from a running system, but a new machine has no
# running system. bootc-image-builder's `--type iso` produces a Fedora
# **Anaconda installer** ISO: `images/install.img` is the Anaconda runtime and
# the Aurora image is the payload in `/container`. This is *not* a live root
# running `resources/systemd/aurora-installer.service`; the custom live medium
# needs a separate live-root build (squashfs + dmsquash-live), or the Anaconda
# flow needs a kickstart that creates the account/session on the target.
#
#   AURORA_IMAGE=ghcr.io/whitecostume/aurora:dev ./scripts/build-iso.sh
#
# Requirements: root, podman (or buildah), bootc-image-builder, a built image,
# and network access. `just image-layout` verifies the pieces that do not need
# a container runtime. bootc-image-builder uses loop devices and the rootful
# /var/lib/containers/storage, so a rootless image must be loaded into rootful
# storage first.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

IMAGE="${AURORA_IMAGE:-ghcr.io/whitecostume/aurora:dev}"
OUT_DIR="${AURORA_ISO_DIR:-$ROOT/out/iso}"
# The upstream image is Fedora-based and carries the fedora-44 osbuild repo
# definitions the Containerfile's base needs. quay.io/centos-bootc/... is the
# CentOS variant; it does not know the Fedora distributions.
BIB="${AURORA_BIB:-ghcr.io/osbuild/bootc-image-builder:latest}"

if [[ "$(id -u)" != 0 ]]; then
    echo "build-iso needs root: bootc-image-builder mounts loop devices and uses" >&2
    echo "/var/lib/containers/storage. Build the image first, then run:" >&2
    echo "  sudo ./scripts/build-iso.sh" >&2
    echo "A rootless image has to be loaded into rootful storage:" >&2
    echo "  podman save -o /tmp/aurora.tar $IMAGE && sudo podman load -i /tmp/aurora.tar" >&2
    exit 1
fi

builder=""
for candidate in podman buildah; do
    if command -v "$candidate" >/dev/null 2>&1; then
        builder="$candidate"
        break
    fi
done
if [[ -z "$builder" ]]; then
    echo "build-iso needs podman or buildah (image-layout does not)" >&2
    exit 1
fi
if ! "$builder" image exists "$IMAGE" >/dev/null 2>&1; then
    echo "the image $IMAGE does not exist in rootful storage; build it first" >&2
    echo "a rootless image can be loaded with:" >&2
    echo "  podman save -o /tmp/aurora.tar $IMAGE && sudo podman load -i /tmp/aurora.tar" >&2
    exit 1
fi

mkdir -p "$OUT_DIR"
# bootc-image-builder's ISO type is an Anaconda installer. Do not enable the
# Aurora installer service here: it would land on the installed system and
# replace the desktop session. The installed system gets its session instance
# from the install flow (currently unresolved for the Anaconda path).
cat >"$OUT_DIR/bib-config.toml" <<'CONFIG'
# Build a bootable installation ISO. The target filesystem is created by
# Anaconda/bootc, so no disk-image types are requested here.
[[customizations.filesystem]]
mountpoint = "/"
minsize = "20 GiB"

[customizations.kernel]
# N4: graphical boot. `rhgb` asks systemd to hand the console to Plymouth,
# `splash` selects it, `plymouth.ignore-serial-consoles` prevents builder-added
# serial consoles from forcing text mode, and `quiet` suppresses kernel logs.
append = "rhgb quiet splash plymouth.ignore-serial-consoles loglevel=3 rd.systemd.show_status=false systemd.show_status=false vt.global_cursor_default=0"
CONFIG

echo "building a live ISO from $IMAGE"
# Use the local bib image when it is present; pulling/updating it is an
# explicit step (`podman pull "$BIB"`). `--pull=newer` would query the registry
# and re-download on every build, which is slow and unnecessary here.
"$builder" run --rm --privileged \
    --pull=missing \
    --security-opt label=type:unconfined_t \
    -v "$OUT_DIR:/output" \
    -v "$OUT_DIR/bib-config.toml:/config.toml:ro" \
    -v /var/lib/containers/storage:/var/lib/containers/storage \
    "$BIB" \
    --type iso \
    --rootfs xfs \
    --config /config.toml \
    "$IMAGE"

ISO="$(find "$OUT_DIR" -maxdepth 2 -name '*.iso' -print -quit)"
if [[ -z "$ISO" ]]; then
    echo "bootc-image-builder produced no ISO in $OUT_DIR" >&2
    exit 1
fi
echo "built $ISO"
echo "write it with: sudo dd if=$ISO of=/dev/sdX bs=8M status=progress oflag=direct"
if command -v cosign >/dev/null 2>&1; then
    echo "remember to sign the image itself: cosign sign --key <key> $IMAGE"
fi
