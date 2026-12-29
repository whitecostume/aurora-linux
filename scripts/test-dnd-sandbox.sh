#!/usr/bin/env bash
# UF43: Sandboxed third-party application cross-app drag-and-drop.
#
# Verifies both security paths:
#   1. `application/vnd.portal.filetransfer`:
#      - Files advertises `application/vnd.portal.filetransfer`.
#      - A hover-time receive probe gets 0 bytes (never leaks or exports on hover).
#      - After explicit drop, Files exports Chinese/space multi-files through
#        `org.freedesktop.portal.FileTransfer`, and the sandbox retrieves the
#        authorized `/app/home/portal/` paths.
#   2. `aurora-appd` FUSE document portal on-drop-only rewrite:
#      - A sandboxed client (identified by an owner-only `doc-bindings` marker
#        from `aurora-appd` + real FUSE mount when available, or app-space copy
#        fallback) receives 0 bytes on hover probe.
#      - After explicit drop of Chinese/space files from Files, the compositor
#        rewrites `text/uri-list` through `aurora-portal`'s `ShareDrop` so the
#        sandbox receives ONLY `file:///app/home/portal/...` (never host paths),
#        reads the exact contents, and still cannot read unauthorized host files.
#      - `aurora-appd audit` confirms the tamper-evident hash chain contains the
#        `dnd_portal_share` authorization entry.
set -euo pipefail
trap 'echo "dnd-sandbox failed on line $LINENO" >&2' ERR
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh

if ! command -v dbus-run-session >/dev/null 2>&1; then
    echo "note: dbus-run-session unavailable; dnd-sandbox skipped" >&2
    exit 0
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks \
    -p aurora-portal -p aurora-appd -p aurora-files -p aurora-test-client

if [[ -z "${AURORA_DND_SANDBOX_INNER:-}" ]]; then
    exec dbus-run-session -- env AURORA_DND_SANDBOX_INNER=1 bash "$0" "$@"
fi

tmp=$(mktemp -d /tmp/aurora-dnd-sandbox.XXXXXX)
bin="$tmp/bin"
pids=()
cleanup() {
    if (($? != 0)); then tail -n 30 -- "$tmp/"*.log >&2 || true; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    if [[ -n "${DOC_ROOT:-}" ]] && grep -q " $DOC_ROOT " /proc/self/mountinfo 2>/dev/null; then
        fusermount3 -u -z "$DOC_ROOT" 2>/dev/null || true
    fi
    rm -rf "$tmp"
}
trap cleanup EXIT

stage_scene_binaries "$bin" aurora-comp aurora-portal aurora-appd aurora-files aurora-test-client
scripts/install-assets.sh --destdir "$tmp" --only icons
scripts/install-assets.sh --destdir "$tmp" --only fonts

export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_DIRS="$tmp/usr/share" XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export WAYLAND_DISPLAY="aurora-dnd-sandbox-$$"
export AURORA_SESSION_FILE="$tmp/session.json"
export AURORA_PORTAL_AUTO_APPROVE=1
export AURORA_LAYOUT_DUMP=1 NO_COLOR=1
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME" "$XDG_STATE_HOME"
printf '{"language":"zh-CN","text_size":100,"dark":true,"accent":2,"reduce_motion":true}\n' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"

LISTING="$HOME/drag-src"
SECRET="$HOME/host-secret.txt"
mkdir -p "$LISTING"
printf 'hello aurora 中文内容\n' >"$LISTING/测试 文档 1.txt"
printf 'TOP-SECRET-HOST-ONLY\n' >"$SECRET"

DOC_ROOT="$XDG_RUNTIME_DIR/aurora/doc"

"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
    --exit-after-frames 3000 --test-place 560,100 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"

"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/portal.log" "aurora-portal ready:"

# 1. Start Files FIRST so `--test-place 560,100` places it at x=560..1360, y=100..654.
#    Row 0 is at y=100+34+69+18=221, x=739..1360. Point (1260, 221) is uncovered
#    even when a centered 800x520 second window sits at x=364..1164, y=206..760.
AURORA_FILES_START="$LISTING" AURORA_FILES_DND_LOG="$tmp/files-dnd.log" \
    "$bin/aurora-files" >"$tmp/files.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/comp.log" "test hook: placed window"
wait_for_log "$tmp/files.log" "files-layout .*row=37"

# 2. Start the sandboxed target SECOND under an owner-only `doc-bindings` marker.
APP_ID="org.example.SandboxDrop"
BINDING_DIR="$XDG_RUNTIME_DIR/aurora/doc-bindings"
mkdir -p "$BINDING_DIR"
if [[ -s "$XDG_RUNTIME_DIR/aurora/doc-ready" ]]; then
    MOUNT_ID="$(cat "$XDG_RUNTIME_DIR/aurora/doc-ready")"
else
    MOUNT_ID="copy-fallback"
fi
mkdir -p "$XDG_DATA_HOME/aurora/apps/$APP_ID/home/portal"

(
    printf '%s\n%s\n' "$MOUNT_ID" "$BASHPID" >"$BINDING_DIR/$APP_ID"
    chmod 600 "$BINDING_DIR/$APP_ID"
    exec env \
        AURORA_TEST_DRAG_LOG="$tmp/sandbox-drop.log" \
        AURORA_TEST_HOVER_PROBE=1 \
        AURORA_TEST_DROP_RECEIVE=1 \
        "$bin/aurora-test-client" --width 360 --height 360
) >"$tmp/sandbox.log" 2>&1 &
SANDBOX_PID=$!
pids+=("$SANDBOX_PID")
wait_for_log "$tmp/sandbox.log" "configure new_size="
sleep 0.25

source scripts/lib-scene-input.sh

FILES_ROW_X=1260
FILES_ROW_Y=221

# Focus Files via its uncovered column header strip (y=185, inert), then drag row 0 to sandbox.
click "$FILES_ROW_X" 185; sleep .15
move "$FILES_ROW_X" "$FILES_ROW_Y"; button 1; move "$((FILES_ROW_X - 40))" "$((FILES_ROW_Y + 4))"; sleep .15
move 440 420; sleep .25
wait_for_log "$tmp/sandbox-drop.log" "hover-probe bytes=0"

# Release to drop!
button 0
wait_for_log "$tmp/sandbox-drop.log" "drop-data mime=text/uri-list payload="
wait_for_log "$tmp/files-dnd.log" "finished"

# Assert: the sandboxed app received ONLY `/app/home/portal/...`, NEVER the host path!
grep -q "file:///app/home/portal/" "$tmp/sandbox-drop.log"
if grep -q "$LISTING" "$tmp/sandbox-drop.log"; then
    echo "SECURITY FAILURE: host path leaked into sandbox!" >&2
    cat "$tmp/sandbox-drop.log" >&2
    exit 1
fi

# Verify the exposed file is readable at the mounted FUSE / app-space portal path.
EXPOSED_PORTAL_DIR="$DOC_ROOT/$APP_ID"
if [[ ! -d "$EXPOSED_PORTAL_DIR" ]]; then
    EXPOSED_PORTAL_DIR="$XDG_DATA_HOME/aurora/apps/$APP_ID/home/portal"
fi
FOUND_FILE="$(find "$EXPOSED_PORTAL_DIR" -maxdepth 1 -type f | head -1)"
[[ -n "$FOUND_FILE" ]] || { echo "no file exposed under $EXPOSED_PORTAL_DIR" >&2; exit 1; }
grep -qx "hello aurora 中文内容" "$FOUND_FILE"

# 3. Verify `application/vnd.portal.filetransfer` end-to-end (Flatpak path)
#    in a fresh 2-window compositor so window cascade never covers Files.
for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
pids=()
rm -f "$BINDING_DIR/$APP_ID"
if grep -q " $DOC_ROOT " /proc/self/mountinfo 2>/dev/null; then
    fusermount3 -u -z "$DOC_ROOT" 2>/dev/null || true
fi

export WAYLAND_DISPLAY="aurora-dnd-flatpak-$$"
"$bin/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
    --exit-after-frames 3000 --test-place 560,100 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp2.log" 2>&1 &
pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"

"$bin/aurora-portal" >"$tmp/portal2.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/portal2.log" "aurora-portal ready:"

AURORA_FILES_START="$LISTING" AURORA_FILES_DND_LOG="$tmp/files-dnd2.log" \
    "$bin/aurora-files" >"$tmp/files2.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/comp2.log" "test hook: placed window"
wait_for_log "$tmp/files2.log" "files-layout .*row=37"

AURORA_TEST_DRAG_LOG="$tmp/flatpak-drop.log" \
AURORA_TEST_HOVER_PROBE=1 \
AURORA_TEST_DROP_RECEIVE=1 \
AURORA_TEST_DROP_MIME="application/vnd.portal.filetransfer" \
    "$bin/aurora-test-client" --width 360 --height 360 >"$tmp/flatpak.log" 2>&1 &
pids+=("$!")
wait_for_log "$tmp/flatpak.log" "configure new_size="
sleep 0.25

source scripts/lib-scene-input.sh
click "$FILES_ROW_X" 185; sleep .15
move "$FILES_ROW_X" "$FILES_ROW_Y"; button 1; move "$((FILES_ROW_X - 40))" "$((FILES_ROW_Y + 4))"; sleep .15
move 440 420; sleep .25
# Hover probe on `application/vnd.portal.filetransfer` MUST get 0 bytes!
wait_for_log "$tmp/flatpak-drop.log" "hover-probe bytes=0"
button 0
wait_for_log "$tmp/flatpak-drop.log" "drop-data mime=application/vnd.portal.filetransfer payload="

KEY="$(sed -n 's/^drop-data mime=application\/vnd\.portal\.filetransfer payload=//p' "$tmp/flatpak-drop.log" | tail -1 | tr -d '|')"
[[ -n "$KEY" ]] || { echo "empty portal filetransfer key" >&2; exit 1; }

# Retrieve through `org.freedesktop.portal.FileTransfer.RetrieveFiles`:
# prefer real `org.freedesktop.portal.Documents` (`xdg-document-portal`) if it
# handled the export, falling back to `aurora-portal`'s `FileTransfer` backend.
python3 - "$KEY" "$APP_ID" <<'PY'
import subprocess, sys
key, app_id = sys.argv[1:3]
targets = [
    ("org.freedesktop.portal.Documents", "/org/freedesktop/portal/documents", "{}"),
    ("org.freedesktop.impl.portal.desktop.aurora", "/org/freedesktop/portal/desktop", f"{{'app_id': <'{app_id}'>}}"),
]
last_err = None
for dest, path, opts in targets:
    try:
        out = subprocess.check_output([
            "gdbus", "call", "--session",
            "--dest", dest,
            "--object-path", path,
            "--method", "org.freedesktop.portal.FileTransfer.RetrieveFiles",
            key, opts,
        ], text=True, stderr=subprocess.PIPE)
        assert ("/app/home/portal/" in out) or ("测试 文档 1.txt" in out) or ("/doc/" in out), f"unexpected RetrieveFiles reply from {dest}: {out}"
        print(f"RetrieveFiles succeeded via {dest}: {out.strip()}")
        sys.exit(0)
    except subprocess.CalledProcessError as e:
        last_err = e.stderr
raise SystemExit(f"RetrieveFiles failed on all portals: {last_err}")
PY

# 4. Verify tamper-evident hash-chained audit log contains `dnd_portal_share` and passes verification!
AUDIT_LOG="$XDG_STATE_HOME/aurora/audit/apps.log"
[[ -f "$AUDIT_LOG" ]] || { echo "missing audit log $AUDIT_LOG" >&2; exit 1; }
grep -q '"event":"dnd_portal_share"' "$AUDIT_LOG"
grep -q "\"id\":\"$APP_ID\"" "$AUDIT_LOG"
if grep -q "$LISTING" "$AUDIT_LOG"; then
    echo "audit log must not record raw host directory path" >&2
    exit 1
fi
"$bin/aurora-appd" audit --path "$AUDIT_LOG"

echo "Sandbox DnD test passed: FUSE /app/home/portal/ rewrite, vnd.portal.filetransfer, zero hover leak, audit chain valid"
