#!/usr/bin/env bash
# Exercise actual exports and updates without modifying the host installation.
set -euo pipefail
installer=${1:?font installer}
tree=${2:?font tree}
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export XDG_DATA_HOME="$tmp/data" XDG_CONFIG_HOME="$tmp/config" XDG_CACHE_HOME="$tmp/cache"
export FLATPAK_USER_DIR="$tmp/data/flatpak" REAL_FLATPAK
REAL_FLATPAK=$(command -v flatpak)
export AURORA_FONT_TREE="$tmp/tree" AURORA_FONT_REPO="$tmp/remote" AURORA_FONT_BRANCH=24.08
cp -R "$tree" "$AURORA_FONT_TREE"
ref="runtime/org.freedesktop.Platform.fonts.Aurora/$(uname -m)/24.08"

# Route only the system scope into a disposable user installation. Pretend
# the platform is present so no Flathub runtime or network access is needed.
mkdir "$tmp/bin"
cat >"$tmp/bin/flatpak" <<'SH'
#!/usr/bin/env bash
set -eu
if [[ $1 == list ]]; then echo "org.freedesktop.Platform/$(uname -m)/24.08"; fi
exec "$REAL_FLATPAK" "${@/--system/--user}"
SH
chmod +x "$tmp/bin/flatpak"
sync_fonts() { PATH="$tmp/bin:$PATH" "$installer"; }
commit() { flatpak info --user --show-commit "$ref"; }
sync_fonts
first=$(commit)
sync_fonts
[[ $(commit) == "$first" ]]
font=$(find "$tree/files/share/fonts" -type f -print -quit)
cp "$font" "$AURORA_FONT_TREE/files/share/fonts/sync-test.ttf"
sync_fonts
second=$(commit)
[[ $second != "$first" ]]
cmp "$font" "$(flatpak info --user --show-location "$ref")/files/share/fonts/sync-test.ttf"
sync_fonts
[[ $(commit) == "$second" ]]
[[ -z $(flatpak remote-ls --user --updates --columns=ref) ]]
echo "Font sync passed: unchanged, changed, unchanged; no pending update"
