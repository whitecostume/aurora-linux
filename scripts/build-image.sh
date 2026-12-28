#!/usr/bin/env bash
# Build the Aurora bootc image.
#
# This is the release path: build the workspace, stage the binaries, then hand
# image/Containerfile to a container builder. It needs podman or buildah and a
# network connection; `just image-layout` (which needs neither) verifies the
# same install script on the host.
#
#   AURORA_IMAGE=ghcr.io/whitecostume/aurora:dev ./scripts/build-image.sh
#   AURORA_DNF_MIRROR=https://mirrors.aliyun.com ./scripts/build-image.sh
#   ./scripts/build-image.sh --development=true
#   AURORA_IMAGE=localhost/aurora:nvidia-open AURORA_IMAGE_VARIANT=nvidia-open ./scripts/build-image.sh
#
# Signing is a separate, explicit step so a build can be inspected before it is
# published with a signature clients will accept:
#   cosign sign --key <key> $AURORA_IMAGE
set -euo pipefail

development=false
case "${1:-}" in
    '') ;;
    --development=true|--development=false) development="${1#*=}"; shift ;;
    *) echo 'usage: build-image.sh [--development=true|--development=false]' >&2; exit 2 ;;
esac
if (($#)); then
    echo 'usage: build-image.sh [--development=true|--development=false]' >&2
    exit 2
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# shellcheck source=scripts/lib-image-variant.sh
source "$ROOT/scripts/lib-image-variant.sh"
variant="${AURORA_IMAGE_VARIANT:-generic}"
aurora_image_variant_valid "$variant"
UPDATE_REF="${AURORA_RELEASE_UPDATE_REF:-}"
if [[ -n "$UPDATE_REF" ]]; then
    track=latest
    if [[ "$development" == true ]]; then track=beta; fi
    channel="$(aurora_image_channel "$track" "$variant")"
    if [[ "$UPDATE_REF" != *:"$channel" ]]; then
        echo "The release update reference must use the $channel channel" >&2
        exit 2
    fi
fi

# Windows tools can rewrite a checked-out script with CRLF even though
# .gitattributes asks for LF. A CRLF shebang is unexecutable in the image, so
# normalize before staging rather than relying on the checkout.
./scripts/normalize-line-endings.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
IMAGE="${AURORA_IMAGE:-ghcr.io/whitecostume/aurora:dev}"
TRUST_SEED="${AURORA_TRUST_SEED:-$HOME/.config/aurora-release/trust.seed}"
if [[ "${AURORA_REQUIRE_TRUST:-0}" == 1 && ! -s "$TRUST_SEED" ]]; then
    echo "A release image requires a content-trust signing seed" >&2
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
    echo "build-image needs podman or buildah (image-layout does not)" >&2
    exit 1
fi
if ! command -v cosign >/dev/null 2>&1; then
    echo "warning: cosign is not installed; sign the image before publishing" >&2
fi

# The Fcitx RPM contains the Rime addon, while Aurora's default schema needs
# a separately pinned dictionary. Stage it before the expensive Rust build.
RIME_STAGING="$ROOT/image/aurora-rime-data"
rm -rf -- "$RIME_STAGING"
bash "$ROOT/scripts/fetch-rime-assets.sh" --dest "$RIME_STAGING"

echo "building the workspace components"
# Prepare the verified shared Skia library and stub archive before building
# release binaries. Release executables resolve /usr/lib/aurora via $ORIGIN
# so no build-host path leaks into the image.
# shellcheck source=scripts/lib-skia.sh
source "$ROOT/scripts/lib-skia.sh"
aurora_skia_env "$ROOT"
export AURORA_SKIA_RPATH='$ORIGIN/../lib/aurora'

# Only compile Cargo targets. Executable scripts are installed from resources.
mapfile -t names < <(./image/install-aurora.sh --list-binaries)
mapfile -t libs < <(./image/install-aurora.sh --list-libraries)
(( ${#names[@]} > 0 )) || { echo "Empty image binary manifest" >&2; exit 1; }
(( ${#libs[@]} > 0 )) || { echo "Empty image library manifest" >&2; exit 1; }

build_args=()
if [[ "$development" == true ]]; then
    build_args+=(--features aurora-common/development-image)
fi
for name in "${names[@]}"; do
    build_args+=("--bin" "$name")
done
cargo build --locked --quiet --release "${build_args[@]}"

# The Containerfile copies this directory; it must contain exactly the
# binaries and shared libraries the install script expects, and nothing else.
STAGING="$ROOT/image/aurora"
rm -rf "$STAGING"
mkdir -p "$STAGING"
staged=0
for name in "${names[@]}"; do
    source="$CARGO_TARGET_DIR/release/$name"
    if [[ ! -x "$source" ]]; then
        echo "missing release binary: $source" >&2
        exit 1
    fi
    # Strip before packaging: the image ships no debug info, and this is the
    # only place the release binaries are placed into an artefact.
    strip --strip-all "$source" -o "$STAGING/$name"
    staged=$((staged + 1))
done
for lib in "${libs[@]}"; do
    source="$AURORA_SKIA_SHARED_DIR/$lib"
    if [[ ! -s "$source" ]]; then
        echo "missing shared library: $source" >&2
        exit 1
    fi
    strip --strip-unneeded "$source" -o "$STAGING/$lib"
done
if [[ -s "$AURORA_SKIA_SHARED_DIR/LICENSE_SKIA" ]]; then
    cp "$AURORA_SKIA_SHARED_DIR/LICENSE_SKIA" "$STAGING/LICENSE_SKIA"
fi
skia_soname="$(bash "$ROOT/scripts/skia.sh" soname)"
aurora_check_skia_clients "$STAGING" "$skia_soname" release
echo "staged $staged binaries and ${#libs[@]} shared libraries in $STAGING"

# X2: content-trust data for the binaries the compositor checks by digest.
# The signing seed never goes into the repository (default:
# ~/.config/aurora-release/trust.seed, the same place as the cosign key).
# A local image also needs valid manifests to boot. Its disposable key
# never enters the build context. Release builds require the configured seed.
TRUST_STAGING="$ROOT/image/aurora-trust"
rm -rf "$TRUST_STAGING"
mkdir -p "$TRUST_STAGING"
TRUSTED_BINARIES=(aurora-shell aurora-portal aurora-screencast aurora-lock aurora-ime aurora-ime-panel aurora-ai)
(
    if [[ ! -f "$TRUST_SEED" ]]; then
        TRUST_SEED=$(mktemp /tmp/aurora-dev-seed.XXXXXX)
        trap 'rm -f "$TRUST_SEED"' EXIT
        od -An -N32 -tx1 /dev/urandom | tr -d ' \n' > "$TRUST_SEED"
        echo "signing local image with a disposable development key" >&2
    fi
    appd="$CARGO_TARGET_DIR/release/aurora-appd"
    if [[ ! -x "$appd" ]]; then
        echo "missing $appd: it signs the trust manifests" >&2
        exit 1
    fi
    for name in "${TRUSTED_BINARIES[@]}"; do
        if [[ ! -x "$STAGING/$name" ]]; then
            echo "missing staged binary for a trust manifest: $STAGING/$name" >&2
            exit 1
        fi
        "$appd" sign-trust --key "$TRUST_SEED" --binary "$STAGING/$name" \
            --name "$name" --out "$TRUST_STAGING/$name.trust" \
            --public "$TRUST_STAGING/trust.pub" >/dev/null
        "$appd" verify-trust --public-key "$TRUST_STAGING/trust.pub" \
            --name "$name" --binary "$STAGING/$name" \
            --manifest "$TRUST_STAGING/$name.trust" >/dev/null
    done
    echo "signed trust manifests for ${#TRUSTED_BINARIES[@]} binaries"
)

if [[ "${AURORA_EPHEMERAL_RELEASE:-0}" == 1 ]]; then
    # The release runner only needs the stripped staging tree after this point.
    cargo clean --release
    df -h -- "$ROOT"
fi

# D8: build the Flatpak font extension from this host's font packages. Flatpak
# apps read fonts from their runtime, not the host, so the families Aurora
# installs have to be shipped as a runtime extension. The tree is copied into
# the image and exported into a local repository on first boot
# (`aurora-flatpak-fonts.service`).
# N7: the local Flatpak repository with Chromium and the default apps. This
# is the only step that needs outbound access to Flathub. Do not ship an image
# that advertises a default browser but has no copy of it for offline setup.
mkdir -p "$ROOT/image/flatpak-repo"
if [[ -n "${AURORA_PREBUILT_FLATPAK_REPO:-}" ]]; then
    # A WSL build can keep the signed create-usb tree on a native filesystem.
    # The Containerfile still installs every deployment and checks its origin.
    if [[ "${AURORA_SKIP_FLATPAK_REPO:-0}" == 1 || ! -s "$AURORA_PREBUILT_FLATPAK_REPO/repo/config" ]]; then
        echo "Expected a prebuilt Flatpak repository and no skip flag" >&2
        exit 1
    fi
elif [[ "${AURORA_SKIP_FLATPAK_REPO:-0}" != "1" ]]; then
    echo "building the local Flatpak repository (needs network)"
    ./scripts/build-local-flatpak-repo.sh --out "$ROOT/image/flatpak-repo"
fi

echo "building the Flatpak font extension"
# `install -m` cannot chmod on a Windows DrvFs mount, so a WSL build may point
# AURORA_FONT_OUT at a native directory and copy the finished tree into the
# image context. The default path keeps the Linux build unchanged.
FONT_OUT="${AURORA_FONT_OUT:-$ROOT/image/aurora-flatpak-fonts}"
AURORA_FONT_BRANCH="${AURORA_FONT_BRANCH:-24.08}" \
    ./scripts/build-font-extension.sh --out "$FONT_OUT"
if [[ "$FONT_OUT" != "$ROOT/image/aurora-flatpak-fonts" ]]; then
    rm -rf "$ROOT/image/aurora-flatpak-fonts"
    mkdir -p "$ROOT/image/aurora-flatpak-fonts"
    cp -R "$FONT_OUT"/. "$ROOT/image/aurora-flatpak-fonts"/
fi

# The build context is the repository root because the Containerfile copies
# image/. A .containerignore keeps the build from sending target/ or out/.
# AURORA_DNF_MIRROR (optional) pins the Fedora repositories to a single mirror
# instead of letting dnf's metalink pick a slow one; see the Containerfile.
build_args=()
build_args+=(--build-arg "AURORA_DEVELOPMENT_IMAGE=$development")
build_args+=(--build-arg "AURORA_IMAGE_VARIANT=$variant")
# bootc reports the OCI version of each deployment. Without an override
# release images inherit Fedora's build number, even across Aurora releases.
if [[ -n "${AURORA_RELEASE_VERSION:-}" ]]; then
    build_args+=(--label "org.opencontainers.image.version=$AURORA_RELEASE_VERSION")
fi
if [[ -n "${AURORA_PREBUILT_FLATPAK_REPO:-}" ]]; then
    build_args+=(--volume "$(realpath "$AURORA_PREBUILT_FLATPAK_REPO"):/run/aurora-prebuilt:ro")
    build_args+=(--build-arg "AURORA_PREBUILT_FLATPAK=1")
fi
if [[ "${AURORA_EPHEMERAL_RELEASE:-0}" == 1 ]]; then
    build_args+=(--layers=false)
    df -h -- "$ROOT"
fi
if [[ -n "$UPDATE_REF" ]]; then
    build_args+=(--build-arg "AURORA_RELEASE_UPDATE_REF=$UPDATE_REF")
fi
if [[ "${AURORA_SKIP_FLATPAK_REPO:-0}" == "1" ]]; then
    build_args+=(--build-arg AURORA_SKIP_FLATPAK_REPO=1)
fi
if [[ -n "${AURORA_DNF_MIRROR:-}" ]]; then
    build_args+=(--build-arg "AURORA_DNF_MIRROR=$AURORA_DNF_MIRROR")
fi
if [[ -n "${AURORA_COSIGN_URL:-}" ]]; then
    build_args+=(--build-arg "AURORA_COSIGN_URL=$AURORA_COSIGN_URL")
fi
# Rootless podman on WSL can resolve GitHub differently from the host and
# hang on the cosign download. `AURORA_BUILD_NETWORK=host` lets the build use
# the host's working resolver; the default keeps the isolated build network.
if [[ -n "${AURORA_BUILD_NETWORK:-}" ]]; then
    build_args+=(--network "$AURORA_BUILD_NETWORK")
fi
"$builder" build \
    "${build_args[@]}" \
    -t "$IMAGE" \
    -f image/Containerfile \
    .

echo "built $IMAGE"
echo "next: cosign sign --key <private key> $IMAGE"
