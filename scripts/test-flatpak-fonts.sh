#!/usr/bin/env bash
# Flatpak font extension (D8).
#
# Flatpak apps see only the runtime's fonts. Aurora's families are injected as
# a runtime extension: a small tree whose `files/share/fonts` the runtime
# overlays onto its own font search path.
#
# Verified here:
#   1. the real build script collects every Aurora family into the extension
#      layout, from a fixture font directory (so the test does not depend on
#      the host's packages);
#   2. fontconfig, pointed at that layout, actually resolves Inter, JetBrains
#      Mono and Noto Sans CJK — this is the sandbox's own search path, so it
#      proves the fonts will be found;
#   3. the metadata names the extension and the runtime branch it extends;
#   4. a missing family fails the build instead of silently producing an
#      extension that would leave apps falling back to the runtime's fonts.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BUILD="$ROOT/scripts/build-font-extension.sh"
[[ -x "$BUILD" ]] || {
    echo "Flatpak font test failed: $BUILD is missing or not executable" >&2
    exit 1
}

TMP="$(mktemp -d /tmp/aurora-flatpak-fonts.XXXXXX)"
cleanup() {
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Flatpak font test failed: $1" >&2
    exit 1
}

# ---- A fixture font tree with one file per Aurora family -------------------
# The files are copied from the host, but the *search* is restricted to this
# directory through FONTCONFIG_FILE, so the result is deterministic even on a
# machine with hundreds of fonts installed.
FIXTURE="$TMP/fonts"
mkdir -p "$FIXTURE"
pick() {
    local family="$1" target="$2"
    local file
    file="$(fc-list "$family" file 2>/dev/null | head -1 | sed 's/: *$//' | tr -d '"')"
    [[ -f "$file" ]] || return 1
    install -D -m 0644 "$file" "$FIXTURE/$target"
}
pick "Inter" "inter/Inter-Regular.otf" || fail "the host has no Inter font to fixture"
pick "JetBrains Mono" "jetbrains/JetBrainsMono-Regular.ttf" \
    || fail "the host has no JetBrains Mono font to fixture"
pick "Noto Sans CJK SC" "noto/NotoSansCJK-Regular.ttc" \
    || fail "the host has no Noto Sans CJK font to fixture"
pick "DejaVu Sans" "dejavu/DejaVuSans.ttf" || fail "the host has no DejaVu Sans font"
pick "DejaVu Sans Mono" "dejavu/DejaVuSansMono.ttf" \
    || fail "the host has no DejaVu Sans Mono font"

fixture_conf="$TMP/fixture-fonts.conf"
cat >"$fixture_conf" <<CONF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir>$FIXTURE</dir>
  <cachedir>$TMP/cache</cachedir>
</fontconfig>
CONF
mkdir -p "$TMP/cache"

# ---- 1. build the extension ------------------------------------------------
EXT="$TMP/extension"
FONTCONFIG_FILE="$fixture_conf" \
    AURORA_FONT_SOURCES="$FIXTURE" \
    "$BUILD" --out "$EXT" --branch 24.08 >"$TMP/build.log" 2>&1 \
    || { cat "$TMP/build.log" >&2; fail "the build failed"; }

[[ -f "$EXT/metadata" ]] || fail "no metadata was written"
grep -q '^name=org.freedesktop.Platform.fonts.Aurora$' "$EXT/metadata" \
    || fail "the extension is not named org.freedesktop.Platform.fonts.Aurora"
grep -q '^runtime=org.freedesktop.Platform/x86_64/24.08$' "$EXT/metadata" \
    || fail "the extension does not extend the platform runtime"

# Every family must be inside `files/share/fonts`, which is the path Flatpak
# overlays onto /usr/share inside the sandbox.
for file in inter/Inter-Regular.otf jetbrains/JetBrainsMono-Regular.ttf \
    noto/NotoSansCJK-Regular.ttc dejavu/DejaVuSans.ttf dejavu/DejaVuSansMono.ttf; do
    [[ -f "$EXT/files/share/fonts/aurora/$file" ]] \
        || fail "the extension is missing $file (tree: $(find "$EXT" -type f | head -5))"
done
[[ -f "$EXT/files/share/fontconfig/aurora-flatpak-fonts.conf" ]] \
    || fail "the extension carries no fontconfig snippet"

# ---- 2. fontconfig resolves the injected families --------------------------
# Point fontconfig at exactly the extension's font directory. This is the same
# directory the runtime makes visible as /usr/share/fonts, so a hit here means
# a Flatpak app would find the font too.
sandbox_conf="$TMP/sandbox-fonts.conf"
cat >"$sandbox_conf" <<CONF
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir>$EXT/files/share/fonts</dir>
  <cachedir>$TMP/sandbox-cache</cachedir>
</fontconfig>
CONF
mkdir -p "$TMP/sandbox-cache"

families="$(FONTCONFIG_FILE="$sandbox_conf" fc-list : family 2>/dev/null)"
for wanted in "Inter" "JetBrains Mono" "Noto Sans CJK SC" "DejaVu Sans"; do
    grep -q "$wanted" <<<"$families" \
        || fail "fontconfig cannot see '$wanted' through the extension layout"
done

# ---- 3. a missing family fails the build -----------------------------------
# Remove Noto from the fixture and require the script to refuse.
rm -rf "$FIXTURE/noto"
if FONTCONFIG_FILE="$fixture_conf" AURORA_FONT_SOURCES="$FIXTURE" \
    "$BUILD" --out "$TMP/incomplete" >"$TMP/incomplete.log" 2>&1; then
    fail "the build succeeded with Noto Sans CJK missing"
fi
grep -q "missing font families" "$TMP/incomplete.log" \
    || fail "the failure does not name the missing family: $(cat "$TMP/incomplete.log")"

# A source directory with no fonts at all is also a failure, not an empty
# extension.
EMPTY="$TMP/empty"
mkdir -p "$EMPTY"
empty_conf="$TMP/empty-fonts.conf"
cat >"$empty_conf" <<CONF
<?xml version="1.0"?>
<fontconfig><dir>$EMPTY</dir><cachedir>$TMP/empty-cache</cachedir></fontconfig>
CONF
if FONTCONFIG_FILE="$empty_conf" AURORA_FONT_SOURCES="$EMPTY" \
    "$BUILD" --out "$TMP/nothing" >/dev/null 2>&1; then
    fail "the build succeeded with no fonts at all"
fi

# ---- 4. the first-boot installer -------------------------------------------
# The image ships the tree; a oneshot exports it into a repo and installs the
# extension for the system installation. A fake `flatpak` records the calls so
# the unit's behaviour is checkable without a real Flatpak.
INSTALLER="$ROOT/resources/aurora-flatpak-fonts.sh"
[[ -x "$INSTALLER" ]] || fail "$INSTALLER is missing or not executable"

FAKEBIN="$TMP/bin"
mkdir -p "$FAKEBIN"
cat >"$FAKEBIN/flatpak" <<'FAKE'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$FAKE_LOG"
case "$1" in
list)
    # `flatpak list --runtime --columns=ref`: the platform runtime is always
    # present; FAKE_EXT_INSTALLED=1 also lists the Aurora extension ref.
    if [[ "$*" == *"--columns=ref"* ]]; then
        echo "org.freedesktop.Platform/x86_64/24.08"
        if [[ "${FAKE_EXT_INSTALLED:-0}" == "1" ]]; then
            echo "org.freedesktop.Platform.fonts.Aurora/x86_64/24.08"
        fi
    fi
    ;;
build-export)
    target="$3/refs/heads/runtime/org.freedesktop.Platform.fonts.Aurora/$(uname -m)"
    mkdir -p "$target"
    echo commit >"$target/$5"
    ;;
info)
    case "$3" in
        --show-origin) echo aurora-origin ;;
        --show-commit) echo commit ;;
        --show-location) echo "$AURORA_FONT_TREE" ;;
    esac ;;
remotes) printf 'aurora-origin\tfile://%s\n' "$AURORA_FONT_REPO" ;;
install) exit 0 ;;
esac
exit 0
FAKE
chmod 0755 "$FAKEBIN/flatpak"
export FAKE_LOG="$TMP/flatpak.log"

run_installer() {
    : >"$FAKE_LOG"
    env PATH="$FAKEBIN:$PATH" \
        AURORA_FONT_TREE="$EXT" \
        AURORA_FONT_REPO="$TMP/repo" \
        AURORA_FONT_BRANCH=24.08 \
        "$INSTALLER" >>"$TMP/installer.log" 2>&1
}

run_installer || { cat "$TMP/installer.log" >&2; fail "the first-boot installer failed"; }
# The extension is a runtime, but its payload lives in files/.
grep -q "build-export --files=files $TMP/repo $EXT 24.08" "$FAKE_LOG" \
    || fail "the export call is wrong: $(cat "$FAKE_LOG")"
grep -q "install --system --noninteractive $TMP/repo org.freedesktop.Platform.fonts.Aurora//24.08" \
    "$FAKE_LOG" || fail "the install call is wrong: $(cat "$FAKE_LOG")"

command_line="$(grep '^build-export ' "$FAKE_LOG")"
# Already installed: no second export or install.
: >"$FAKE_LOG"
env PATH="$FAKEBIN:$PATH" FAKE_EXT_INSTALLED=1 \
    AURORA_FONT_TREE="$EXT" AURORA_FONT_REPO="$TMP/repo" \
    "$INSTALLER" >>"$TMP/installer.log" 2>&1 \
    || fail "the installer failed when the extension was already present"
if grep -Eq "^(install|build-export|update) " "$FAKE_LOG"; then
    fail "the installer reinstalled an extension that was already there"
fi

# The fake cannot catch Flatpak trying to export usr/ for [Runtime] metadata.
# Replay the exact export, then deploy offline into an isolated installation.
if command -v flatpak >/dev/null; then
    read -r -a export_args <<<"$command_line"
    export_args[2]="$TMP/real-repo"
    flatpak "${export_args[@]}" >/dev/null
    env XDG_DATA_HOME="$TMP/flatpak-data" XDG_CONFIG_HOME="$TMP/flatpak-config" \
        XDG_CACHE_HOME="$TMP/flatpak-cache" \
        flatpak install --user --no-deps --noninteractive "$TMP/real-repo" \
        org.freedesktop.Platform.fonts.Aurora//24.08
    bash "$ROOT/scripts/test-flatpak-font-sync.sh" "$INSTALLER" "$EXT"
fi

# No runtime: skip cleanly instead of failing the boot.
: >"$FAKE_LOG"
cat >"$FAKEBIN/flatpak" <<'FAKE'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$FAKE_LOG"
exit 0
FAKE
chmod 0755 "$FAKEBIN/flatpak"
env PATH="$FAKEBIN:$PATH" AURORA_FONT_TREE="$EXT" \
    AURORA_FONT_REPO="$TMP/repo2" "$INSTALLER" >>"$TMP/installer.log" 2>&1 \
    || fail "the installer failed on a machine with no runtime"
[[ ! -d "$TMP/repo2" ]] || fail "the installer created a repo without a runtime"

# Missing tree: nothing to do, exit 0.
env PATH="$FAKEBIN:$PATH" AURORA_FONT_TREE="$TMP/absent" \
    AURORA_FONT_REPO="$TMP/repo3" "$INSTALLER" >>"$TMP/installer.log" 2>&1 \
    || fail "the installer failed with no tree"

# The shipped unit must order itself before the update service and be enabled
# on multi-user.
grep -q '^Before=aurora-updated.service$' \
    resources/systemd/aurora-flatpak-fonts.service \
    || fail "the unit does not run before aurora-updated"
grep -q '^WantedBy=multi-user.target$' \
    resources/systemd/aurora-flatpak-fonts.service \
    || fail "the unit is not enabled on boot"

echo "Flatpak font test passed: extension layout, sandbox fontconfig resolution, metadata, first-boot install, missing-family failure"
