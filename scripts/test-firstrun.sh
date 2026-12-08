#!/usr/bin/env bash
# First-run wizard: the wizard renders each step, applies a plan into a staged
# root, and the installer's directory mode produces the same handoff.
#
# Three scenes:
#   1. the wizard on each step (screenshots), driven by AURORA_FIRSTRUN_STEP;
#   2. `--apply-plan`, which must write locale.conf, vconsole.conf, hostname and
#      the state file, and reject invalid choices;
#   3. `install-to-disk.sh --root`, which must leave the system ready to run
#      the wizard on first boot.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-firstrun

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-firstrun-test.XXXXXX)"
COMP_PID=""
APP_PID=""
COMP_LOG="$TMP/compositor.log"

cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

# ---- Scene 1: the wizard's steps ------------------------------------------
render_step() {
    local step="$1" name="$2"
    local out="$OUT_DIR/frame-firstrun-$name.png"
    rm -f "$out"
    : >"$COMP_LOG"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "wayland-firstrun-$$-$step" \
        --size 1440x900 \
        --screenshot "$out" \
        --screenshot-frame 90 \
        --exit-after-frames 130 \
        --no-xwayland \
        >"$COMP_LOG" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    env AURORA_FIRSTRUN_STEP="$step" \
        AURORA_FIRSTRUN_MARKER="$TMP/marker-$step.json" \
        HOME="$TMP/home-$step" \
        XDG_CONFIG_HOME="$TMP/home-$step/.config" \
        WAYLAND_DISPLAY="wayland-firstrun-$$-$step" \
        "$CARGO_TARGET_DIR/debug/aurora-firstrun" >"$TMP/wizard-$step.log" 2>&1 &
    APP_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""
    if [[ ! -s "$out" ]]; then
        echo "First-run test failed: no screenshot for step $step" >&2
        cat "$COMP_LOG" >&2
        cat "$TMP/wizard-$step.log" >&2
        exit 1
    fi
    if ! grep -q "mapped window" "$COMP_LOG"; then
        echo "First-run test failed: no window for step $step" >&2
        cat "$COMP_LOG" >&2
        exit 1
    fi
}

render_step 0 language
render_step 1 keyboard
render_step 2 appearance
render_step 3 ready

# The wizard is a real UI: each step must have readable text, and the
# selection highlights make the accent colour visible.
for name in language keyboard appearance ready; do
    ink="$(convert "$OUT_DIR/frame-firstrun-$name.png" -crop 700x420+300+120 +repage \
        -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > 300) n += $1+0 } END { print n+0 }')"
    (( ink > 1200 )) || {
        echo "First-run test failed: step $name has no readable text ($ink px)" >&2
        exit 1
    }
    accent="$(convert "$OUT_DIR/frame-firstrun-$name.png" -crop 140x50+721+578 +repage \
        -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
            if (b > 110 && b > r+30 && b > g+20) n += $1+0 } END { print n+0 }')"
    (( accent > 200 )) || {
        echo "First-run test failed: step $name has no accent ($accent px)" >&2
        exit 1
    }
done

# The original language rows covered the footer. Exercise the real click
# path through every page and check that the final press persisted setup.
socket="wayland-firstrun-click-$$"
marker="$TMP/finished.json"
"$CARGO_TARGET_DIR/debug/aurora-comp" --backend headless --no-xwayland \
    --socket "$socket" --size 1440x900 --exit-after-frames 220 \
    --test-click-frame 75 --test-click 790,604 --test-click 790,604 \
    --test-click 790,604 --test-click 790,604 >"$COMP_LOG" 2>&1 &
COMP_PID=$!
sleep 0.5
env AURORA_FIRSTRUN_STEP=0 AURORA_FIRSTRUN_MARKER="$marker" \
    HOME="$TMP/click-home" XDG_CONFIG_HOME="$TMP/click-home/.config" \
    WAYLAND_DISPLAY="$socket" "$CARGO_TARGET_DIR/debug/aurora-firstrun" >"$TMP/click.log" 2>&1 &
APP_PID=$!
wait "$COMP_PID"
COMP_PID=""
if [[ ! -s "$marker" ]]; then
    cat "$COMP_LOG" "$TMP/click.log" >&2
    echo "First-run test failed: footer clicks did not finish setup" >&2
    exit 1
fi
wait "$APP_PID"
APP_PID=""

# ---- Scene 2: applying a plan --------------------------------------------
PLAN="$TMP/plan.json"
cat >"$PLAN" <<'JSON'
{
  "language": "zh_CN.UTF-8",
  "keyboard": "cn",
  "dark": false,
  "accent": 2,
  "reduce_motion": true,
  "hostname": "aurora-desk"
}
JSON
APPLY_ROOT="$TMP/apply-root"
"$CARGO_TARGET_DIR/debug/aurora-firstrun" --apply-plan "$PLAN" --destdir "$APPLY_ROOT" \
    >"$TMP/apply.log" 2>&1
[[ "$(cat "$APPLY_ROOT/etc/locale.conf")" == "LANG=zh_CN.UTF-8" ]] || {
    echo "First-run test failed: locale.conf is wrong" >&2
    cat "$APPLY_ROOT/etc/locale.conf" >&2
    exit 1
}
[[ "$(cat "$APPLY_ROOT/etc/vconsole.conf")" == "KEYMAP=cn" ]] || {
    echo "First-run test failed: vconsole.conf is wrong" >&2
    exit 1
}
[[ "$(cat "$APPLY_ROOT/etc/hostname")" == "aurora-desk" ]] || {
    echo "First-run test failed: hostname is wrong" >&2
    exit 1
}
grep -q '"language": "zh_CN.UTF-8"' "$APPLY_ROOT/var/lib/aurora/firstrun.json" || {
    echo "First-run test failed: the applied state was not recorded" >&2
    exit 1
}

# An invalid choice must be refused before anything is written.
BAD="$TMP/bad-plan.json"
sed 's/zh_CN.UTF-8/xx_XX.UTF-8/' "$PLAN" >"$BAD"
if "$CARGO_TARGET_DIR/debug/aurora-firstrun" --apply-plan "$BAD" \
    --destdir "$TMP/bad-root" >"$TMP/bad.log" 2>&1; then
    echo "First-run test failed: an unsupported language was accepted" >&2
    exit 1
fi
[[ ! -e "$TMP/bad-root/etc/locale.conf" ]] || {
    echo "First-run test failed: an invalid plan wrote locale.conf" >&2
    exit 1
}

# ---- Scene 3: the installer's directory mode -----------------------------
INSTALL_ROOT="$TMP/install-root"
image/install-to-disk.sh --root "$INSTALL_ROOT" --hostname aurora-desk \
    >"$TMP/install.log" 2>&1
[[ "$(cat "$INSTALL_ROOT/etc/hostname")" == "aurora-desk" ]] || {
    echo "First-run test failed: the installer did not write the hostname" >&2
    cat "$TMP/install.log" >&2
    exit 1
}
[[ ! -e "$INSTALL_ROOT/var/lib/aurora/firstrun.json" ]] || {
    echo "First-run test failed: the installer marked setup as complete" >&2
    exit 1
}
# The installer must refuse a bad hostname and refuse both modes at once.
if image/install-to-disk.sh --root "$TMP/x" --hostname "-bad" >/dev/null 2>&1; then
    echo "First-run test failed: the installer accepted an invalid hostname" >&2
    exit 1
fi
if image/install-to-disk.sh --root "$TMP/x" --target /dev/null >/dev/null 2>&1; then
    echo "First-run test failed: the installer accepted --root and --target" >&2
    exit 1
fi
# A non-block-device target must be rejected.
if image/install-to-disk.sh --target "$TMP/not-a-disk" >/dev/null 2>&1; then
    echo "First-run test failed: the installer accepted a regular file as a disk" >&2
    exit 1
fi

echo "First-run test passed: 4 wizard steps rendered," \
    "the plan applied into a staged root, and the installer handoff is clean"
