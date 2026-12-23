#!/usr/bin/env bash
# Global search: one query must be able to reach applications, settings pages
# and files, and Return must activate the selected row of each kind.
#
# Four scenes:
#   1. "report" with the launcher held open — app + file sections paint;
#   2. "wifi" held open — the Settings section paints;
#   3. "wifi" + Return — opens `aurora-settings --network`;
#   4. "quarterly" + Return — opens the indexed document.
#
# `--test-search-hold` is the compositor's test hook for the first two: without
# it the injected Return closes the launcher before the screenshot frame.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-shell -p aurora-settings -p aurora-open

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

mkdir -p out
OUT_APP_FILE="out/frame-launcher-search-app-file.png"
OUT_SETTINGS="out/frame-launcher-search-settings.png"
OUT_OPEN_FILE="out/frame-launcher-search-open-file.png"
OUT_OPEN_SETTINGS="out/frame-launcher-search-open-settings.png"
rm -f "$OUT_APP_FILE" "$OUT_SETTINGS" "$OUT_OPEN_FILE" "$OUT_OPEN_SETTINGS"

TMP="$(mktemp -d /tmp/aurora-global.XXXXXX)"
# Pin trusted siblings across all four scenes. Another cargo invocation
# may replace debug/aurora-shell after the first layer has been mapped.
stage_scene_binaries "$TMP/bin" aurora-comp aurora-shell aurora-open aurora-settings
export HOME="$TMP/home"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_DATA_DIRS="$TMP/share"
export XDG_CONFIG_HOME="$TMP/home/.config"
export XDG_STATE_HOME="$TMP/home/.local/state"
mkdir -p "$HOME/Documents" "$XDG_DATA_HOME/applications" \
    "$XDG_DATA_DIRS/applications" "$XDG_CONFIG_HOME" "$XDG_STATE_HOME"

printf 'notes for the report\n' >"$HOME/Documents/quarterly-report.txt"

# One application so the application section is real. Its comment deliberately
# does not contain "quarterly": the file scene relies on the file being the
# only match.
cat >"$XDG_DATA_DIRS/applications/org.aurora.ReportWriter.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Report Writer
Comment=A small report editor
Exec=/usr/bin/false
Icon=editor
Categories=Office;
ENTRY

COMP_PID=""
SHELL_PID=""
COMP_LOG=""
SHELL_LOG=""

cleanup() {
    if [[ -n "$SHELL_PID" ]]; then
        kill "$SHELL_PID" 2>/dev/null || true
    fi
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$TMP"
    [[ -n "$COMP_LOG" ]] && rm -f "$COMP_LOG"
    [[ -n "$SHELL_LOG" ]] && rm -f "$SHELL_LOG"
}
trap cleanup EXIT

fail() {
    echo "Launcher global search test failed: $*" >&2
    [[ -n "$COMP_LOG" ]] && cat "$COMP_LOG" >&2
    [[ -n "$SHELL_LOG" ]] && cat "$SHELL_LOG" >&2
    exit 1
}

# Run one compositor + shell pair. The compositor's own arguments decide
# whether Return is pressed and when to capture. Logs are kept in the globals
# so the caller can assert on the activation path.
run_scene() {
    local socket="$1"
    shift
    COMP_LOG="$(mktemp)"
    SHELL_LOG="$(mktemp)"
    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$TMP/bin/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        "$@" \
        >"$COMP_LOG" 2>&1 &
    COMP_PID=$!

    # Wait for the compositor's socket instead of racing a fixed sleep: the
    # shell exits immediately with "Could not find wayland compositor" if it
    # starts a few milliseconds early, and that has made this suite flaky.
    for _ in $(seq 1 100); do
        [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && break
        sleep 0.05
    done

    AURORA_APPD_NO_CGROUP=1 \
        WAYLAND_DISPLAY="$socket" "$TMP/bin/aurora-shell" \
        >"$SHELL_LOG" 2>&1 &
    SHELL_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
}

# 1. Application and file sections, launcher held open.
run_scene "wayland-global-app-file-$$" \
    --screenshot "$OUT_APP_FILE" \
    --screenshot-frame 240 \
    --exit-after-frames 260 \
    --test-click 45,98 \
    --test-search-hold \
    --test-search-text "report"
[[ -s "$OUT_APP_FILE" ]] || fail "no application/file screenshot"
grep -q 'launcher search "report": 1 apps, 0 settings, 1 files' "$SHELL_LOG" \
    || fail "the grouped result counts are wrong"

# 2. Settings section, launcher held open.
run_scene "wayland-global-settings-$$" \
    --screenshot "$OUT_SETTINGS" \
    --screenshot-frame 240 \
    --exit-after-frames 260 \
    --test-click 45,98 \
    --test-search-hold \
    --test-search-text "wifi"
[[ -s "$OUT_SETTINGS" ]] || fail "no settings screenshot"
grep -q 'launcher search "wifi": 0 apps, 1 settings, 0 files' "$SHELL_LOG" \
    || fail "the settings result was not found"

# 3. Return on the settings row opens the page directly.
run_scene "wayland-global-open-settings-$$" \
    --screenshot "$OUT_OPEN_SETTINGS" \
    --screenshot-frame 140 \
    --exit-after-frames 240 \
    --test-click 45,98 \
    --test-search-text "wifi"
[[ -s "$OUT_OPEN_SETTINGS" ]] || fail "no settings-open screenshot"
grep -q "launcher: opening settings page network" "$SHELL_LOG" \
    || fail "Return did not open the Network settings page"

# 4. Return on the file row opens the document through aurora-open.
run_scene "wayland-global-open-file-$$" \
    --screenshot "$OUT_OPEN_FILE" \
    --screenshot-frame 300 \
    --exit-after-frames 360 \
    --test-click 45,98 \
    --test-search-text "quarterly"
[[ -s "$OUT_OPEN_FILE" ]] || fail "no file-open screenshot"
grep -q "launcher opened $HOME/Documents/quarterly-report.txt" "$SHELL_LOG" \
    || fail "Return did not open the indexed file"

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- last shell log ---"
    cat "$SHELL_LOG"
fi

echo "Launcher global search test passed: $OUT_APP_FILE, $OUT_SETTINGS"
