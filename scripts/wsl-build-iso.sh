#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="$ROOT/out/iso"
IMAGE="${AURORA_IMAGE:-ghcr.io/whitecostume/aurora:dev}"
mode="${1:-}"

if (( $# > 1 )) || [[ -n "$mode" && "$mode" != --iso-only ]]; then
    echo "Usage: build-iso.bat [--iso-only]" >&2
    exit 2
fi

export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/aurora-target}"
export LIBCLANG_PATH="${LIBCLANG_PATH:-/usr/lib/llvm-18/lib}"
# The font extension needs chmod support while it is being assembled.
export AURORA_FONT_OUT="${AURORA_FONT_OUT:-$HOME/.cache/aurora/iso-flatpak-fonts}"

if ! command -v podman >/dev/null; then
    echo "Install Podman in Ubuntu-24.04 before building the ISO." >&2
    exit 1
fi

mkdir -p "$OUT_DIR"
# The image build stages into the checkout, so serialize double-click builds.
exec 9>"$ROOT/out/.build-iso.lock"
if ! flock -n 9; then
    echo "An ISO build is already running for this checkout." >&2
    exit 1
fi

as_root=()
if (( EUID != 0 )); then
    # Use the Windows WSL launcher even if the distro omits Windows PATH entries.
    as_root=("${AURORA_WSL_EXE:?Run build-iso.bat from Windows.}"
        --distribution "$WSL_DISTRO_NAME" --user root --cd "$ROOT" --exec env)
    for variable in CONTAINERS_CONF AURORA_SKIP_FLATPAK_REPO AURORA_TARGET_IMGREF; do
        if [[ -v "$variable" ]]; then
            as_root+=("$variable=${!variable}")
        fi
    done
    "${as_root[@]}" true
fi

if [[ "$mode" == --iso-only ]]; then
    if ! podman image exists "$IMAGE"; then
        echo "Local image $IMAGE is missing. Run build-iso.bat to build it first." >&2
        exit 1
    fi
    echo "=== Reuse the local image $IMAGE ==="
else
    echo "=== Build the Aurora image ==="
    AURORA_IMAGE="$IMAGE" "$ROOT/scripts/build-image.sh"
fi

if (( EUID != 0 )); then
    local_id="$(podman image inspect --format '{{.Id}}' "$IMAGE")"
    root_id="$("${as_root[@]}" podman image inspect --format '{{.Id}}' "$IMAGE" 2>/dev/null || true)"
    if [[ "$root_id" != "$local_id" ]]; then
        echo "=== Load the image into rootful Podman ==="
        podman save "$IMAGE" | "${as_root[@]}" podman load
    fi
fi

# The live builder uses a fixed filename. Keep its output private until it
# finishes successfully and has printed the checksum.
staging="$(mktemp -d "$ROOT/out/.live-iso.XXXXXX")"
staged_iso="$staging/aurora-live.iso"
cleanup() {
    rm -f -- "$staged_iso"
    rmdir -- "$staging"
}
trap cleanup EXIT

echo "=== Package the Aurora Live ISO ==="
"${as_root[@]}" env AURORA_IMAGE="$IMAGE" AURORA_ISO_DIR="$staging" \
    "$ROOT/scripts/build-live-iso.sh"
if [[ ! -s "$staged_iso" ]]; then
    echo "The live ISO builder did not produce an ISO." >&2
    exit 1
fi

iso_name="aurora-live-$(date +%Y%m%d-%H%M%S).iso"
iso_path="$OUT_DIR/$iso_name"
if ! mv -nT -- "$staged_iso" "$iso_path" || [[ -e "$staged_iso" ]]; then
    echo "Could not save the ISO to $iso_path." >&2
    exit 1
fi
printf '\nISO ready: out/iso/%s\n' "$iso_name"
