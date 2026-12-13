#!/usr/bin/env bash
# Local Flatpak repository and first-boot preinstall (N7).
#
# The image ships Chromium and three default apps as a local Flatpak repository
# so a fresh install works offline. Fetching that content needs Flathub, so the
# real build runs on a networked machine; what is verified here is everything
# that does not need the network:
#
#   1. `--check` prints the plan (apps, remote, architecture) and touches
#      nothing — this is the CI-safe half of the build script;
#   2. the image ships the signed sideload repository at the documented path;
#   3. the first-boot installer registers Flathub, installs only the
#      missing apps, and is idempotent (driven by a fake `flatpak`);
#   4. older installs can fall back to Flathub, while test builds with the
#      explicit skip flag suppress automatic preinstallation.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

BUILD="$ROOT/scripts/build-local-flatpak-repo.sh"
INSTALLER="$ROOT/resources/aurora-flatpak-preinstall.sh"
[[ -x "$BUILD" ]] || {
    echo "Flatpak local repo test failed: $BUILD is missing or not executable" >&2
    exit 1
}
[[ -x "$INSTALLER" ]] || {
    echo "Flatpak local repo test failed: $INSTALLER is missing or not executable" >&2
    exit 1
}

TMP="$(mktemp -d /tmp/aurora-flatpak-local.XXXXXX)"
cleanup() {
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Flatpak local repo test failed: $1" >&2
    exit 1
}

# ---- 1. the plan ------------------------------------------------------------
plan="$("$BUILD" --check --out "$TMP/check-only")"
for app in org.chromium.Chromium org.gnome.Loupe org.gnome.Showtime \
    org.gnome.Decibels; do
    grep -qx "  $app" <<<"$plan" || fail "the plan does not list $app: $plan"
done
if grep -qx '  org.gnome.TextEditor' <<<"$plan"; then
    fail "the plan still bundles a second text editor"
fi
grep -q 'resolved from each app' <<<"$plan" || fail "the plan does not resolve current runtimes"
grep -q "check only: nothing was downloaded" <<<"$plan" \
    || fail "--check did not state that it wrote nothing: $plan"
[[ ! -e "$TMP/check-only" ]] || fail "--check wrote output"

# ---- 2. the repository layout the image ships ------------------------------
grep -qF 'mv -- "$BUILD_DIR/offline/.ostree/repo" "$OUT/repo"' "$BUILD" \
    || fail "the build does not place the OSTree repo at <out>/repo"
grep -qF 'flatpak create-usb --user' "$BUILD" \
    || fail "the build does not preserve official signed refs for offline installs"
# The image must ship the repository and the installer at the documented paths.
grep -qF 'cp -a "$FLATPAK_REPO" "$DESTDIR/usr/share/aurora/flatpak-repo"' \
    image/install-aurora.sh \
    || fail "the image layout does not ship the local repository"
# The enable line wraps across several `systemctl enable` arguments, so the
# unit name is matched on its own rather than as one contiguous string.
grep -qF 'aurora-flatpak-preinstall.service' image/Containerfile \
    || fail "the image does not enable the preinstall unit"
grep -A 3 -F 'RUN systemctl enable aurora-updated.service' image/Containerfile \
    | grep -qF 'aurora-flatpak-preinstall.service' \
    || fail "the preinstall unit is not part of the enable command"
grep -qF 'source=image/flatpak-repo,target=/run/aurora-flatpak-build' image/Containerfile \
    || fail "the Containerfile does not mount the local repository during the build"
grep -qF '/usr/bin/aurora-flatpak-preinstall --check' image/Containerfile \
    || fail "the Containerfile does not verify the default Flatpak deployments"
grep -qF 'build-local-flatpak-repo.sh' scripts/build-image.sh \
    || fail "the image build does not build the local repository"

UNIT=resources/systemd/aurora-flatpak-preinstall.service
grep -q '^Type=exec$' \
    "$UNIT" \
    || fail "a download could hold up the graphical session"

# An explicitly skipped build keeps the unit enabled so later deployments can
# repair the installation, but the marker prevents the boot-time transaction.
skip_marker=/usr/share/aurora/skip-flatpak-preinstall
sed -n '/if \[ "\$AURORA_SKIP_FLATPAK_REPO" != 1 \]; then/,/^    fi$/p' image/Containerfile \
    | grep -A 1 -F 'else' | grep -qF "install -m 0644 /dev/null $skip_marker" \
    || fail "the skipped build does not set the preinstall marker"
grep -qxF "ConditionPathExists=!$skip_marker" "$UNIT" \
    || fail "the boot service ignores the preinstall skip marker"
grep -qxF 'Restart=on-failure' "$UNIT" \
    || fail "the boot service does not retry failed repairs"

# ---- 3. the first-boot installer with a fake flatpak ----------------------
# A synthetic repository directory is enough: the fake answers every query.
REPO="$TMP/repo"
mkdir -p "$REPO/repo"
FAKEBIN="$TMP/bin"
mkdir -p "$FAKEBIN"
cat >"$FAKEBIN/flatpak" <<'FAKE'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$FAKE_LOG"
case "$1" in
--default-arch) printf '%s\n' x86_64 ;;
info)
    if [[ "$*" == *org.gnome.TextEditor* ]] && [[ "${FAKE_LEGACY_EDITOR:-0}" == 1 ]]; then
        printf '%s\n' flathub
    fi
    ;;
remote-list)
    [[ "${FAKE_REMOTE:-0}" == "1" ]] && echo "flathub"
    ;;
list)
    if [[ "$*" == *"--columns=application"* ]]; then
        # FAKE_INSTALLED is a space-separated list of already-installed apps.
        for app in ${FAKE_INSTALLED:-}; do echo "$app"; done
    fi
    ;;
install)
    if [[ "$*" == *" --sideload-repo="* ]]; then
        exit "${FAKE_LOCAL_STATUS:-0}"
    fi
    exit "${FAKE_FLATHUB_STATUS:-0}"
    ;;
remote-add | remote-modify)
    exit 0
    ;;
esac
exit 0
FAKE
chmod 0755 "$FAKEBIN/flatpak"
export FAKE_LOG="$TMP/flatpak.log"

run() {
    : >"$FAKE_LOG"
    env PATH="$FAKEBIN:$PATH" AURORA_FLATPAK_REPO="$REPO" \
        AURORA_FLATPAK_STATE="$TMP/state" \
        "$@" "$INSTALLER" >>"$TMP/installer.log" 2>&1
}

# 3a. nothing installed: register the remote and install the default apps.
run env FAKE_LEGACY_EDITOR=1 || { cat "$TMP/installer.log" >&2; fail "the installer failed on a clean system"; }
grep -qx 'uninstall --system --noninteractive -y app/org.gnome.TextEditor/x86_64/stable' "$FAKE_LOG" \
    || fail "the legacy system editor was not migrated"
grep -q "remote-add --system --if-not-exists flathub " "$FAKE_LOG" \
    || fail "Flathub was not registered: $(cat "$FAKE_LOG")"
grep -qF "install --system --noninteractive -y --sideload-repo=$REPO/repo flathub " "$FAKE_LOG" \
    || fail "the apps were not sideloaded from the local repository: $(cat "$FAKE_LOG")"
for app in org.chromium.Chromium org.gnome.Loupe org.gnome.Showtime \
    org.gnome.Decibels; do
    grep -q "$app" "$FAKE_LOG" || fail "$app was not requested: $(cat "$FAKE_LOG")"
done

# 3b. everything installed: no install call at all.
run env FAKE_LEGACY_EDITOR=1 FAKE_INSTALLED="org.chromium.Chromium org.gnome.Loupe org.gnome.Showtime org.gnome.Decibels"
if grep -q '^uninstall ' "$FAKE_LOG"; then
    fail "the legacy editor migration ran again"
fi
if grep -q "^install " "$FAKE_LOG"; then
    fail "the installer reinstalled apps that were already there: $(cat "$FAKE_LOG")"
fi
grep -q "all default apps are installed" "$TMP/installer.log" \
    || fail "the installer did not report the installed state"

# 3c. partially installed: only the missing ones are requested.
run env FAKE_INSTALLED="org.chromium.Chromium"
install_line="$(grep "^install " "$FAKE_LOG" || true)"
[[ -n "$install_line" ]] || fail "no install call for a partial system"
[[ "$install_line" != *"org.chromium.Chromium"* ]] \
    || fail "an installed app was requested again: $install_line"
for app in org.gnome.Loupe org.gnome.Showtime org.gnome.Decibels; do
    [[ "$install_line" == *"$app"* ]] || fail "$app is missing from the install: $install_line"
done

# 3d. an existing Flathub remote is reused.
run env FAKE_REMOTE=1 || fail "the installer failed with the remote present"
grep -q "remote-modify --system --collection-id=org.flathub.Stable flathub" "$FAKE_LOG" \
    || fail "the existing remote was not configured for sideloads"
if grep -q "^remote-add " "$FAKE_LOG"; then
    fail "the installer re-added a remote that already existed"
fi

# 3e. a failing install is reported, not swallowed.
if run env FAKE_LOCAL_STATUS=1 FAKE_FLATHUB_STATUS=1; then
    fail "the installer reported success when flatpak failed"
fi
grep -q "could not be installed" "$TMP/installer.log" \
    || fail "the failure was not explained"
grep -q '^install --system --noninteractive -y flathub org.chromium.Chromium' "$FAKE_LOG" \
    || fail "a failed local install did not try Flathub"

if run env AURORA_FLATPAK_OFFLINE_ONLY=1 FAKE_LOCAL_STATUS=1; then
    fail "the build accepted an incomplete offline repository"
fi
if grep -q '^install --system --noninteractive -y flathub' "$FAKE_LOG"; then
    fail "the offline build tried installing from the network"
fi

# 3f. no repository: use the official remote.
run env AURORA_FLATPAK_REPO="$TMP/absent" AURORA_FLATHUB_REPO="$TMP/missing.flatpakrepo" \
    || fail "the installer failed with no repository"
grep -q "no local repository at $TMP/absent" "$TMP/installer.log" \
    || fail "the fallback was not explained"
grep -q '^remote-add --system --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo$' \
    "$FAKE_LOG" || fail "the official Flathub descriptor was not used"
grep -q '^install --system --noninteractive -y flathub org.chromium.Chromium' "$FAKE_LOG" \
    || fail "Chromium was not installed from Flathub"

# 3g. no flatpak: skip cleanly.
NOFLATPAK="$TMP/noflatpak"
mkdir -p "$NOFLATPAK"
env PATH="$NOFLATPAK" AURORA_FLATPAK_REPO="$REPO" \
    "$INSTALLER" >>"$TMP/installer.log" 2>&1 \
    || fail "the installer failed without flatpak"
grep -q "flatpak is not installed" "$TMP/installer.log" \
    || fail "the missing-flatpak skip was not explained"

echo "Flatpak local repo test passed: plan, repo layout, first-boot install (clean/partial/complete), skip paths"
