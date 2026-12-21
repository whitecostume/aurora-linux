#!/usr/bin/env bash
# Terminal and Store interface-language scenes.
#
# Each scene starts the headless compositor, launches one first-party app with
# an isolated `settings.json`, and captures the frame. Terminal and Store read
# the same file at startup and again when its mtime changes, so the per-scene
# config directory is the whole language switch.
#
# Terminal's screenshots show the localized window title; the app mirrors each
# title update to stderr when `AURORA_TERM_TITLE_LOG` is set (a PNG cannot be
# read back as text), and this script asserts the expected title. The terminal
# grid keeps the shell's own bytes: only the title is app chrome.
#
# Store's private catalogue has `locales` overrides, so names and summaries
# follow the selected language with per-field fallback. Hover and keyboard
# focus use the same environment hooks as the pointer/Tab paths, because a
# static capture cannot move a cursor or press a key.
#
# Usage: scripts/test-term-store-i18n.sh [out-dir]   (default: out/i18n)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-term -p aurora-store

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

OUT_DIR="${1:-out/i18n}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-term-store-i18n.XXXXXX)"
COMP_PID=""
APP_PID=""
cleanup() {
    [[ -n "$APP_PID" ]] && kill "$APP_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

COMP_BIN="$CARGO_TARGET_DIR/debug/aurora-comp"
TERM_BIN="$CARGO_TARGET_DIR/debug/aurora-term"
STORE_BIN="$CARGO_TARGET_DIR/debug/aurora-store"

fail() {
    echo "Terminal/Store i18n test failed: $1" >&2
    if [[ -n "${COMP_LOG:-}" ]]; then
        echo "--- compositor ---" >&2
        tail -20 "$COMP_LOG" 2>/dev/null || true
    fi
    if [[ -n "${APP_LOG:-}" ]]; then
        echo "--- app ---" >&2
        tail -20 "$APP_LOG" 2>/dev/null || true
    fi
    exit 1
}

# A language tag plus its expected Terminal window title. en-XA has no fixed
# title because the pseudo-localizer rewrites every Latin word.
language_tag() {
    case "$1" in
        en-XA) echo en ;;
        *) echo "$1" ;;
    esac
}

expected_title() {
    case "$1" in
        zh-CN) echo "终端" ;;
        en) echo "Terminal" ;;
        ja) echo "ターミナル" ;;
        de) echo "Terminal" ;;
        ru) echo "Терминал" ;;
        *) echo "" ;;
    esac
}

write_settings() {
    local dir="$1" language="$2"
    mkdir -p "$dir/aurora"
    printf '{"dark":true,"language":"%s","text_size":100}\n' "$language" >"$dir/aurora/settings.json"
}

# ---- a catalogue with locale overrides ----------------------------------
mkdir -p "$TMP/catalog"
cat >"$TMP/catalog/index.json" <<'EOF'
{
  "featured": ["org.example.Paint", "org.example.Notes"],
  "apps": [
    {
      "id": "org.example.Paint",
      "name": "Paint",
      "summary": "Draw pictures",
      "description": "A small drawing application for sketches and annotations.",
      "categories": ["Graphics"],
      "developer": "Example",
      "size_bytes": 12582912,
      "license": "MIT",
      "locales": {
        "zh-CN": { "name": "画笔", "summary": "绘图与标注", "description": "用于草图和标注的小型绘图应用。" },
        "ja": { "name": "ペイント", "summary": "絵を描く", "description": "スケッチと注釈のための小さな描画アプリ。" },
        "de": { "name": "Farbe", "summary": "Bilder zeichnen", "description": "Eine kleine Zeichenanwendung für Skizzen und Anmerkungen." },
        "ru": { "name": "Кисть", "summary": "Рисование", "description": "Небольшое приложение для набросков и пометок." },
        "fr": { "name": "Peinture", "summary": "Dessiner", "description": "Une petite application de dessin pour croquis et annotations." }
      }
    },
    {
      "id": "org.example.Notes",
      "name": "Notes",
      "summary": "Take notes",
      "description": "A notes application.",
      "categories": ["Utilities"],
      "developer": "Example",
      "size_bytes": 4194304,
      "locales": {
        "zh-CN": { "name": "便笺", "summary": "记录想法" },
        "ja": { "name": "メモ", "summary": "メモを取る" },
        "de": { "name": "Notizen", "summary": "Notizen machen" },
        "ru": { "name": "Заметки", "summary": "Делать заметки" }
      }
    },
    {
      "id": "org.example.Browser",
      "name": "Browser",
      "summary": "Browse the web",
      "description": "A web browser.",
      "categories": ["Network"],
      "developer": "Example",
      "size_bytes": 209715200
    },
    {
      "id": "org.example.Editor",
      "name": "Editor",
      "summary": "Edit text",
      "description": "A text editor.",
      "categories": ["Productivity"],
      "developer": "Example",
      "size_bytes": 15728640
    },
    {
      "id": "org.example.Toolbox",
      "name": "Toolbox",
      "summary": "Utilities",
      "description": "System utilities.",
      "categories": ["Utilities"],
      "developer": "Example",
      "size_bytes": 3145728
    },
    {
      "id": "org.example.SDK",
      "name": "SDK",
      "summary": "Build applications",
      "description": "A development toolkit.",
      "categories": ["Development"],
      "developer": "Example",
      "size_bytes": 8388608
    }
  ]
}
EOF

# A fake flatpak: the store's launch-time upkeep and installed query must not
# depend on the host's Flatpak installation. Paint is installed for the user,
# so its row shows the marker and its detail pane offers Remove.
mkdir -p "$TMP/bin"
cat >"$TMP/bin/flatpak" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
args=("$@")
scope=""
if [[ "${args[0]:-}" == "--user" || "${args[0]:-}" == "--system" ]]; then
    scope="${args[0]}"
    args=("${args[@]:1}")
fi
case "${args[0]:-}" in
list)
    echo "Application"
    if [[ "$scope" == "--user" ]]; then
        echo "org.example.Paint"
    fi
    ;;
remote-list)
    echo "Name"
    ;;
remote-add|update|install|uninstall)
    ;;
*)
    ;;
esac
EOF
chmod +x "$TMP/bin/flatpak"

# ---- one scene ----------------------------------------------------------
# $1 app name (term/store), $2 language tag, $3 output path, $4 expected
# terminal title (empty for en-XA), $5 optional extra app env as "K=V K=V".
run_scene() {
    local app="$1" lang="$2" out="$3" title="${4:-}" extra="${5:-}"
    local tag="${app}-${lang}"
    local socket="wayland-term-store-${tag//[^A-Za-z0-9]/-}-$$-$RANDOM"
    local config="$TMP/config/$tag"
    local home="$TMP/home"
    local comp_log="$TMP/$tag-comp.log"
    local app_log="$TMP/$tag-app.log"
    write_settings "$config" "$(language_tag "$lang")"
    mkdir -p "$home"
    : >"$comp_log"
    : >"$app_log"
    COMP_LOG="$comp_log"
    APP_LOG="$app_log"
    rm -f "$out"

    RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
        XDG_CONFIG_HOME="$config" HOME="$home" \
        AURORA_SESSION_FILE="$TMP/session-$tag.json" \
        "$COMP_BIN" \
        --backend headless \
        --socket "$socket" \
        --size 1440x900 \
        --screenshot "$out" \
        --screenshot-frame 140 \
        --exit-after-frames 220 \
        --no-xwayland \
        >"$comp_log" 2>&1 &
    COMP_PID=$!

    wait_for_socket "$socket" || fail "the compositor never listened ($tag)"
    local binary="$TERM_BIN"
    if [[ "$app" == store ]]; then
        binary="$STORE_BIN"
    fi
    local -a envs=(
        "WAYLAND_DISPLAY=$socket"
        "XDG_CONFIG_HOME=$config"
        "HOME=$home"
        "XDG_CACHE_HOME=$TMP/cache/$tag"
    )
    if [[ "$app" == term ]]; then
        envs+=("SHELL=/bin/bash" "AURORA_TERM_TITLE_LOG=1")
    else
        envs+=(
            "PATH=$TMP/bin:$PATH"
            "AURORA_STORE_URL=file://$TMP/catalog/index.json"
            "AURORA_STORE_BUILTIN=$TMP/catalog/index.json"
            "AURORA_STORE_CACHE=$TMP/cache/$tag/store-index.json"
            "AURORA_STORE_MAINTAIN=1"
            "AURORA_STORE_APPSTREAM_BASE=file://$TMP/catalog"
            "AURORA_STORE_STATE_DUMP=1"
        )
    fi
    if [[ "$lang" == en-XA ]]; then
        envs+=("AURORA_PSEUDO_LOCALE=en-XA")
    fi
    # shellcheck disable=SC2086
    env "${envs[@]}" $extra "$binary" >"$app_log" 2>&1 &
    APP_PID=$!

    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$APP_PID" 2>/dev/null || true
    wait "$APP_PID" 2>/dev/null || true
    APP_PID=""

    [[ -s "$out" ]] || fail "no screenshot at $out"
    grep -q "new toplevel" "$comp_log" || fail "the window never mapped ($tag)"
    if grep -qi "panicked" "$app_log"; then
        fail "the app panicked ($tag)"
    fi

    if [[ "$app" == term ]]; then
        grep -q "window title:" "$app_log" \
            || fail "the terminal never logged a title ($tag)"
        if [[ "$lang" == en-XA ]]; then
            # Pseudo-localization must change the English word, not keep it.
            ! grep -Fxq "window title: Terminal" "$app_log" \
                || fail "en-XA did not pseudo-localize the title ($tag)"
        else
            grep -Fxq "window title: $title" "$app_log" \
                || fail "expected title '$title' ($tag): $(grep 'window title:' "$app_log" | tail -1)"
        fi
    fi
    echo "  $tag -> $out"
}

# Text ink inside a crop: count pixels with any channel above the threshold.
ink() {
    local file="$1" crop="$2" threshold="${3:-120}"
    convert "$file" -crop "$crop" +repage -format %c histogram:info:- |
        awk -F'[(,)]' -v t="$threshold" '{ if ($2+0 > t || $3+0 > t || $4+0 > t) n += $1+0 }
            END { print n+0 }'
}

# Pixels that differ between two frames, for hover/focus state changes.
# A Store list row's hover is `--card-hover` over a `--card` list: a 3 % text
# tint, about 7 levels in the dark palette. The old 8-level floor was tuned for
# the previous accent-wash hover and sees the delivered token as zero; a
# 2-level floor still ignores JPEG-like noise because these frames are exact.
difference_ink() {
    convert "$1" "$2" -compose difference -composite -format %c histogram:info:- |
        awk -F'[(,)]' '{ if ($2+0 > 2 || $3+0 > 2 || $4+0 > 2) n += $1+0 }
            END { print n+0 }'
}

# The compositor places the first window at (96, 96); the session store is
# isolated under $TMP/home, so that is the position every scene gets.
WINDOW_X=96
WINDOW_Y=96

# Store content starts at (97,131) under compositor decorations. The
# 800 px client uses the 154 px sidebar, 80 px toolbar, and 20 px page inset.
STORE_X=97
STORE_Y=131
STORE_HEADER_CROP="600x80+$((STORE_X + 154))+$STORE_Y"
STORE_GRID_CROP="580x142+$((STORE_X + 174))+$((STORE_Y + 330))"

# ---- Terminal: five real languages plus en-XA ---------------------------
echo "Terminal scenes"
for lang in zh-CN en ja de ru; do
    out="$OUT_DIR/term-$lang.png"
    run_scene term "$lang" "$out" "$(expected_title "$lang")"
    title_ink="$(ink "$out" "600x40+$WINDOW_X+$WINDOW_Y" 100)"
    (( title_ink > 30 )) || fail "the title bar is empty ($lang, $title_ink px)"
    body_ink="$(ink "$out" "700x450+$WINDOW_X+$((WINDOW_Y + 44))" 100)"
    (( body_ink > 500 )) || fail "the terminal body is empty ($lang, $body_ink px)"
done
out="$OUT_DIR/term-en-XA.png"
run_scene term en-XA "$out" ""
title_ink="$(ink "$out" "600x40+$WINDOW_X+$WINDOW_Y" 100)"
(( title_ink > 30 )) || fail "the en-XA title bar is empty ($title_ink px)"

# ---- Store: five real languages plus en-XA ------------------------------
echo "Store scenes"
for lang in zh-CN en ja de ru; do
    out="$OUT_DIR/store-$lang.png"
    run_scene store "$lang" "$out" ""
    header_ink="$(ink "$out" "$STORE_HEADER_CROP" 120)"
    (( header_ink > 200 )) || fail "the store header is empty ($lang, $header_ink px)"
    grid_ink="$(ink "$out" "$STORE_GRID_CROP" 150)"
    (( grid_ink > 600 )) || fail "the store grid is empty ($lang, $grid_ink px)"
    grep -q 'page=Explore sidebar=154 toolbar=80 .*state=grid' "$APP_LOG" || fail "missing Explore layout ($lang)"
done
out="$OUT_DIR/store-en-XA.png"
run_scene store en-XA "$out" ""
header_ink="$(ink "$out" "$STORE_HEADER_CROP" 120)"
(( header_ink > 200 )) || fail "the en-XA store header is empty ($header_ink px)"

# ---- Store: hover and keyboard focus ------------------------------------
# A static capture cannot move a pointer or press Tab, so the app exposes the
# same fields through environment hooks and the frames must differ from the
# resting English scene.
echo "Store hover/focus scenes"
STORE_BASE="$OUT_DIR/store-en.png"
for scene in hover-row focus-row hover-category focus-category; do
    out="$OUT_DIR/store-en-$scene.png"
    case "$scene" in
        hover-row) extra="AURORA_STORE_HOVER_ROW=org.example.Notes" ;;
        focus-row) extra="AURORA_STORE_FOCUS_ROW=org.example.Notes" ;;
        hover-category) extra="AURORA_STORE_HOVER_CATEGORY=Graphics" ;;
        focus-category) extra="AURORA_STORE_FOCUS_CATEGORY=Graphics" ;;
    esac
    run_scene store en "$out" "" "$extra"
    changed="$(difference_ink "$STORE_BASE" "$out")"
    (( changed > 40 )) || fail "the $scene state did not paint ($changed px)"
done

# ---- mtime: an open window follows a settings rewrite -------------------
# Start in Chinese, rewrite the same settings file to German while the window
# is mapped. The app polls the mtime in its own loop, so both titles appear in
# one run without a restart.
echo "mtime scene"
tag="term-mtime"
socket="wayland-term-store-mtime-$$-$RANDOM"
config="$TMP/config/$tag"
home="$TMP/home"
write_settings "$config" zh-CN
comp_log="$TMP/$tag-comp.log"
app_log="$TMP/$tag-app.log"
out="$OUT_DIR/term-mtime-de.png"
COMP_LOG="$comp_log"
APP_LOG="$app_log"
rm -f "$out"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    XDG_CONFIG_HOME="$config" HOME="$home" \
    AURORA_SESSION_FILE="$TMP/session-$tag.json" \
    "$COMP_BIN" \
    --backend headless \
    --socket "$socket" \
    --size 1440x900 \
    --screenshot "$out" \
    --screenshot-frame 300 \
    --exit-after-frames 380 \
    --no-xwayland \
    >"$comp_log" 2>&1 &
COMP_PID=$!
wait_for_socket "$socket" || fail "the mtime compositor never listened"
env WAYLAND_DISPLAY="$socket" XDG_CONFIG_HOME="$config" HOME="$home" \
    XDG_CACHE_HOME="$TMP/cache/$tag" SHELL=/bin/bash AURORA_TERM_TITLE_LOG=1 \
    "$TERM_BIN" >"$app_log" 2>&1 &
APP_PID=$!
# Wait for the first title, then change the shared file under the running app.
wait_for_log "$app_log" "window title:" 60 || fail "the terminal never logged its first title"
# A coarse filesystem timestamp could hide a rewrite in the same tick.
sleep 1
write_settings "$config" de
wait "$COMP_PID" || true
COMP_PID=""
kill "$APP_PID" 2>/dev/null || true
wait "$APP_PID" 2>/dev/null || true
APP_PID=""
[[ -s "$out" ]] || fail "no screenshot at $out"
grep -q "window title: 终端" "$app_log" || fail "the Chinese title was never shown"
grep -q "window title: Terminal" "$app_log" \
    || fail "the German title did not replace the Chinese one on mtime"
echo "  $tag -> $out"

echo "Terminal/Store i18n test passed: $(find "$OUT_DIR" -maxdepth 1 \( -name 'term-*.png' -o -name 'store-*.png' \) | wc -l) screenshots in $OUT_DIR"
