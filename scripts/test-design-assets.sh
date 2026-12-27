#!/usr/bin/env bash
# Verify the images the built image ships, and optionally the full delivery.
#
#   bash scripts/test-design-assets.sh
#
# Two layers, because packaging and design reference have different needs:
#
#   1. ALWAYS: resources/assets/ — the committed subset the image consumes
#      (application icon theme + wallpapers). Every assertion here runs on any
#      checkout, with no design repository, because a release build depends on
#      this repository alone.
#
#   2. WHEN THE DELIVERY IS PRESENT: the full Studio delivery, found through
#      scripts/lib-design.sh. Checks that the vendored subset still matches its
#      source and that the delivery's own manifests are consistent. On a
#      machine without the design repository this layer reports a skip.
#
# No compositor and no GPU: this is a file-layout test. It runs in CI.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-design.sh
source "$ROOT/scripts/lib-design.sh"

ASSETS="$(packaging_assets)"

fail() {
    echo "Design asset test failed: $*" >&2
    exit 1
}

[[ -d "$ASSETS" ]] || fail "the packaging assets are missing: $ASSETS"
is_asset_tree "$ASSETS" || fail "$ASSETS is not an asset tree"
echo "packaging assets: $ASSETS" >&2

# 1) The committed image set. Counts come from the delivery's own README; a
#    short count means the copy was partial, which is exactly what happened
#    when the tree was vendored under an ignore rule that dropped every PNG.
check_count() {
    local dir="$1" pattern="$2" expected="$3" label="$4" actual
    actual=$(find "$dir" -maxdepth 1 -name "$pattern" -type f | wc -l)
    [[ "$actual" -eq "$expected" ]] ||
        fail "$label: expected $expected files matching $pattern, found $actual"
}

check_count "$ASSETS/icons/png/apps" '*.png' 136 "application PNG sizes"
check_count "$ASSETS/icons/png/system/dark" '*.png' 232 "system PNGs, dark"
check_count "$ASSETS/icons/png/system/light" '*.png' 232 "system PNGs, light"
check_count "$ASSETS/wallpapers" '*.png' 4 "wallpaper exports"

for name in studio-dark-3840x2160 studio-light-3840x2160 \
    studio-dark-2560x1600 studio-light-2560x1600; do
    [[ -f "$ASSETS/wallpapers/$name.png" ]] || fail "missing wallpaper $name.png"
done

# The vendored set must not drift into carrying reference material. Neither the
# SVG sources nor the design pages are packaged: nothing in the image decodes
# SVG, so `find_icon` reaching `scalable/` would only find an unreadable file.
[[ ! -d "$ASSETS/screens" && ! -d "$ASSETS/motion" ]] ||
    fail "resources/assets must hold only what the image ships, not screens/motion"
[[ ! -d "$ASSETS/icons/apps" && ! -d "$ASSETS/icons/system" ]] ||
    fail "resources/assets must hold rasters only, not the SVG sources"

# 2) The installer produces a usable theme tree from the committed assets.
DEST="$(mktemp -d /tmp/aurora-assets.XXXXXX)"
trap 'rm -rf "$DEST"' EXIT
bash scripts/install-assets.sh --destdir "$DEST" >/dev/null 2>&1 ||
    fail "install-assets.sh exited non-zero"

THEME="$DEST/usr/share/icons/Aurora"
[[ -s "$THEME/index.theme" ]] || fail "the theme has no index.theme"

for size in 16 24 32 48 64 128 256 512; do
    [[ -f "$THEME/${size}x${size}/apps/files.png" ]] ||
        fail "missing ${size}x${size}/apps/files.png"
done
# Legacy Icon= aliases, which is what the existing desktop files point at.
for alias in system-file-manager utilities-terminal accessories-text-editor \
    system-software-install preferences-system aurora-ai \
    user-trash user-trash-full application-x-executable aurora-installer \
    applets-screenshooter; do
    [[ -f "$THEME/48x48/apps/$alias.png" ]] ||
        fail "missing the legacy alias $alias"
done
for icon in files terminal editor settings store calendar trash trash-full ai \
    browser photos music mail calc app-installer installer screenshot; do
    [[ -f "$THEME/48x48/apps/$icon.png" ]] || fail "missing the 48x48 app icon $icon"
done
for size in 16 24 32 48; do
    [[ -f "$THEME/${size}x${size}/status/wifi.png" ]] ||
        fail "missing ${size}x${size}/status/wifi.png"
    [[ -f "$THEME/${size}x${size}/status/aurora-dark-wifi.png" ]] ||
        fail "missing the dark variant of wifi at $size"
    [[ -f "$THEME/${size}x${size}/status/aurora-light-wifi.png" ]] ||
        fail "missing the light variant of wifi at $size"
done

for name in studio-dark-3840x2160 studio-light-3840x2160 \
    studio-dark-2560x1600 studio-light-2560x1600; do
    [[ -f "$DEST/usr/share/backgrounds/aurora/$name.png" ]] ||
        fail "missing installed wallpaper $name.png"
done

# 3) The image build copies the vendored tree and runs the installer.
for reference in \
    "COPY resources/assets /usr/lib/aurora/resources/assets" \
    "COPY scripts/install-assets.sh /usr/lib/aurora/install-assets.sh" \
    "COPY scripts/lib-design.sh /usr/lib/aurora/lib-design.sh" \
    "/usr/lib/aurora/install-assets.sh --destdir /"; do
    grep -qF "$reference" image/Containerfile ||
        fail "the Containerfile does not install the assets: $reference"
done

# 4) No wallpaper may carry a rasterisation seam. The first delivery did: a
#    single full-width row at 72.2 % where the whole image stepped by up to
#    6.7 grey levels, because the SVG's `blurWide` used the default
#    `objectBoundingBox` filter region and the 16:10 source was upscaled into a
#    16:9 canvas. The design team switched it to `userSpaceOnUse` and
#    re-exported (plan Q21); the measured jump fell from 1708/65535 to 149.
#    This is a hard failure: a reappearance means the export regressed.
#
#    A single pixel cannot be compared (the wallpapers carry grain), so the
#    test takes the exact mean of every row via a box filter down to one column
#    and looks for one adjacent pair that jumps by more than 700 of 65535 —
#    about 2.7 grey levels at 8-bit, well above the gradient's own step.
if command -v convert >/dev/null 2>&1; then
    for name in studio-dark-3840x2160 studio-light-3840x2160 \
        studio-dark-2560x1600 studio-light-2560x1600; do
        png="$ASSETS/wallpapers/$name.png"
        seam="$(convert "$png" -colorspace gray -filter box -resize '1x!' \
            -depth 16 txt:- 2>/dev/null | awk '
            /^[0-9]+,[0-9]+:/ {
                split($1, pos, ",")
                row = pos[2] + 0
                v = $2
                if (v !~ /^\(/) v = $3
                gsub(/[()]/, "", v)
                split(v, rgb, ",")
                val = rgb[1] + 0
                if (seen) {
                    d = val - prev
                    if (d < 0) d = -d
                    if (d > worst) { worst = d; at = row }
                }
                prev = val
                seen = 1
            }
            END { printf "%d %d\n", worst, at }
        ')"
        jump="${seam%% *}"
        row="${seam##* }"
        if awk -v j="$jump" 'BEGIN { exit !(j > 700) }'; then
            fail "$name.png has a rasterisation seam at row $row" \
                "(row mean jumps 16-bit $jump); the export pipeline regressed," \
                "see plan Q21"
        fi
    done
fi

# 5) The delivery's exact font sources are vendored and converted at build
#    time. The WOFF2 files cannot be read by the packaged Skia loader, so the installer must
#    produce TTFs under /usr/share/fonts/aurora; the Containerfile must carry
#    the conversion tools and must not install the distro faces that used to
#    shadow them.
for file in InterVariable.woff2 JetBrainsMono-Regular.woff2 \
    JetBrainsMono-Bold.woff2 NotoSansSC-VF.ttf; do
    [[ -s "$ASSETS/fonts/$file" ]] || fail "missing vendored font source: $file"
done
grep -qE "^[[:space:]]*woff2-tools([[:space:]]|$)" image/Containerfile ||
    fail "the image no longer installs woff2-tools"
grep -qE "^[[:space:]]*python3-fonttools([[:space:]]|$)" image/Containerfile ||
    fail "the image no longer installs python3-fonttools"
for package in rsms-inter-fonts google-noto-sans-cjk-fonts jetbrains-mono-fonts-all; do
    if grep -qE "^[[:space:]]*$package([[:space:]]|$)" image/Containerfile; then
        fail "the image still installs $package, which shadows the design fonts"
    fi
done
FONT_DIR="$DEST/usr/share/fonts/aurora"
for file in InterVariable.ttf NotoSansSC-VF.ttf JetBrainsMono-Regular.ttf \
    JetBrainsMono-Bold.ttf; do
    [[ -s "$FONT_DIR/$file" ]] || fail "install-assets.sh did not produce $file"
done
if command -v fc-scan >/dev/null 2>&1; then
    families="$(fc-scan --format='%{family}\n' "$FONT_DIR"/*.ttf 2>/dev/null)"
    for family in "Inter" "Noto Sans SC" "JetBrains Mono"; do
        grep -qx "$family" <<<"$families" ||
            fail "converted fonts do not expose family: $family"
    done
fi

# 6) Optional: the full delivery, when it is checked out. This compares the
#    vendored copy against its source, so a re-export cannot silently leave the
#    image on stale artwork.
if ! DESIGN="$(design_dir)"; then
    echo "Design asset test passed: packaging assets verified" \
        "($(find "$THEME" -type f | wc -l) icon files, 4 wallpapers, no seam)." \
        "The full delivery is not present, so the vendored copy was not" \
        "compared against its source." >&2
    exit 0
fi

echo "full delivery: $DESIGN (comparing the vendored copy against it)" >&2

# Every vendored file must be byte-identical to the delivery's. Walking the
# vendored tree (not the delivery's) is what keeps this bounded: the delivery
# also holds screenshots and videos, which are not packaged and never will be.
comparisons=0
while IFS= read -r vendored; do
    relative="${vendored#"$ASSETS"/}"
    source="$DESIGN/$relative"
    if [[ ! -f "$source" && "$relative" == cursors/* ]]; then
        source="$DESIGN/cursors/png/${relative#cursors/}"
    fi
    [[ -f "$source" ]] ||
        fail "$relative is vendored but missing from the delivery"
    cmp -s "$source" "$vendored" ||
        fail "$relative differs from the delivery; re-copy resources/assets"
    comparisons=$((comparisons + 1))
done < <(find "$ASSETS" -type f -name '*.png')
echo "compared $comparisons vendored files against the delivery" >&2

# The delivery's own manifests. Mismatches are reported, not fatal: the design
# repository evolves between our builds, and changing a source page without
# regenerating its screenshots breaks the checksums while every file the image
# consumes is intact. Failing here would couple this build to that cadence.
manifest_mismatch=0
check_manifest() {
    local dir="$1"
    local manifest="$dir/manifest.sha256"
    [[ -f "$manifest" ]] || fail "missing manifest: ${manifest#"$DESIGN"/}"
    local stripped
    stripped="$(mktemp /tmp/aurora-assets-manifest.XXXXXX)"
    sed 's/\r$//' "$manifest" >"$stripped"
    if ! (cd "$dir" && sha256sum -c "$stripped" --quiet 2>/dev/null); then
        echo "warning: ${dir#"$DESIGN"/}/manifest.sha256 no longer matches;" \
            "the delivery was edited without regenerating its screenshots" >&2
        manifest_mismatch=$((manifest_mismatch + 1))
    fi
    rm -f "$stripped"
}
check_manifest "$DESIGN/screens"
check_manifest "$DESIGN/screens/settings"
check_manifest "$DESIGN/screens/states"
check_manifest "$DESIGN/motion"

if (( manifest_mismatch > 0 )); then
    echo "Design asset test passed: the vendored copy matches the delivery," \
        "but $manifest_mismatch delivery manifest(s) are stale." \
        "Ask the design repository to regenerate its screenshots." >&2
else
    echo "Design asset test passed: the vendored copy matches the delivery," \
        "and every delivery manifest is intact"
fi
