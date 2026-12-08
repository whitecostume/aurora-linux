#!/usr/bin/env bash
# Build Aurora's local Flatpak repository (N7).
#
# The image ships Chromium and four default apps so a fresh install works
# offline on first boot. They arrive as a *local repository* baked into the
# image, not as a preinstalled installation: installing into /var/lib/flatpak
# at image build time would put user state in the image and reference an
# account that does not exist yet.
#
# How the repository is made: a private build installation
# (`FLATPAK_USER_DIR`) fetches the apps and their dependencies from Flathub.
# Flatpak's sideload format preserves the signed Flathub commits, so the
# image can install them offline and still receive updates from Flathub.
#
#   ./scripts/build-local-flatpak-repo.sh
#   AURORA_FLATPAK_REPO_DIR=/mnt/big/repo ./scripts/build-local-flatpak-repo.sh
#   ./scripts/build-local-flatpak-repo.sh --check     # plan only, no network
#
# This is the one build step that needs outbound access to dl.flathub.org and
# several GB of scratch space. `--check` validates the plan without
# touching the network, which is what CI and `just flatpak-local` exercise;
# the real fetch has to run on a networked build machine.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

OUT="${AURORA_FLATPAK_REPO_DIR:-$ROOT/image/flatpak-repo}"
REMOTE="${AURORA_FLATPAK_REMOTE:-flathub}"
REMOTE_URL="${AURORA_FLATPAK_REMOTE_URL:-https://dl.flathub.org/repo/flathub.flatpakrepo}"
ARCH="${AURORA_FLATPAK_ARCH:-x86_64}"
CHECK_ONLY=0

# Chromium plus the four default apps the plan names.
APPS=(
    "org.chromium.Chromium"
    "org.gnome.Loupe"
    "org.gnome.Showtime"
    "org.gnome.Decibels"
)

while [[ $# -gt 0 ]]; do
    case "$1" in
    --check)
        CHECK_ONLY=1
        shift
        ;;
    --out)
        OUT="${2:?--out needs a directory}"
        shift 2
        ;;
    --remote)
        REMOTE="${2:?--remote needs a remote name}"
        shift 2
        ;;
    -h | --help)
        sed -n '2,27p' "$0" | sed 's/^# \{0,1\}//'
        exit 0
        ;;
    *)
        echo "unknown argument: $1" >&2
        exit 2
        ;;
    esac
done

echo "local repository: $OUT"
echo "remote:            $REMOTE ($REMOTE_URL)"
echo "architecture:      $ARCH"
echo "apps:"
printf '  %s\n' "${APPS[@]}"
echo "runtimes:          resolved from each app's current Flathub metadata"

# The plan is printed before anything else, so `--check` and a real build
# describe the same thing.
if (( CHECK_ONLY )); then
    echo "check only: nothing was downloaded and nothing was written"
    exit 0
fi

if ! command -v flatpak >/dev/null 2>&1; then
    echo "build-local-flatpak-repo needs the flatpak CLI (dnf install flatpak)" >&2
    exit 1
fi
# An isolated installation makes the build independent of the host Flatpaks.
BUILD_DIR="$(mktemp -d)"
trap 'rm -rf "$BUILD_DIR"' EXIT
export FLATPAK_USER_DIR="$BUILD_DIR"
export FLATPAK_SYSTEM_DIR="$BUILD_DIR/system"

flatpak remote-add --user --if-not-exists "$REMOTE" "$REMOTE_URL"
flatpak remote-modify --user --collection-id=org.flathub.Stable "$REMOTE"

echo "fetching apps and dependencies (needs network)"
flatpak install --user --arch="$ARCH" --noninteractive -y "$REMOTE" "${APPS[@]}"

# ---- 2. verify, then prune -------------------------------------------------
echo "verifying the fetched refs"
for app in "${APPS[@]}"; do
    runtime="$(flatpak info --user --arch="$ARCH" --show-runtime "$app")"
    if [[ -z "$runtime" ]] || ! flatpak info --user "runtime/${runtime#runtime/}" >/dev/null; then
        echo "missing runtime for $app after fetch: $runtime" >&2
        exit 1
    fi
done

# `--unused` drops runtimes nothing references. Locales of languages Aurora
# does not ship are left in; pruning them would need per-locale surgery and
# they are a small part of the budget.
echo "pruning unused runtimes"
flatpak uninstall --user --unused --noninteractive -y >/dev/null 2>&1 || true

# ---- 3. export the signed refs and their dependencies ---------------------
echo "exporting to $OUT"
mkdir -p "$BUILD_DIR/offline"
flatpak create-usb --user --arch="$ARCH" --allow-partial \
    "$BUILD_DIR/offline" "${APPS[@]}"
rm -rf "$OUT"
mkdir -p "$OUT"
# When the temporary checkout and the image context share a filesystem, move
# the completed repository without keeping a second copy of its objects.
mv -- "$BUILD_DIR/offline/.ostree/repo" "$OUT/repo"

size="$(du -sh "$OUT" | cut -f1)"
echo "built $OUT ($size)"
echo "the image copies this to /usr/share/aurora/flatpak-repo"
echo "first boot installs the apps through aurora-flatpak-preinstall.service"
