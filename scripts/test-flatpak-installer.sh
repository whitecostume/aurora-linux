#!/usr/bin/env bash
# Exercise the real CLI against signed commits in a private offline repo. A
# fake flatpak could accept bad arguments or read a bundle with "flatpak info".
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-files -p aurora-open -p aurora-app-installer -p aurora-appd

TMP="$(mktemp -d /tmp/aurora-flatpak-install-test.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime" XDG_CONFIG_HOME="$TMP/config" XDG_DATA_HOME="$TMP/data"
export XDG_CACHE_HOME="$TMP/cache" AURORA_SESSION_FILE="$TMP/session.json"
export GNUPGHOME="$TMP/gnupg"
export FLATPAK_USER_DIR="$XDG_DATA_HOME/flatpak"
unset AURORA_APP_INSTALLER_PREVIEW AURORA_APPIMAGE_PREVIEW
mkdir -m 700 "$XDG_RUNTIME_DIR" "$GNUPGHOME"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME"
printf '%s\n' '{"dark":true,"reduce_motion":true}' >"$XDG_CONFIG_HOME/aurora/settings.json"

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"
BIN="$CARGO_TARGET_DIR/debug"
INSTALLER="$BIN/aurora-flatpak"
WINDOW="$BIN/aurora-app-installer"
COMP_PID="" APP_PID="" SERVER_PID=""
cleanup() {
    for pid in "$APP_PID" "$COMP_PID" "$SERVER_PID"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    done
    gpgconf --kill all
    rm -rf "$TMP"
}
trap cleanup EXIT
fail() {
    cat "$TMP/comp.log" "$TMP/app.log" 2>/dev/null || true
    echo "Flatpak installer test failed: $*" >&2
    exit 1
}

ARCH="$(flatpak --default-arch)"
PLATFORM="org.aurora.InstallerTest.Platform"
APP="org.aurora.InstallerTest.Example-App"
REPO="$TMP/repo"
gpg --batch --passphrase '' --quick-generate-key 'Aurora Installer Test' ed25519 sign 0
KEY="$(gpg --batch --with-colons --list-secret-keys | awk -F: '$1 == "fpr" {print $10}')"
gpg --batch --export "$KEY" >"$TMP/repo.gpg"
GPG_KEY="$(base64 -w0 "$TMP/repo.gpg")"
mkdir -p "$TMP/platform/files" "$TMP/platform/usr" "$TMP/app/files/bin" "$TMP/app/export"
printf '[Runtime]\nname=%s\n' "$PLATFORM" >"$TMP/platform/metadata"
touch "$TMP/platform/usr/marker" "$TMP/app/files/bin/example"
APP_INFO="$TMP/app/files/share/app-info"
mkdir -p "$APP_INFO/xmls" "$APP_INFO/icons/flatpak/64x64"
printf '<components><component type="desktop-application"><id>%s</id><name>Aurora Example</name></component></components>' "$APP" \
    | gzip >"$APP_INFO/xmls/$APP.xml.gz"
convert -size 64x64 xc:'#cf2651' "$APP_INFO/icons/flatpak/64x64/$APP.png"
cat >"$TMP/app/metadata" <<META
[Application]
name=$APP
runtime=$PLATFORM/$ARCH/1
sdk=$PLATFORM/$ARCH/1
command=example

[Context]
shared=network;
sockets=wayland;
filesystems=home;
META
flatpak build-export --runtime --gpg-homedir="$GNUPGHOME" --gpg-sign="$KEY" "$REPO" "$TMP/platform" 1 >/dev/null
flatpak build-export --gpg-homedir="$GNUPGHOME" --gpg-sign="$KEY" "$REPO" "$TMP/app" beta >/dev/null

BUNDLE="$TMP/Aurora Example.FLATPAK"
UPDATE="$TMP/Aurora Example Update.FLATPAK"
REF="$TMP/Aurora Example.FLATPAKREF"
flatpak build-bundle "$REPO" "$BUNDLE" "$APP" beta
printf 'updated\n' >"$TMP/app/files/bin/example"
flatpak build-export --gpg-homedir="$GNUPGHOME" --gpg-sign="$KEY" "$REPO" "$TMP/app" beta >/dev/null
flatpak build-bundle "$REPO" "$UPDATE" "$APP" beta
cat >"$REF" <<ENTRY
[Flatpak Ref]
Name=$APP
Title=Aurora Example
Branch=beta
Url=file://$REPO
RuntimeRepo=file://$TMP/runtime.flatpakrepo
GPGKey=$GPG_KEY
ENTRY
printf '[Flatpak Repo]\nTitle=Fixture\nUrl=file://%s\nGPGKey=%s\n' "$REPO" "$GPG_KEY" \
    >"$TMP/runtime.flatpakrepo"

summary="$("$INSTALLER" --describe "$REF")"
grep -Fq "id:        $APP" <<<"$summary" || fail "reference ID missing"
grep -Fq 'access:    unavailable in the reference file' <<<"$summary" || fail "misleading permission preview"
grep -Fq "runtime repository: file://$TMP/runtime.flatpakrepo" <<<"$summary" || fail "runtime repository missing"

summary="$("$INSTALLER" --describe "$BUNDLE")"
grep -Fq "id:        $APP" <<<"$summary" || fail "bundle ID missing"
grep -Fq "branch:    beta" <<<"$summary" || fail "bundle used the runtime branch"
grep -Fq "runtime:   $PLATFORM/1" <<<"$summary" || fail "bundle runtime missing"
grep -Fq 'Network access (high)' <<<"$summary" || fail "bundle permissions missing"

for name in broken.flatpakref broken.flatpak; do
    printf '[Application]\nname=%s\n' "$APP" >"$TMP/$name"
    if "$INSTALLER" --describe "$TMP/$name" >/dev/null 2>&1; then
        fail "invalid $name was accepted"
    fi
done

for file in "$REF" "$BUNDLE"; do
    launch="$("$BIN/aurora-open" --dry-run "$file")"
    [[ "$launch" == "$WINDOW \"$file\"" ]] || fail "wrong file opener: $launch"
done

run_window() {
    local scene="$1" file="$2" output="$OUT_DIR/frame-flatpak-$1.png"
    local socket="wayland-flatpak-$scene"
    shift 2
    local args=(--backend headless --size "${AURORA_TEST_SIZE:-1440x900}" --socket "$socket" --no-xwayland
        --screenshot "$output" --screenshot-frame "${AURORA_TEST_FRAME:-155}" --exit-after-ms 15000)
    if [[ "$scene" == design-* ]]; then
        args+=(--exit-after-frames 165)
    fi
    if [[ "$scene" != files ]]; then
        args+=(--test-place "${AURORA_TEST_PLACE:-439,229}")
    fi
    args+=("$@")
    rm -f "$output" "$AURORA_SESSION_FILE"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$BIN/aurora-comp" "${args[@]}" >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && break; sleep .02; done
    if [[ "$scene" == files ]]; then
        AURORA_FILES_START="$TMP" AURORA_FILES_OPEN="$file" WAYLAND_DISPLAY="$socket" \
            "$BIN/aurora-files" >"$TMP/app.log" 2>&1 &
    else
        WAYLAND_DISPLAY="$socket" "$BIN/aurora-open" "$file" >"$TMP/app.log" 2>&1 &
    fi
    APP_PID=$!
    wait "$COMP_PID" || fail "compositor stopped"
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""
    [[ -s "$output" ]] || fail "missing $output"
    grep -q "mapped window" "$TMP/comp.log" || fail "installer window did not map"
}

run_window files "$REF"
[[ "$(grep -c 'mapped window' "$TMP/comp.log")" == 2 ]] || fail "Files did not open the installer"
[[ ! -e "$FLATPAK_USER_DIR" ]] || fail "preview initialized the user Flatpak repository"
flatpak --user remote-add --gpg-import="$TMP/repo.gpg" fixture "file://$REPO"
flatpak --user install -y --noninteractive fixture "$PLATFORM//1" >/dev/null

run_window bundle-preview "$BUNDLE"
bundle_icon="$(convert "$OUT_DIR/frame-flatpak-bundle-preview.png" -format '%[hex:p{498,436}]' info:)"
[[ "$bundle_icon" == CF2651* ]] || fail "embedded bundle icon missing from the 40 px slot ($bundle_icon)"
# Permission rows are in the shared window's four-row viewport.
risk_ink="$(convert "$OUT_DIR/frame-flatpak-bundle-preview.png" -crop 512x72+464+522 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ if ($2+0 > 140 && $2-$3 > 40) n += $1+0 } END {print n+0}')"
(( risk_ink > 40 )) || fail "bundle risk rows missing ($risk_ink px)"
grep -q 'content=560x406 inset=24 file=24,130,512,84 actions=272,350,264,32' "$TMP/app.log" \
    || fail "shared window geometry missing"
if flatpak --user info "$APP" >/dev/null 2>&1; then
    fail "bundle preview installed the application"
fi

for format in bundle reference; do
    file="$BUNDLE"
    [[ "$format" != reference ]] || file="$REF"
    run_window "$format-installed" "$file" --test-click-frame 95 --test-click 905,629
    [[ "$(flatpak --user info --show-ref "$APP")" == "app/$APP/$ARCH/beta" ]] \
        || fail "$format did not deploy the expected ref"
    grep -q 'state=success' "$TMP/app.log" || fail "the $format window did not show success"
    if [[ "$format" == bundle ]]; then
        previous="$(flatpak --user info --show-commit "$APP")"
        run_window bundle-replace "$UPDATE" --test-click-frame 95 --test-click 905,629
        grep -q 'state=replace' "$TMP/app.log" || fail "replacement was not confirmed"
        grep -q 'state=success' "$TMP/app.log" || fail "bundle replacement did not complete"
        [[ "$(flatpak --user info --show-commit "$APP")" != "$previous" ]] || fail "replacement did not deploy the update"
        run_window bundle-same-version "$UPDATE" --test-click-frame 95 --test-click 905,629
        grep -q 'state=success' "$TMP/app.log" || fail "the same bundle commit should already be installed"
    fi
    flatpak --user uninstall -y --noninteractive "$APP" >/dev/null
    if [[ "$format" == bundle ]]; then
        flatpak --user uninstall -y --noninteractive "$PLATFORM" >/dev/null
        flatpak --user remote-delete fixture
    fi
done
flatpak --user info "$PLATFORM" >/dev/null || fail "reference did not install its runtime"

# Keep Flatpak blocked in dependency resolution until the user cancels. Use a
# separate ref and a loopback listener so the test requires no external network.
python3 - "$TMP" <<'PY' &
import pathlib
import sys
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

root = pathlib.Path(sys.argv[1])

class Stall(BaseHTTPRequestHandler):
    def do_GET(self):
        (root / 'remote-request').touch()
        time.sleep(3)
        self.send_error(404)

server = ThreadingHTTPServer(('127.0.0.1', 0), Stall)
(root / 'remote-port').write_text(str(server.server_port))
server.serve_forever()
PY
SERVER_PID=$!
for _ in {1..100}; do [[ -s "$TMP/remote-port" ]] && break; sleep .02; done
port="$(cat "$TMP/remote-port")"
STALLED="$TMP/stalled.flatpakref"
sed -e "s|^RuntimeRepo=.*|RuntimeRepo=http://127.0.0.1:$port/runtime.flatpakrepo|" \
    -e "s|^Name=.*|Name=$APP-Cancel|" \
    "$REF" >"$STALLED"
AURORA_TEST_FRAME=365 run_window reference-cancelled "$STALLED" --test-click-frame 95 --test-click 905,629 \
    --test-click 773,629 --test-click 905,629
[[ -e "$TMP/remote-request" ]] || fail "the Flatpak transaction never reached the remote"
grep -q 'state=cancel-confirm' "$TMP/app.log" || fail "cancel confirmation did not open"
grep -q 'state=cancelled' "$TMP/app.log" || fail "Flatpak did not report cancellation"
if flatpak --user info "$APP-Cancel" >/dev/null 2>&1; then
    fail "the cancelled application was deployed"
fi

# The success button must use appd and select the exact ref just installed.
cat >"$TMP/flatpak-launch" <<'SH'
#!/bin/sh
printf '%s\n' "$@" >"$AURORA_TEST_FLATPAK_ARGS"
SH
chmod +x "$TMP/flatpak-launch"
AURORA_FLATPAK="$TMP/flatpak-launch" AURORA_TEST_FLATPAK_ARGS="$TMP/launch-args" \
    AURORA_APPD_NO_CGROUP=1 run_window bundle-open "$UPDATE" \
        --test-click-frame 95 --test-click 905,629 --test-click 905,629
for argument in run --user "--arch=$ARCH" --branch=beta "$APP"; do
    grep -Fxq -- "$argument" "$TMP/launch-args" || fail "success launch missed $argument"
done

# The design delivery is read in place. Run all native captures even on
# build machines without the external checkout.
source scripts/lib-design.sh
DESIGN=""
if studio=$(design_dir); then DESIGN="$studio/screens/app-installer"; fi
PREVIEW="$TMP/Aurora Notes.flatpak"
REFERENCE_PREVIEW="$TMP/Aurora Notes.flatpakref"
RUNTIME_PREVIEW="$TMP/Aurora Platform.flatpak"
touch "$PREVIEW" "$REFERENCE_PREVIEW" "$RUNTIME_PREVIEW"
preview() {
    local scene="$1" state="$2" settings="$3" file="${4:-$PREVIEW}"
    printf '%s\n' "$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    AURORA_APP_INSTALLER_PREVIEW="$state" run_window "design-$scene" "$file"
    local output="$OUT_DIR/frame-flatpak-design-$scene.png" x=440 y=264
    if [[ "${AURORA_TEST_SIZE:-}" == 800x600 ]]; then x=120; y=114; fi
    if [[ -n "$DESIGN" && -f "$DESIGN/$scene.png" ]]; then
        convert "$output" -crop "560x406+$x+$y" +repage "$TMP/native.png"
        convert "$DESIGN/$scene.png" -crop "560x406+$x+$y" +repage "$TMP/design.png"
        local error
        error="$(compare -metric MAE "$TMP/native.png" "$TMP/design.png" null: 2>&1 || true)"
        error="${error#*(}"
        error="${error%)*}"
        awk -v value="$error" 'BEGIN {exit !(value+0 < 0.035)}' \
            || fail "$scene differs from design ($error)"
    fi
}
for theme in dark light; do
    dark=true; [[ "$theme" != light ]] || dark=false
    for state in checking confirm replace installing success error cancel-confirm cancelled; do
        preview "flatpak-$state-$theme" "$state" "{\"dark\":$dark,\"accent\":2}"
    done
    preview "reference-confirm-$theme" confirm "{\"dark\":$dark,\"accent\":2}" "$REFERENCE_PREVIEW"
done
for accent in 0 1 2 3; do preview "accent-$accent" confirm "{\"accent\":$accent}"; done
AURORA_APP_INSTALLER_PHASE=resolve preview resolve installing '{}' "$REFERENCE_PREVIEW"
AURORA_APP_INSTALLER_PHASE=deploy preview deploy installing '{}'
AURORA_APP_INSTALLER_LONG=1 preview permissions-scroll confirm '{}'
preview runtime-success success '{}' "$RUNTIME_PREVIEW"
preview reduced-motion installing '{"reduce_motion":true}'
preview reduced-transparency confirm '{"reduce_transparency":true}'
AURORA_TEST_SIZE=800x600 AURORA_TEST_PLACE=119,79 preview 800x600 confirm '{}'
for lang in de pt-BR; do preview "lang-$lang" confirm "{\"language\":\"$lang\"}"; done

echo "Flatpak installer test passed: Files confirmation, permissions, both installs, runtime, replacement, cancel and sandbox launch"
