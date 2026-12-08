#!/usr/bin/env bash
# Locate the images the image build ships.
#
#   source scripts/lib-design.sh
#   packaging_assets            # always succeeds inside a checkout
#   design_dir                  # optional: the full design delivery
#
# Two different things live behind similar names, and conflating them caused a
# delivery that made the local test pass while a fresh clone failed:
#
#   packaging_assets  The subset of the delivery the built image actually
#                     shows: the raster icon theme (PNG only — nothing in the
#                     image decodes SVG), the wallpapers and the OFL font
#                     sources (WOFF2 is converted to TTF at image build).
#                     Vendored in resources/assets/ and committed, because a
#                     release build must depend on this repository alone — not
#                     on the design repository being checked out next to it.
#
#   design_dir        The full Aurora Studio delivery (screenshots, videos,
#                     reference pages, SVG sources, fonts). Read-only reference
#                     material and design verification, never needed to build
#                     the image.
#
# To regenerate the vendored subset from a new delivery:
#
#   cp -r "$(design_dir)/icons/png" resources/assets/icons/
#   cp "$(design_dir)"/wallpapers/studio-*.png resources/assets/wallpapers/
#   cp "$(design_dir)"/fonts/{InterVariable,JetBrainsMono-Regular,JetBrainsMono-Bold}.woff2 \
#      "$(design_dir)"/fonts/NotoSansSC-VF.ttf "$(design_dir)"/fonts/OFL-*.txt \
#      resources/assets/fonts/

# The vendored packaging images. Always present; used by install-assets.sh and
# therefore by the image build.
packaging_assets() {
    local here
    here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
    printf '%s\n' "$here/resources/assets"
}

# The full design delivery, or nothing. Used by the asset test to compare the
# vendored images against their source and to check the delivery's manifests.
#
# Resolution order:
#   1. $AURORA_DESIGN_DIR, either the delivery itself or the repo above it.
#   2. Well-known absolute paths (Windows drive paths and their WSL mounts).
#   3. A sibling checkout: ../Aurora_Design/aurora-studio.
#   4. A workspace-internal checkout: .design/Aurora_Design/aurora-studio.
design_dir() {
    local candidate
    for candidate in \
        "${AURORA_DESIGN_DIR:-}" \
        "D:/githubs/Aurora_Design/aurora-studio" \
        "/mnt/d/githubs/Aurora_Design/aurora-studio" \
        "$(dirname "${BASH_SOURCE[0]}")/../../Aurora_Design/aurora-studio" \
        "$(dirname "${BASH_SOURCE[0]}")/../.design/Aurora_Design/aurora-studio"; do
        [[ -n "$candidate" ]] || continue
        if is_delivery "$candidate"; then
            (cd "$candidate" && pwd)
            return 0
        fi
        # The variable may point at the repository root instead of the
        # delivery inside it.
        if is_delivery "$candidate/aurora-studio"; then
            (cd "$candidate/aurora-studio" && pwd)
            return 0
        fi
    done
    return 1
}

# A full delivery has the reference material the packaging subset does not.
is_delivery() {
    [[ -d "$1/icons/png/apps" && -d "$1/wallpapers" && -d "$1/screens" ]]
}

# A usable image tree: the three things install-assets.sh reads.
is_asset_tree() {
    [[ -d "$1/icons/png/apps" && -d "$1/wallpapers" && -d "$1/fonts" ]]
}

# Explain how to point the scripts at a delivery.
design_dir_hint() {
    cat >&2 <<'HINT'
The full design delivery is only needed to regenerate resources/assets or to
verify the delivery itself; building the image does not need it.

Set AURORA_DESIGN_DIR to the design repository or its aurora-studio directory:

    AURORA_DESIGN_DIR=/path/to/Aurora_Design bash scripts/test-design-assets.sh

Searched, in order:
    $AURORA_DESIGN_DIR
    D:/githubs/Aurora_Design/aurora-studio
    /mnt/d/githubs/Aurora_Design/aurora-studio
    ../Aurora_Design/aurora-studio
    ./.design/Aurora_Design/aurora-studio

Packaging uses resources/assets, which is committed here and needs no setup.
HINT
}
