#!/usr/bin/env bash
# Build a VirtualBox disk (VMDK) and, when VBoxManage is available, an OVA from
# the `virtualbox` image variant, which already carries the Guest Additions.
#
#   AURORA_IMAGE_VARIANT=virtualbox AURORA_IMAGE=localhost/aurora:virtualbox just image
#   sudo AURORA_IMAGE=localhost/aurora:virtualbox ./scripts/build-virtualbox.sh
#
# The disk is a bootc deployment of the image, so `bootc upgrade` keeps
# following the image's own update reference (the `*-virtualbox` channel) and
# the Guest Additions survive updates.
#
# Requirements: root, podman, bootc-image-builder, the image in rootful storage
# (same as build-iso.sh). The OVA step also needs VBoxManage (set
# AURORA_VBOXMANAGE to a path, e.g. VBoxManage.exe on a WSL host); without it
# only the VMDK is written, unless AURORA_VBOX_REQUIRE_OVA=1.
#
# Environment:
#   AURORA_IMAGE              virtualbox-variant image (default localhost/aurora:virtualbox)
#   AURORA_VBOX_DIR           output directory (default out/virtualbox)
#   AURORA_VBOX_USER          account created in the image (default aurora)
#   AURORA_VBOX_PASSWORD      its password; random when unset, written to
#                             <out>/credentials.txt (0600)
#   AURORA_VBOX_DISK_SIZE     virtual disk size (default 27 GiB)
#   AURORA_VBOX_CPUS / AURORA_VBOX_MEMORY_MB   defaults 4 / 6144
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

IMAGE="${AURORA_IMAGE:-localhost/aurora:virtualbox}"
OUT_DIR="${AURORA_VBOX_DIR:-$ROOT/out/virtualbox}"
BIB="${AURORA_BIB:-ghcr.io/osbuild/bootc-image-builder:latest}"
USER_NAME="${AURORA_VBOX_USER:-aurora}"
DISK_SIZE="${AURORA_VBOX_DISK_SIZE:-27 GiB}"
CPUS="${AURORA_VBOX_CPUS:-4}"
MEMORY_MB="${AURORA_VBOX_MEMORY_MB:-6144}"
VBOXMANAGE="${AURORA_VBOXMANAGE:-VBoxManage}"
NAME="${AURORA_VBOX_NAME:-Aurora}"

if [[ ! "$USER_NAME" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]]; then
    echo "AURORA_VBOX_USER is not a valid account name: $USER_NAME" >&2
    exit 2
fi
if [[ "$(id -u)" != 0 ]]; then
    echo "build-virtualbox needs root (loop devices, rootful container storage):" >&2
    echo "  sudo -E ./scripts/build-virtualbox.sh" >&2
    exit 1
fi
command -v podman >/dev/null || { echo "build-virtualbox needs podman" >&2; exit 1; }
command -v openssl >/dev/null || { echo "build-virtualbox needs openssl" >&2; exit 1; }

# Refuse an image without the Guest Additions: a plain image would build fine
# and produce a VM with no clipboard, resizing or time sync.
variant="$(podman image inspect --format '{{index .Labels "org.aurora.image-variant"}}' "$IMAGE" 2>/dev/null)" || {
    echo "the image $IMAGE is not in rootful storage; build it with AURORA_IMAGE_VARIANT=virtualbox" >&2
    echo "  podman save -o /tmp/aurora.tar $IMAGE && sudo podman load -i /tmp/aurora.tar" >&2
    exit 1
}
if [[ "$variant" != virtualbox ]]; then
    echo "$IMAGE is the '$variant' variant; the VirtualBox disk needs AURORA_IMAGE_VARIANT=virtualbox" >&2
    exit 1
fi

mkdir -p "$OUT_DIR"
rm -rf "$OUT_DIR/vmdk"

credentials=""
password="${AURORA_VBOX_PASSWORD:-}"
if [[ -z "$password" ]]; then
    password="$(openssl rand -base64 18)"
    credentials="$OUT_DIR/credentials.txt"
    (umask 077; printf 'user: %s\npassword: %s\n' "$USER_NAME" "$password" > "$credentials")
fi
# The hash, not the password, goes into the builder configuration.
hash="$(printf '%s' "$password" | openssl passwd -6 -stdin)"
unset password

config="$OUT_DIR/bib-config.toml"
(
    umask 077
    cat >"$config" <<CONFIG
[[customizations.user]]
name = "$USER_NAME"
password = "$hash"
groups = ["wheel"]

[[customizations.filesystem]]
mountpoint = "/"
minsize = "$DISK_SIZE"

# bootc-image-builder prepends `console=tty0 console=ttyS0` to vmdk kernel-args;
# without `plymouth.ignore-serial-consoles`, Plymouth detects ttyS0 and forces
# text-only `details` mode instead of rendering the graphical boot splash.
[customizations.kernel]
append = "rhgb quiet splash plymouth.ignore-serial-consoles loglevel=3 rd.systemd.show_status=false systemd.show_status=false vt.global_cursor_default=0"
CONFIG
)
trap 'rm -f -- "$config"' EXIT

# CI isolates the rootful store with CONTAINERS_STORAGE_CONF. libpod records
# its graph and run roots in the database, so bootc-image-builder must see the
# store at the same paths and read the same configuration; mounting the graph
# root at /var/lib/containers/storage fails with "database configuration
# mismatch". bootc-image-builder also checks the fixed default path before
# it reads the configuration, so the graph root is mounted at both.
storage_args=(-v /var/lib/containers/storage:/var/lib/containers/storage)
if [[ -n "${CONTAINERS_STORAGE_CONF:-}" ]]; then
    graph_root="$(podman info --format '{{.Store.GraphRoot}}')"
    run_root="$(podman info --format '{{.Store.RunRoot}}')"
    storage_args=(
        -v "$graph_root:$graph_root"
        -v "$graph_root:/var/lib/containers/storage"
        -v "$run_root:$run_root"
        -v "$CONTAINERS_STORAGE_CONF:$CONTAINERS_STORAGE_CONF:ro"
        -e "CONTAINERS_STORAGE_CONF=$CONTAINERS_STORAGE_CONF"
    )
fi
# A deployed bootc system follows the reference it was built from. Building
# from the local build tag would leave that tag as the update source, which
# aurora-updated rejects (it requires the signed release channel recorded in
# the image). Re-tag the image with that channel and build from the new name.
build_ref="$IMAGE"
update_ref="$(podman image inspect --format '{{with index .Labels "org.aurora.update-ref"}}{{.}}{{end}}' "$IMAGE")"
if [[ -n "$update_ref" ]]; then
    podman tag "$IMAGE" "$update_ref"
    build_ref="$update_ref"
fi
echo "building a VMDK from $IMAGE"
podman run --rm --privileged \
    --pull=missing \
    --security-opt label=type:unconfined_t \
    -v "$OUT_DIR:/output" \
    -v "$config:/config.toml:ro" \
    "${storage_args[@]}" \
    "$BIB" \
    --type vmdk \
    --rootfs xfs \
    --config /config.toml \
    "$build_ref"

vmdk="$(find "$OUT_DIR/vmdk" -maxdepth 1 -name '*.vmdk' -print -quit 2>/dev/null || true)"
[[ -n "$vmdk" ]] || { echo "bootc-image-builder produced no VMDK in $OUT_DIR/vmdk" >&2; exit 1; }
final="$OUT_DIR/aurora-virtualbox.vmdk"
mv -f -- "$vmdk" "$final"
echo "built $final"

# OVA: let VirtualBox write the descriptor so the VM settings (EFI, VMSVGA,
# NAT) match what VirtualBox itself expects. The Aurora compositor needs a
# KMS driver, so the graphics controller must be VMSVGA.
if ! command -v "$VBOXMANAGE" >/dev/null 2>&1; then
    if [[ "${AURORA_VBOX_REQUIRE_OVA:-0}" == 1 ]]; then
        echo "VBoxManage not found; set AURORA_VBOXMANAGE" >&2
        exit 1
    fi
    echo "note: VBoxManage not found, skipping the OVA (the VMDK is complete)" >&2
    [[ -z "$credentials" ]] || echo "login: see $credentials"
    exit 0
fi

native() {
    case "$VBOXMANAGE" in
        *.exe) wslpath -w "$1" ;;
        *) printf '%s\n' "$1" ;;
    esac
}
vbox=("$VBOXMANAGE")
ova="$OUT_DIR/aurora-virtualbox.ova"
rm -f -- "$ova"
vm="$NAME-build-$$"
# bootc-image-builder writes a stream-optimized VMDK, which VirtualBox opens
# read-only. Attach a growable copy instead; it is deleted with the VM and
# the published VMDK stays untouched.
work="$OUT_DIR/work-$$.vmdk"
cleanup_vm() {
    # Detach first: `unregistervm --delete` also deletes attached disks.
    "${vbox[@]}" storageattach "$vm" --storagectl SATA --port 0 --device 0 \
        --medium none >/dev/null 2>&1 || true
    "${vbox[@]}" unregistervm "$vm" --delete >/dev/null 2>&1 || true
    "${vbox[@]}" closemedium disk "$(native "$work")" --delete >/dev/null 2>&1 || true
    rm -f -- "$work"
}
trap 'cleanup_vm; rm -f -- "$config"' EXIT

"${vbox[@]}" clonemedium disk "$(native "$final")" "$(native "$work")" \
    --format VMDK --variant Standard

"${vbox[@]}" createvm --name "$vm" --ostype Fedora_64 --register
"${vbox[@]}" modifyvm "$vm" --firmware efi --cpus "$CPUS" --memory "$MEMORY_MB" \
    --vram 256 --graphicscontroller vmsvga --accelerate3d on \
    --nic1 nat --usb off --clipboard-mode bidirectional \
    --audio-enabled on --audio-driver default --audio-controller hda \
    --audio-codec stac9221 --audio-out on --audio-in off \
    --draganddrop bidirectional --rtcuseutc on
"${vbox[@]}" storagectl "$vm" --name SATA --add sata --controller IntelAhci
"${vbox[@]}" storageattach "$vm" --storagectl SATA --port 0 --device 0 \
    --type hdd --medium "$(native "$work")"
"${vbox[@]}" export "$vm" --output "$(native "$ova")" --ovf20 \
    --vsys 0 --product Aurora --vendor Aurora
echo "built $ova"
[[ -z "$credentials" ]] || echo "login: see $credentials"
