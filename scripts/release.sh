#!/usr/bin/env bash
# Build, sign, verify and publish the Aurora bootc image, and optionally
# rebuild the live installation ISO from the published digest.
#
# This is the release entry point. It never invents credentials: log in to the
# target registry first (`podman login ghcr.io`), and keep the cosign private
# key outside the repository (the default is
# `~/.config/aurora-release/cosign.key` with a `password` file next to it).
#
#   AURORA_RELEASE_IMAGE=ghcr.io/whitecostume/aurora:v1 ./scripts/release.sh --push
#   AURORA_RELEASE_IMAGE=localhost:5000/aurora:rehearsal ./scripts/release.sh \
#       --push --insecure --iso
#
# Options:
#   --push       push the image before signing. The digest is only stable once
#                it is in a registry; signing the local config id would not
#                verify for anyone pulling the tag.
#   --no-build   publish the image already in local storage instead of
#                rebuilding it. Pushing the same manifest keeps its digest, so
#                an ISO built from it stays valid (S18).
#   --insecure   plain-HTTP registry (local rehearsal): podman --tls-verify=false
#                and the matching cosign allow flags.
#   --iso        rebuild the live ISO from the pushed image (needs root; the
#                image is copied into rootful podman storage first).
#   --vbox       build the VirtualBox VMDK/OVA instead (needs the virtualbox
#                variant, root and VBoxManage; see build-virtualbox.sh).
#   --record DIR write a JSON record (tag, digest, time, ISO sha256) to DIR;
#                defaults to out/release.
#   --channel latest|beta sets the release track. Beta builds enable the
#                development-image feature. The signature and update source
#                use the driver's channel on that track.
#
# Environment:
#   AURORA_RELEASE_IMAGE  image reference to build (default ghcr.io/.../aurora:dev)
#   AURORA_IMAGE_VARIANT  generic (default), nvidia-580, or nvidia-open
#   AURORA_COSIGN_KEY     private key (default ~/.config/aurora-release/cosign.key)
#   AURORA_COSIGN_PUB     public key to verify with (default image/cosign.pub)
#   AURORA_COSIGN_PASSWORD_FILE  password file (default <key dir>/password)
#   AURORA_TARGET_IMGREF         registry channel installed by the live ISO
set -euo pipefail
# A silent abort is the worst failure mode for a release: say where it died.
trap 'echo "release.sh failed at line $LINENO" >&2' ERR

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# shellcheck source=scripts/lib-image-variant.sh
source "$ROOT/scripts/lib-image-variant.sh"
variant="${AURORA_IMAGE_VARIANT:-generic}"
aurora_image_variant_valid "$variant"

IMAGE="${AURORA_RELEASE_IMAGE:-${AURORA_IMAGE:-ghcr.io/whitecostume/aurora:dev}}"
repository="${IMAGE%@*}"
if [[ "${repository##*/}" == *:* ]]; then
    repository="${repository%:*}"
fi
KEY="${AURORA_COSIGN_KEY:-$HOME/.config/aurora-release/cosign.key}"
PUBKEY="${AURORA_COSIGN_PUB:-$ROOT/image/cosign.pub}"
PASSWORD_FILE="${AURORA_COSIGN_PASSWORD_FILE:-$(dirname "$KEY")/password}"

PUSH=0
INSECURE=0
ISO=0
VBOX=0
NOBUILD=0
channel=""
RECORD_DIR="$ROOT/out/release"

while (( $# > 0 )); do
    case "$1" in
    --push) PUSH=1 ;;
    --insecure) INSECURE=1 ;;
    --iso) ISO=1 ;;
    --vbox) VBOX=1 ;;
    --no-build) NOBUILD=1 ;;
    --channel)
        channel="${2:?--channel needs latest or beta}"
        shift
        ;;
    --record)
        RECORD_DIR="${2:?--record needs a directory}"
        shift
        ;;
    -h | --help)
        sed -e '1d' -e '/^set -euo pipefail/,$d' -e 's/^# \{0,1\}//' "${BASH_SOURCE[0]}"
        exit 0
        ;;
    *)
        echo "unknown argument: $1" >&2
        exit 2
        ;;
    esac
    shift
done

development=false
update_ref=""
target_ref="${AURORA_TARGET_IMGREF:-$IMAGE}"
channel_flags=()
case "$channel" in
    '') ;;
    latest|beta)
        if [[ "$channel" == beta ]]; then development=true; fi
        channel="$(aurora_image_channel "$channel" "$variant")"
        update_ref="$repository:$channel"
        target_ref="${AURORA_TARGET_IMGREF:-$update_ref}"
        if [[ "$target_ref" != "$update_ref" ]]; then
            echo "The installer target must match $update_ref" >&2
            exit 2
        fi
        channel_flags=(-a "org.aurora.update-channel=$channel")
        ;;
    *) echo "Unknown update channel: $channel" >&2; exit 2 ;;
esac

for tool in podman skopeo; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "release needs $tool" >&2
        exit 1
    }
done
if (( ! PUSH )); then
    echo "release signs the digest of a pushed image; pass --push" >&2
    echo "(build only: run scripts/build-image.sh directly)" >&2
    exit 2
fi
[[ -f "$KEY" ]] || {
    echo "no cosign private key at $KEY (set AURORA_COSIGN_KEY)" >&2
    exit 1
}
[[ -f "$PASSWORD_FILE" ]] || {
    echo "no key password file at $PASSWORD_FILE (set AURORA_COSIGN_PASSWORD_FILE)" >&2
    exit 1
}
[[ -f "$PUBKEY" ]] || {
    echo "no public key at $PUBKEY (set AURORA_COSIGN_PUB)" >&2
    exit 1
}

cosign_flags=()
registry_flags=()
if (( INSECURE )); then
    cosign_flags+=(--allow-http-registry --allow-insecure-registry)
    registry_flags+=(--tls-verify=false)
fi

echo "=== build $IMAGE ==="
if (( NOBUILD )); then
    # Publish the artifact that was rehearsed: pushing the same manifest keeps
    # its digest, so an ISO already built from it stays valid (S18).
    podman image exists "$IMAGE" || {
        echo "no local image $IMAGE; drop --no-build to build it" >&2
        exit 1
    }
    echo "using the image already in local storage"
else
    AURORA_IMAGE="$IMAGE" AURORA_RELEASE_UPDATE_REF="$update_ref" \
        "$ROOT/scripts/build-image.sh" "--development=$development"
fi
image_variant="$(podman image inspect --format '{{with index .Labels "org.aurora.image-variant"}}{{.}}{{end}}' "$IMAGE")"
if [[ "${image_variant:-generic}" != "$variant" ]]; then
    echo "release requires org.aurora.image-variant=$variant on $IMAGE" >&2
    exit 1
fi
mode="$(podman image inspect --format '{{index .Labels "org.aurora.development"}}' "$IMAGE")"
if [[ "$mode" != "$development" ]]; then
    echo "release requires org.aurora.development=$development on $IMAGE" >&2
    exit 1
fi
if [[ -n "$update_ref" && "$(podman image inspect --format '{{index .Labels "org.aurora.update-ref"}}' "$IMAGE")" != "$update_ref" ]]; then
    echo "release requires org.aurora.update-ref=$update_ref on $IMAGE" >&2
    exit 1
fi

echo "=== push $IMAGE ==="
podman push "${registry_flags[@]}" "$IMAGE"
# Ask skopeo for the digest directly. Piping a full `inspect` through
# `sed | head -1` closes the pipe early; with pipefail that SIGPIPE (141)
# aborted the script silently right after a successful push.
digest="$(skopeo inspect "${registry_flags[@]}" --format '{{.Digest}}' "docker://$IMAGE")"
[[ "$digest" == sha256:* ]] || {
    echo "could not resolve the manifest digest of $IMAGE (got '$digest')" >&2
    exit 1
}
reference="$repository@$digest"
echo "digest: $digest"

echo "=== sign ==="
COSIGN_PASSWORD="$(cat "$PASSWORD_FILE")" \
    cosign sign --yes "${cosign_flags[@]}" "${channel_flags[@]}" --key "$KEY" "$reference"

echo "=== verify ==="
cosign verify "${cosign_flags[@]}" "${channel_flags[@]}" --key "$PUBKEY" "$reference" >/dev/null
echo "signature verified against $PUBKEY"

iso_path=""
iso_sha=""
artifact_key=iso
if (( ISO || VBOX )); then
    command -v sudo >/dev/null 2>&1 || {
        echo "--iso/--vbox need sudo to build the medium" >&2
        exit 1
    }
    echo "=== medium from $reference ==="
    # Import the verified registry manifest into rootful storage without an
    # intermediate tar or a second lookup of the mutable version tag.
    source_flags=()
    if (( INSECURE )); then source_flags+=(--src-tls-verify=false); fi
    auth_file="${REGISTRY_AUTH_FILE:-}"
    # sudo does not inherit the rootless Podman session's registry login.
    if [[ -z "$auth_file" && -n "${XDG_RUNTIME_DIR:-}" && -r "$XDG_RUNTIME_DIR/containers/auth.json" ]]; then
        auth_file="$XDG_RUNTIME_DIR/containers/auth.json"
    fi
    if [[ -n "$auth_file" ]]; then
        source_flags+=(--src-authfile "$auth_file")
    fi
    rootful_env=()
    if [[ -n "${AURORA_ISO_STORAGE_CONF:-}" ]]; then
        rootful_env+=("CONTAINERS_STORAGE_CONF=$AURORA_ISO_STORAGE_CONF")
    fi
    if [[ "${AURORA_EPHEMERAL_RELEASE:-0}" == 1 ]]; then
        # The signed registry digest is now the source of truth. Release the
        # job-local build layers before importing the image as root.
        podman rmi "$IMAGE"
        podman image prune --all --force
        rootful_env+=(AURORA_EPHEMERAL_RELEASE=1 "TMPDIR=${TMPDIR:-/tmp}")
        df -h -- "$ROOT"
    fi
    sudo env "${rootful_env[@]}" skopeo copy --preserve-digests "${source_flags[@]}" \
        "docker://$reference" "containers-storage:$IMAGE"
    iso_dir="${AURORA_ISO_DIR:-$ROOT/out/iso}"
    mkdir -p "$iso_dir"
    if (( VBOX )); then
        artifact_key=vbox
        # The OVA carries the account the release notes document, so the
        # caller (publish.sh) must pass AURORA_VBOX_PASSWORD; it is never recorded.
        sudo env "${rootful_env[@]}" AURORA_IMAGE="$IMAGE" AURORA_VBOX_DIR="$iso_dir" \
            AURORA_VBOX_PASSWORD="${AURORA_VBOX_PASSWORD:-}" AURORA_VBOX_REQUIRE_OVA=1 \
            AURORA_VBOXMANAGE="${AURORA_VBOXMANAGE:-VBoxManage}" \
            bash "$ROOT/scripts/build-virtualbox.sh"
        iso_path="$iso_dir/aurora-virtualbox.ova"
    else
        sudo env "${rootful_env[@]}" AURORA_IMAGE="$IMAGE" AURORA_TARGET_IMGREF="$target_ref" \
            AURORA_ISO_DIR="$iso_dir" AURORA_LIVE_BUILD="${AURORA_LIVE_BUILD:-/tmp/aurora-live}" \
            "$ROOT/scripts/build-live-iso.sh"
        iso_path="$iso_dir/aurora-live.iso"
    fi
    [[ -s "$iso_path" ]] || {
        echo "the medium build did not produce $iso_path" >&2
        exit 1
    }
    sudo chown "$(id -u):$(id -g)" "$iso_path"
    iso_sha="$(sha256sum "$iso_path" | cut -d' ' -f1)"
    echo "$artifact_key: $iso_path sha256=$iso_sha"
fi

mkdir -p "$RECORD_DIR"
record="$RECORD_DIR/release-$(date -u +%Y%m%dT%H%M%SZ).json"
python3 - "$record" "$IMAGE" "$digest" "$PUBKEY" "$iso_path" "$iso_sha" "$artifact_key" <<'PY'
import json, sys, time
path, image, digest, pubkey, iso, iso_sha, key = sys.argv[1:8]
record = {
    "image": image,
    "digest": digest,
    "signed_with": pubkey,
    "recorded_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
}
if iso:
    record[key] = {"path": iso, "sha256": iso_sha}
with open(path, "w", encoding="utf-8") as handle:
    json.dump(record, handle, indent=2, sort_keys=True)
    handle.write("\n")
print(path)
PY

echo "release artifacts recorded in $record"
cat "$record"
