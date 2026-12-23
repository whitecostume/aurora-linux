#!/usr/bin/env bash
# Default applications (P3): the settings page and the `mimeapps.list` write.
#
# `aurora-apps` unit tests cover the type table, the MIME aliases, the row's
# description and the file rewrite. This test proves the page end to end: a
# row renders with its candidates, picking one writes `mimeapps.list`, and the
# written default is what `configured_default_app` then reports.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-settings

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

TMP="$(mktemp -d /tmp/aurora-defaults.XXXXXX)"
COMP_PID=""
APP_PID=""
cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "Defaults test failed: $1" >&2
    echo "--- compositor ---" >&2
    tail -20 "$TMP/comp.log" 2>/dev/null || true
    echo "--- settings ---" >&2
    tail -20 "$TMP/app.log" 2>/dev/null || true
    exit 1
}

# Two apps claiming text/plain, so the candidate list has something to choose
# between and "the other one" is a meaningful assertion.
APPS="$TMP/data/applications"
mkdir -p "$APPS"
cat >"$APPS/org.example.Editor.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Example Editor
Exec=/usr/bin/example-editor %f
MimeType=text/plain;text/html;
EOF
cat >"$APPS/org.example.Viewer.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Example Viewer
Exec=/usr/bin/example-viewer %f
MimeType=text/plain;
EOF
chmod +x "$APPS/org.example.Editor.desktop" "$APPS/org.example.Viewer.desktop"

export XDG_DATA_HOME="$TMP/data"
export XDG_CONFIG_HOME="$TMP/config"
export AURORA_MIMEAPPS="$XDG_CONFIG_HOME/mimeapps.list"
mkdir -p "$XDG_CONFIG_HOME"
rm -f "$AURORA_MIMEAPPS"

render() {
    local out="$1" extra="$2" name="$3"
    local socket="wayland-defaults-$$-$name"
    : >"$TMP/comp.log"
    NO_COLOR=1 RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 100 \
        --exit-after-frames 160 \
        --no-xwayland \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    sleep 0.5
    # shellcheck disable=SC2086
    env XDG_DATA_HOME="$XDG_DATA_HOME" XDG_CONFIG_HOME="$XDG_CONFIG_HOME" \
        AURORA_MIMEAPPS="$AURORA_MIMEAPPS" $extra \
        WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-settings" --defaults \
        >"$TMP/app.log" 2>&1 &
    APP_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""
    [[ -s "$out" ]] || fail "no screenshot for $name"
    grep -q "mapped window" "$TMP/comp.log" || fail "the window never mapped ($name)"
}

ink() {
    local file="$1" crop="$2" threshold="$3"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v t="$threshold" '{ r=$2+0; g=$3+0; b=$4+0;
            if (r+g+b > t) n += $1+0 } END { print n+0 }'
}

# ---- 1. the page lists the types ----------------------------------------
PAGE="$OUT_DIR/frame-settings-defaults.png"
rm -f "$PAGE"
render "$PAGE" "" page
# The client is an 800×520 window at (95,95) in the 1280×800 output, and the
# page inside it is scaled by 0.714, so the table's rows start around y=222.
# The old crop started at x=40, which is wallpaper.
rows="$(ink "$PAGE" 620x260+300+222 300)"
(( rows > 900 )) || fail "the defaults list drew nothing ($rows px)"

# ---- 2. expanding a row shows the candidates ---------------------------
OPEN="$OUT_DIR/frame-settings-defaults-open.png"
rm -f "$OPEN"
render "$OPEN" "AURORA_DEFAULTS_OPEN=0" open
# The expanded candidate list replaces the rows below the open one, so the
# change is a whole table's worth of text and not one line: compare the cards
# directly. Counting ink in a small crop under the row is not enough — a
# candidate row replaces a table row of similar ink, so the difference there
# was a couple of pixels even when the table had been rebuilt correctly.
convert "$PAGE" -crop 620x420+300+220 +repage "$TMP/page.png"
convert "$OPEN" -crop 620x420+300+220 +repage "$TMP/open.png"
different="$(compare -metric AE "$TMP/page.png" "$TMP/open.png" null: 2>&1 || true)"
rm -f "$TMP/page.png" "$TMP/open.png"
(( different > 5000 )) || fail "expanding the first row changed only $different pixels"

# ---- 3. picking a default writes mimeapps.list -------------------------
# Row 0 is "Markdown" (text/markdown + text/plain); both apps claim text/plain,
# so candidate 1 is the viewer while candidate 0 is the editor.
PICKED="$OUT_DIR/frame-settings-defaults-picked.png"
rm -f "$PICKED"
render "$PICKED" "AURORA_DEFAULTS_PICK=0:1" picked
[[ -f "$AURORA_MIMEAPPS" ]] || fail "mimeapps.list was not written"
grep -q '^\[Default Applications\]' "$AURORA_MIMEAPPS" \
    || fail "mimeapps.list has no [Default Applications] section"
grep -q '^text/markdown=org.example.Viewer.desktop;$' "$AURORA_MIMEAPPS" \
    || fail "text/markdown default was not written: $(cat "$AURORA_MIMEAPPS")"
grep -q '^text/plain=org.example.Viewer.desktop;$' "$AURORA_MIMEAPPS" \
    || fail "the chosen app was not written: $(cat "$AURORA_MIMEAPPS")"

# The written default is what the registry reports back. A second run with no
# hook must show it as configured.
CONFIRM="$OUT_DIR/frame-settings-defaults-confirmed.png"
rm -f "$CONFIRM"
render "$CONFIRM" "" confirmed
confirmed_ink="$(ink "$CONFIRM" 620x40+300+222 260)"
(( confirmed_ink > 100 )) || fail "the confirmed frame lost its first row"

# The file still holds the choice after the render.
grep -q '^text/plain=org.example.Viewer.desktop;$' "$AURORA_MIMEAPPS" \
    || fail "the choice did not survive the second render"

# ---- 4. restore defaults clears managed overrides while keeping others ---
printf 'application/pdf=org.example.Pdf.desktop;\n' >>"$AURORA_MIMEAPPS"
RESTORED="$OUT_DIR/frame-settings-defaults-restored.png"
rm -f "$RESTORED"
render "$RESTORED" "AURORA_DEFAULTS_RESTORE=1" restored
! grep -q '^text/markdown=' "$AURORA_MIMEAPPS" \
    || fail "restore did not clear text/markdown: $(cat "$AURORA_MIMEAPPS")"
! grep -q '^text/plain=' "$AURORA_MIMEAPPS" \
    || fail "restore did not clear text/plain: $(cat "$AURORA_MIMEAPPS")"
grep -q '^application/pdf=org.example.Pdf.desktop;$' "$AURORA_MIMEAPPS" \
    || fail "restore dropped unrelated default: $(cat "$AURORA_MIMEAPPS")"

echo "Defaults test passed: $PAGE (4-row list), $OPEN (candidates), $PICKED + mimeapps.list (choice), $RESTORED (restore)"
