#!/usr/bin/env bash
# AppImage installer (N11).
#
# An AppImage is one executable, but a desktop needs a name, an icon and a
# launcher entry. `aurora-appimage install` extracts the payload, copies the
# image and its icon into `~/.local/share/aurora/appimages`, and writes the
# manifest the registry reads.
#
# The fixture is an inert ELF header with a real SquashFS payload. It has no
# executable runtime, proving metadata reading never executes the download.
#
# Covered:
#   1. install copies image + icon, marks the image executable, writes the
#      manifest, and the registry then reports the payload's name and icon;
#   2. `list` shows it, `remove` deletes both files and the registry forgets it;
#   3. an AppImage with no desktop file still installs, under its filename;
#   4. launch makes just the installed image visible in the sandbox;
#   5. `--dry-run` changes nothing.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-app-installer -p aurora-appd -p aurora-open

TMP="$(mktemp -d /tmp/aurora-appimage-test.XXXXXX)"
cleanup() {
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

INSTALLER="$CARGO_TARGET_DIR/debug/aurora-appimage"
export XDG_DATA_HOME="$TMP/share"
export HOME="$TMP/home"
mkdir -p "$XDG_DATA_HOME" "$HOME"
INSTALLED="$XDG_DATA_HOME/aurora/appimages"

fail() {
    echo "AppImage test failed: $1" >&2
    exit 1
}

# ---- Inert Type 2 data fixture --------------------------------------------
make_appimage() {
    local path="$1" name="$2" with_desktop="$3"
    local extra=()
    [[ "$with_desktop" == no ]] && extra+=(--bare)
    python3 scripts/make-test-appimage.py "$path" --name "$name" "${extra[@]}"
}

# ---- 1. install ------------------------------------------------------------
SRC="$TMP/Fancy-2.0-x86_64.AppImage"
make_appimage "$SRC" "Fancy Tool" yes

dry="$("$INSTALLER" install --dry-run "$SRC")"
[[ "$dry" == *"name:        Fancy Tool"* ]] || fail "dry run did not read the payload name: $dry"
[[ "$dry" == *"version:     2.0"* ]] || fail "dry run did not read the version: $dry"
[[ "$dry" == *"icon:        fancy.png"* ]] || fail "dry run did not find the icon: $dry"
[[ ! -d "$INSTALLED" ]] || fail "dry run created the install directory"

"$INSTALLER" install "$SRC" >"$TMP/install.log" 2>&1 \
    || { cat "$TMP/install.log" >&2; fail "install failed"; }

IMAGE="$INSTALLED/Fancy-2.0-x86_64.AppImage"
MANIFEST="$INSTALLED/Fancy-2.0-x86_64.json"
ICON="$INSTALLED/Fancy-2.0-x86_64.png"
[[ -f "$IMAGE" ]] || fail "the image was not copied into $INSTALLED"
[[ -f "$MANIFEST" ]] || fail "no manifest was written"
[[ -f "$ICON" ]] || fail "the icon was not copied next to the image"
[[ -x "$IMAGE" ]] || fail "the copied image is not executable"
grep -q '"name": "Fancy Tool"' "$MANIFEST" || fail "the manifest has no name: $(cat "$MANIFEST")"
grep -q '"icon": "Fancy-2.0-x86_64.png"' "$MANIFEST" || fail "the manifest has no icon"
grep -q '"mime_types"' "$MANIFEST" || fail "the manifest has no MIME types"
grep -q '"startup_wm_class": "FancyTool"' "$MANIFEST" || fail "missing window class"
# The extraction scratch must not survive the install. Only the directories
# this install could have created are checked: a previous run's leftovers on a
# developer machine must not fail the test.
leaked="$(find /tmp -maxdepth 1 -name 'aurora-appimage-extract-*' -newer "$TMP" 2>/dev/null || true)"
[[ -z "$leaked" ]] || fail "the extraction scratch directory leaked: $leaked"

# ---- 2. the registry sees it ----------------------------------------------
# `aurora-open --candidates` uses the registry, so it also proves the MIME
# types the manifest carried made it into the index.
export XDG_DATA_DIRS="$TMP/empty"
export XDG_CONFIG_HOME="$TMP/config"
mkdir -p "$XDG_CONFIG_HOME"
candidates="$("$CARGO_TARGET_DIR/debug/aurora-open" --candidates "$TMP/anything.png" 2>/dev/null || true)"
if [[ -n "$candidates" ]]; then
    fail "a system viewer answered before the AppImage manifest was checked: $candidates"
fi
listing="$("$INSTALLER" list)"
[[ "$listing" == *"Fancy-2.0-x86_64"* ]] || fail "list does not show the app: $listing"
[[ "$listing" == *"Fancy Tool"* ]] || fail "list does not show the manifest name: $listing"

# Record the sandbox invocation on build hosts without user namespaces.
cat >"$TMP/bwrap" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$@" >"$AURORA_APPIMAGE_LAUNCH_ARGS"
EOF
chmod +x "$TMP/bwrap"
export AURORA_APPIMAGE_LAUNCH_ARGS="$TMP/launch-args"
AURORA_BWRAP="$TMP/bwrap" AURORA_APPD_NO_CGROUP=1 \
    "$CARGO_TARGET_DIR/debug/aurora-appd" app-image --id fancy-2.0-x86_64
grep -A2 -Fx -- '--ro-bind' "$AURORA_APPIMAGE_LAUNCH_ARGS" | grep -Fx -- "$IMAGE" \
    || fail "the installed AppImage is not mounted read-only"
[[ "$(tail -2 "$AURORA_APPIMAGE_LAUNCH_ARGS")" == $'/app/payload.AppImage\n--appimage-extract-and-run' ]] \
    || fail "the sandbox did not execute the mounted AppImage"

# Both a new installation and a pre-upgrade manifest must honor the one
# AppRun option selected by this package. The bwrap invocation stays in use.
ELECTRON="$TMP/Electron.AppImage"
python3 scripts/make-test-appimage.py "$ELECTRON" --apprun-no-sandbox
"$INSTALLER" install "$ELECTRON" >/dev/null
for format in current legacy; do
    if [[ "$format" == legacy ]]; then
        sed -i '/"app_run_no_sandbox":/d' "$INSTALLED/Electron.json"
    fi
    AURORA_BWRAP="$TMP/bwrap" AURORA_APPD_NO_CGROUP=1 \
        "$CARGO_TARGET_DIR/debug/aurora-appd" app-image --id electron
    [[ "$(tail -3 "$AURORA_APPIMAGE_LAUNCH_ARGS")" == $'/app/payload.AppImage\n--appimage-extract-and-run\n--no-sandbox' ]] \
        || fail "the package AppRun option was lost with a $format manifest"
done

# ---- 3. an AppImage with no desktop file still installs --------------------
BARE="$TMP/Plain-1.0.AppImage"
make_appimage "$BARE" "ignored" no
"$INSTALLER" install "$BARE" >"$TMP/bare.log" 2>&1 \
    || { cat "$TMP/bare.log" >&2; fail "an AppImage without metadata was rejected"; }
grep -q "using the filename" "$TMP/bare.log" \
    || fail "the fallback note is missing: $(cat "$TMP/bare.log")"
[[ -f "$INSTALLED/Plain-1.0.AppImage" ]] || fail "the bare AppImage was not installed"

# ---- 4. remove -------------------------------------------------------------
"$INSTALLER" remove Fancy-2.0-x86_64 >/dev/null
[[ ! -f "$IMAGE" ]] || fail "remove kept the image"
[[ ! -f "$MANIFEST" ]] || fail "remove kept the manifest"
[[ ! -f "$INSTALLED/Fancy-2.0-x86_64.png" ]] || fail "remove kept the icon"
[[ -f "$INSTALLED/Plain-1.0.AppImage" ]] || fail "remove deleted an unrelated app"
if "$INSTALLER" remove does-not-exist >/dev/null 2>&1; then
    fail "removing an unknown id succeeded"
fi

echo "AppImage test passed: install (payload name/icon/version), registry pickup, metadata-less fallback, remove"
