#!/usr/bin/env bash
# AppImage installer: delivered geometry at 1440x900, themes/states and the
# actual Files -> aurora-open -> confirmation -> worker -> registry flow.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-files -p aurora-open -p aurora-app-installer -p aurora-appd
TMP="$(mktemp -d /tmp/aurora-appimage-ui.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime" XDG_CONFIG_HOME="$TMP/config" XDG_DATA_HOME="$TMP/data"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -m 700 "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME"
mkdir -p "$XDG_CONFIG_HOME/aurora" out
bash scripts/install-assets.sh --destdir "$TMP/assets" --only wallpapers >/dev/null
export XDG_DATA_DIRS="$TMP/assets/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
mkdir -p "$XDG_DATA_HOME/aurora"
ln -s "$TMP/assets/usr/share/backgrounds/aurora" "$XDG_DATA_HOME/aurora/backgrounds"
COMP_PID="" APP_PID=""
cleanup() {
    for pid in "$APP_PID" "$COMP_PID"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi
    done
    rm -rf "$TMP"
}
trap cleanup EXIT
fail() { cat "$TMP/comp.log" "$TMP/app.log" >&2; echo "AppImage UI failed: $*" >&2; exit 1; }
SRC="$TMP/Aurora Notes-1.2-x86_64.AppImage"
python3 scripts/make-test-appimage.py "$SRC"
run_scene() {
    local name="$1" preview="$2" settings="$3" mode="${4:-preview}" size="${5:-1440x900}"
    printf '%s\n' "$settings" >"$XDG_CONFIG_HOME/aurora/settings.json"
    rm -f "$AURORA_SESSION_FILE"
    local args=(--backend headless --size "$size" --no-xwayland --socket appimage-ui
        --test-place 439,229 --screenshot "out/frame-appimage-$name.png" --exit-after-ms 10000)
    local capture_frame=70
    if [[ "$size" == 800x600 ]]; then
        args=(--backend headless --size "$size" --no-xwayland --socket appimage-ui
            --test-place 119,79 --screenshot "out/frame-appimage-$name.png" --exit-after-ms 10000)
    fi
    if [[ "$mode" == open-app ]]; then
        args+=(--test-click-frame 40 --test-click 905,629 --test-click 905,629)
        capture_frame=100
    elif [[ "$mode" == install || "$mode" == invalid ]]; then
        args+=(--test-click-frame 40 --test-click 905,629)
    elif [[ "$mode" == cancel-running || "$mode" == cancel-dialog || "$mode" == continue-running ]]; then
        args+=(--test-click-frame 40 --test-click 905,629 --test-click 773,629)
        if [[ "$mode" == cancel-running ]]; then args+=(--test-click 905,629); capture_frame=130; fi
        if [[ "$mode" == cancel-dialog ]]; then capture_frame=95; fi
        if [[ "$mode" == continue-running ]]; then args+=(--test-click 773,629); capture_frame=370; fi
    elif [[ "$mode" == cancel ]]; then
        args+=(--test-click-frame 40 --test-click 773,629)
    fi
    args+=(--screenshot-frame "$capture_frame")
    "$CARGO_TARGET_DIR/debug/aurora-comp" "${args[@]}" >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    for _ in {1..100}; do [[ -S "$XDG_RUNTIME_DIR/appimage-ui" ]] && break; sleep .02; done
    if [[ "$mode" == files ]]; then
        AURORA_FILES_START="$TMP" AURORA_FILES_OPEN="$SRC" WAYLAND_DISPLAY=appimage-ui \
            "$CARGO_TARGET_DIR/debug/aurora-files" >"$TMP/app.log" 2>&1 &
    else
        AURORA_APPIMAGE_PREVIEW="$preview" WAYLAND_DISPLAY=appimage-ui \
            "$CARGO_TARGET_DIR/debug/aurora-app-installer" "$SRC" >"$TMP/app.log" 2>&1 &
    fi
    APP_PID=$!
    wait "$COMP_PID" || fail "compositor stopped"
    COMP_PID=""
    # Let a Wayland disconnect run the window's worker cleanup before using
    # SIGTERM as a fallback; signals do not run Rust destructors.
    for _ in {1..100}; do kill -0 "$APP_PID" 2>/dev/null || break; sleep .02; done
    kill "$APP_PID" 2>/dev/null || true; wait "$APP_PID" 2>/dev/null || true; APP_PID=""
    [[ -s "out/frame-appimage-$name.png" ]] || fail "no screenshot"
    grep -q 'content=560x406 inset=24 file=24,130,512,84 actions=272,350,264,32' "$TMP/app.log" || fail "layout contract missing"
    if [[ "$mode" == preview ]]; then
        # Check stable card interior and 32 px primary action, independent of text.
        local sample px=910 py=632
        [[ "$size" == 800x600 ]] && px=590 && py=482
        sample="$(convert "out/frame-appimage-$name.png" -format "%[pixel:p{$px,$py}]" info:)"
        [[ -n "$sample" ]] || fail "action outside reference viewport"
        # Uniform interior pixels on either side of the delivered 84 px
        # file card catch a shifted or missing card even if labels draw.
        local ox=440 oy=264
        [[ "$size" == 800x600 ]] && ox=120 && oy=114
        local patch="$(convert "out/frame-appimage-$name.png" -format "%[pixel:p{$((ox+500)),$((oy+140))}]" info:)"
        local before="$(convert "out/frame-appimage-$name.png" -format "%[pixel:p{$((ox+500)),$((oy+125))}]" info:)"
        local after="$(convert "out/frame-appimage-$name.png" -format "%[pixel:p{$((ox+500)),$((oy+220))}]" info:)"
        [[ "$patch" != "$before" && "$before" == "$after" ]] || fail "file card boundaries differ"
        # Compare the client rectangle directly against the external delivery
        # when available; no reference HTML/PNG is copied into this repository.
        local design="/mnt/d/githubs/Aurora_Design/aurora-studio/screens/appimage-$name.png"
        if [[ -f "$design" && "$size" == 1440x900 ]]; then
            convert "out/frame-appimage-$name.png" -crop 560x406+440+264 +repage "$TMP/native.png"
            convert "$design" -crop 560x406+440+264 +repage "$TMP/design.png"
            local error="$(compare -metric MAE "$TMP/native.png" "$TMP/design.png" null: 2>&1 || true)"
            error="${error#*(}";error="${error%)*}"
            awk -v value="$error" 'BEGIN {exit !(value+0 < 0.035)}' || fail "client differs from design ($error)"
        fi
    elif [[ "$mode" == install ]]; then
        grep -q 'state=success' "$TMP/app.log" || fail "confirmed install did not finish"
        local icon
        icon="$(convert "out/frame-appimage-$name.png" -format '%[hex:p{498,436}]' info:)"
        [[ "$icon" == CF2651* ]] || fail "the package PNG did not fill the 40 px icon slot ($icon)"
    elif [[ "$mode" == files ]]; then
        grep -q 'state=confirm' "$TMP/app.log" || fail "Files did not open installer confirmation"
    elif [[ "$mode" == cancel-running ]]; then
        grep -q 'state=cancelled' "$TMP/app.log" || fail "running job was not cancelled"
    elif [[ "$mode" == continue-running ]]; then
        grep -q 'state=success' "$TMP/app.log" || fail "continued install did not finish"
    elif [[ "$mode" == cancel-dialog ]]; then
        grep -q 'state=cancel-confirm' "$TMP/app.log" || fail "cancel confirmation missing"
    elif [[ "$mode" == invalid ]]; then
        grep -q 'blocked file=24,130,512,84' "$TMP/app.log" || fail "blocked card bounds"
        grep -q 'blocked issues=24,258,512,72' "$TMP/app.log" || fail "issue list bounds"
        grep -q 'blocked install=408,350,128,32' "$TMP/app.log" || fail "disabled action bounds"
        if grep -q 'state=installing' "$TMP/app.log"; then fail "disabled install accepted click"; fi
        grep -q "state=blocked reasons=${REASONS:-1} install=false" "$TMP/app.log" || fail "invalid file did not show failure"
    elif [[ "$mode" == open-app ]]; then
        grep -q 'state=success' "$TMP/app.log" || fail "no installed app to launch"
    fi
}
for state in checking confirm replace installing success error cancel-confirm cancelled; do
    for theme in dark light; do
        dark=true; [[ "$theme" == light ]] && dark=false
        run_scene "$state-$theme" "$state" "{\"dark\":$dark,\"accent\":2}"
    done
done
for accent in 0 1 3; do run_scene "accent-$accent" confirm "{\"accent\":$accent}"; done
for phase in metadata register; do
    AURORA_APPIMAGE_PHASE="$phase" run_scene "installing-$phase" installing '{}'
done
AURORA_APPIMAGE_FOCUS=1 run_scene focus confirm '{}'
AURORA_APPIMAGE_HOVER=1 run_scene hover confirm '{}'
run_scene reduced-motion installing '{"reduce_motion":true}'
run_scene reduced-transparency confirm '{"reduce_transparency":true}'
run_scene 800x600 confirm '{}' preview 800x600
normal_source="$SRC"
SRC="$TMP/Aurora-Notes-Professional-Edition-with-a-very-long-local-application-name-1.2-x86_64.AppImage"
cp "$normal_source" "$SRC"
run_scene long confirm '{}'
SRC="$TMP/foreign.AppImage"
cp "$normal_source" "$SRC"
python3 - "$SRC" <<'PYARCH'
import platform,sys
with open(sys.argv[1],"r+b") as f:
    f.seek(18)
    f.write(b'\x3e\0' if platform.machine()=='aarch64' else b'\xb7\0')
PYARCH
for dark in true false; do
    for accent in 0 1 2 3; do
        run_scene "blocked-$dark-$accent" '' "{\"dark\":$dark,\"accent\":$accent}" invalid
    done
done
truncate -s 64 "$SRC"
REASONS=2 run_scene blocked-reduced '' '{"reduce_motion":true,"reduce_transparency":true}' invalid
SRC="$TMP/foreign.flatpakref"
printf '[Flatpak Ref]\nName=org.example.Test\nUrl=https://example.invalid\nArch=%s\n' "$(if [[ $(uname -m) == aarch64 ]]; then echo x86_64; else echo aarch64; fi)" >"$SRC"
run_scene blocked-ref '' '{}' invalid
SRC="$normal_source"
for lang in en de pt-BR ja it fr es ru; do
    run_scene "lang-$lang" confirm "{\"language\":\"$lang\"}"
done

# Read-only opening creates no installation directory. The graphical entry
# does not need a MIME default and remains a fixed sibling of aurora-open.
command="$($CARGO_TARGET_DIR/debug/aurora-open --dry-run "$SRC")"
[[ "$command" == *aurora-app-installer* && "$command" != *aurora-appd* ]] || fail "wrong double-click command"
run_scene files '' '{}' files
[[ ! -e "$XDG_DATA_HOME/aurora/appimages" ]] || fail "confirmation installed without approval"
run_scene cancelled-before-install '' '{}' cancel
[[ ! -e "$XDG_DATA_HOME/aurora/appimages" ]] || fail "cancel wrote an app"

# Hold the trusted data reader so real mouse clicks can deterministically
# exercise cancellation. The downloaded fixture is never run, even in tests.
mkdir "$TMP/tools"
cat >"$TMP/tools/unsquashfs" <<'PY'
#!/usr/bin/python3
import os, sys, time
if '-l' not in sys.argv[1:]:
    for arg in sys.argv[1:]:
        if arg.startswith('/proc/self/fd/') and '/.install-' in os.readlink(arg):
            time.sleep(5)
            break
os.execv('/usr/bin/unsquashfs', ['unsquashfs', *sys.argv[1:]])
PY
chmod +x "$TMP/tools/unsquashfs"
PATH="$TMP/tools:$PATH" run_scene real-cancel-dialog '' '{}' cancel-dialog
[[ ! -f "$XDG_DATA_HOME/aurora/appimages/Aurora Notes-1.2-x86_64.AppImage" ]] || fail "unseen job continued after disconnect"
PATH="$TMP/tools:$PATH" run_scene real-cancelled '' '{}' cancel-running
[[ ! -f "$XDG_DATA_HOME/aurora/appimages/Aurora Notes-1.2-x86_64.AppImage" ]] || fail "cancelled job installed payload"
if find "$XDG_DATA_HOME" -name '.install-*' | grep -q .; then fail "cancelled staging leaked"; fi
PATH="$TMP/tools:$PATH" run_scene real-continued '' '{}' continue-running
run_scene real-success '' '{}' install
[[ -f "$XDG_DATA_HOME/aurora/appimages/Aurora Notes-1.2-x86_64.AppImage" ]] || fail "payload missing"
grep -q 'Aurora Notes' "$XDG_DATA_HOME/aurora/appimages/Aurora Notes-1.2-x86_64.json" || fail "registration missing"
run_scene real-replace '' '{}'
grep -q 'state=replace' "$TMP/app.log" || fail "replacement not confirmed separately"

normal_source="$SRC"
SRC="$TMP/broken.AppImage"
printf '#!/bin/sh\ntouch %q\n' "$TMP/must-not-run" >"$SRC"
chmod +x "$SRC"
run_scene real-invalid '' '{}' invalid
[[ ! -e "$TMP/must-not-run" ]] || fail "downloaded code executed"
SRC="$normal_source"

# Verify the success button enters appd and binds only the installed payload.
# A recording bwrap makes the routing assertion portable on CI hosts that
# cannot create user namespaces; the real app-space launch has its own suite.
cat >"$TMP/bwrap" <<'SH'
#!/bin/sh
printf '%s\n' "$@" >"$AURORA_APPIMAGE_LAUNCH_ARGS"
SH
chmod +x "$TMP/bwrap"
AURORA_BWRAP="$TMP/bwrap" AURORA_APPD_NO_CGROUP=1 AURORA_APPIMAGE_LAUNCH_ARGS="$TMP/launch-args" \
    run_scene real-open-app '' '{}' open-app
grep -qFx '/app/payload.AppImage' "$TMP/launch-args" || fail "Open app bypassed app-space payload"
grep -qFx -- '--appimage-extract-and-run' "$TMP/launch-args" || fail "Open app used wrong runtime entry"
echo 'AppImage UI passed: eight states, themes, accents, languages, geometry, Files, approval, cancel/continue, disconnect, invalid input, install and sandbox launch'
