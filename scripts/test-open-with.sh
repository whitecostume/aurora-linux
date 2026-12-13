#!/usr/bin/env bash
# Default handlers and Open With (N9).
#
# Part 1 is pure command-line behaviour against a fixture application tree:
#   - `aurora-open --mime` reports the type (extension rules, compound
#     archives first);
#   - `aurora-open --candidates` lists every claiming application, and exits 3
#     when nothing claims the type;
#   - a plain open prints the exact sandboxed command (`--dry-run`);
#   - `--set-default` writes `[Default Applications]` and a later open uses it.
#
# Part 2 renders the file manager's Open With dialog: a file whose type has no
# default must show the dialog with its candidate rows, not silently do
# nothing.
# Optionally pass an output directory and a directory of prebuilt binaries.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
source scripts/lib-wait.sh

BIN_DIR="${2:-}"
if [[ -n "$BIN_DIR" ]]; then
    BIN_DIR="$(realpath -e "$BIN_DIR")"
else
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
    cargo build --quiet -p aurora-comp -p aurora-files -p aurora-open -p aurora-appd
    BIN_DIR="$CARGO_TARGET_DIR/debug"
fi

OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"
DIALOG_OUT="$(realpath "$OUT_DIR")/frame-open-with.png"
rm -f "$DIALOG_OUT"

TMP="$(mktemp -d /tmp/aurora-open-test.XXXXXX)"
export XDG_RUNTIME_DIR="$TMP/runtime"
mkdir -m 0700 "$XDG_RUNTIME_DIR"
COMP_PID=""
APP_PID=""

cleanup() {
    local status=$?
    for pid in "$APP_PID" "$COMP_PID"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
    if ((status != 0)); then
        tail -n 30 "$TMP/comp.log" "$TMP/files.log" >&2 || true
    fi
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

OPEN="$BIN_DIR/aurora-open"
FILES="$BIN_DIR/aurora-files"

fail() {
    echo "Open With test failed: $1" >&2
    exit 1
}

# ---- A self-contained application tree -------------------------------------
export HOME="$TMP/home"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_DATA_DIRS="$TMP/share"
export XDG_CONFIG_HOME="$TMP/home/.config"
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_DATA_DIRS/applications" "$XDG_CONFIG_HOME"
mkdir -p "$XDG_CONFIG_HOME/aurora"
printf '%s\n' '{"dark":true,"accent":2}' >"$XDG_CONFIG_HOME/aurora/settings.json"

write_entry() {
    local id="$1" name="$2" exec="$3" mime="$4"
    cat >"$XDG_DATA_DIRS/applications/$id.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=$name
Exec=$exec
MimeType=$mime
ENTRY
}

# Two editors claim text/plain; only one claims image/png.
write_entry org.example.Editor "Example Editor" /usr/bin/example-editor "text/plain;"
write_entry org.example.Writer "Example Writer" /usr/bin/example-writer "text/plain;"
write_entry org.example.Viewer "Example Viewer" /usr/bin/example-viewer "image/png;"
# A Flatpak that opens PNGs, so the dry-run shows the flatpak launch form.
write_entry com.example.Gallery "Example Gallery" "flatpak run com.example.Gallery" "image/png;"

# ---- Part 1: the command line ---------------------------------------------
printf 'hello\n' >"$TMP/notes.txt"
printf 'PNG?\n' >"$TMP/photo.PNG"
printf 'tar\n' >"$TMP/archive.tar.gz"
printf 'binary\n' >"$TMP/mystery.bin"

expect-line() {
    local description="$1" expected="$2"
    shift 2
    local actual
    actual="$("$@" 2>&1)" || fail "$description exited non-zero: $actual"
    [[ "$actual" == "$expected" ]] || fail "$description: expected '$expected', got '$actual'"
}

expect-line "notes.txt MIME" "text/plain" "$OPEN" --mime "$TMP/notes.txt"
expect-line "uppercase extension MIME" "image/png" "$OPEN" --mime "$TMP/photo.PNG"
expect-line "compound archive MIME" "application/x-compressed-tar" \
    "$OPEN" --mime "$TMP/archive.tar.gz"
expect-line "unknown extension MIME" "application/octet-stream" \
    "$OPEN" --mime "$TMP/mystery.bin"

# Candidates: two editors for text/plain, in registry (name) order.
candidates="$("$OPEN" --candidates "$TMP/notes.txt")" || fail "listing candidates failed"
grep -q "org.example.Editor" <<<"$candidates" || fail "the editor is not a candidate: $candidates"
grep -q "org.example.Writer" <<<"$candidates" || fail "the writer is not a candidate: $candidates"
if grep -q "org.example.Viewer" <<<"$candidates"; then
    fail "a PNG-only viewer was offered for text/plain: $candidates"
fi

# Nothing claims application/octet-stream: exit 3, no output.
set +e
empty_candidates="$("$OPEN" --candidates "$TMP/mystery.bin" 2>/dev/null)"
empty_status=$?
set -e
[[ "$empty_status" == 3 ]] || fail "an unhandled type must exit 3, got $empty_status"
[[ -z "$empty_candidates" ]] || fail "an unhandled type listed candidates: $empty_candidates"
set +e
"$OPEN" "$TMP/mystery.bin" >/dev/null 2>&1
open_status=$?
set -e
[[ "$open_status" == 3 ]] || fail "opening an unhandled type must exit 3, got $open_status"

# A default open prints a sandboxed command that ends with the file path.
dry="$("$OPEN" --dry-run "$TMP/notes.txt")" || fail "dry run failed"
[[ "$dry" == *"aurora-appd run --id org.example.Editor -- /usr/bin/example-editor"* ]] \
    || fail "unexpected system launch command: $dry"
[[ "$dry" == *"$TMP/notes.txt" ]] || fail "the file path is not in the command: $dry"

# The Flatpak form goes through appd's flatpak path, not `run`.
dry_flatpak="$("$OPEN" --dry-run --with com.example.Gallery "$TMP/photo.PNG")" \
    || fail "flatpak dry run failed"
[[ "$dry_flatpak" == *"aurora-appd flatpak --id com.example.Gallery --file $TMP/photo.PNG" ]] \
    || fail "unexpected flatpak command: $dry_flatpak"
[[ "$dry_flatpak" != *"flatpak run"* ]] || fail "the launch re-ran flatpak directly: $dry_flatpak"

# ---- Choosing a default ----------------------------------------------------
# Without a mimeapps.list the first registry entry (by name) is the default:
# "Example Editor" sorts before "Example Writer".
chosen="$("$OPEN" --dry-run --mime "$TMP/notes.txt" >/dev/null && "$OPEN" --dry-run "$TMP/notes.txt")"
[[ "$chosen" == *"org.example.Editor"* ]] || fail "the registry order default is wrong: $chosen"

mimeapps="$("$OPEN" --set-default text/plain org.example.Writer)"
[[ -f "$mimeapps" ]] || fail "--set-default did not create $mimeapps"
# The freedesktop spec stores the desktop file name, so other desktops and
# `xdg-mime` can read what Aurora wrote.
grep -q '^text/plain=org.example.Writer.desktop;$' "$mimeapps" \
    || fail "mimeapps.list does not record the choice"
chosen="$("$OPEN" --dry-run "$TMP/notes.txt")"
[[ "$chosen" == *"org.example.Writer"* ]] || fail "the new default is not used: $chosen"

# The choice survives a rewrite of a different type.
"$OPEN" --set-default image/png org.example.Viewer >/dev/null
grep -q '^text/plain=org.example.Writer.desktop;$' "$mimeapps" \
    || fail "rewriting one type dropped the other"
grep -q '^image/png=org.example.Viewer.desktop;$' "$mimeapps" \
    || fail "the new type was not written"

# ---- Part 2: the file manager's Open With dialog ---------------------------
# Point the file manager at a directory whose PNG has two handlers but no
# configured default, and have it open that file as if double-clicked. The
# dialog must appear instead of nothing happening.
LISTING="$TMP/listing"
mkdir -p "$LISTING"
printf 'png\n' >"$LISTING/photo.png"
rm -f "$mimeapps"

SOCKET="wayland-openwith-$$-$RANDOM"
: >"$TMP/comp.log"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    "$BIN_DIR/aurora-comp" \
    --backend headless \
    --socket "$SOCKET" \
    --exit-after-ms 30000 \
    --no-xwayland \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!
wait_for_socket "$SOCKET" || fail "the compositor socket did not appear"
env AURORA_FILES_START="$LISTING" \
    AURORA_FILES_OPEN="$LISTING/photo.png" \
    XDG_DATA_HOME="$XDG_DATA_HOME" XDG_DATA_DIRS="$XDG_DATA_DIRS" \
    XDG_CONFIG_HOME="$XDG_CONFIG_HOME" HOME="$HOME" \
    WAYLAND_DISPLAY="$SOCKET" \
    "$FILES" >"$TMP/files.log" 2>&1 &
APP_PID=$!

wait_for_log "$TMP/comp.log" 'mapped window' 150 || fail "the file manager never mapped"
capture_headless "$DIALOG_OUT" || fail "could not capture the dialog"
wait_for_log "$TMP/comp.log" 'portal screenshot written' 100 || fail "missing screenshot completion"
[[ -s "$DIALOG_OUT" ]] || fail "missing file-manager screenshot"

# The dialog card is centred on a dimmed listing. Require readable text inside
# the card and the accent highlight of the selected candidate row.
dialog_ink="$(convert "$DIALOG_OUT" -crop 420x260+430+270 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (r+g+b > 330) n += $1+0 } END { print n+0 }')"
(( dialog_ink > 900 )) || fail "the Open With dialog drew no text ($dialog_ink px)"

# The selected candidate row is a translucent accent fill. The card is centred
# (x 288..704, y 264..520) and the first row sits at y 340..376, so sample
# that band for the mint tint configured above.
rows="$(convert "$DIALOG_OUT" -crop 388x36+306+340 +repage \
    -format %c histogram:info:- | awk -F'[(,)]' '{ r=$2+0; g=$3+0; b=$4+0;
        if (g > r + 16 && g > b + 4) n += $1+0 } END { print n+0 }')"
(( rows > 400 )) || fail "the dialog shows no highlighted candidate row ($rows px)"

echo "Open With test passed: MIME detection, candidates, exit 3, sandboxed launch, saved default and the dialog"
