#!/usr/bin/env bash
# The AI tab, the progress card, the permission modal and post-completion undo,
# driven through the real service at the design's 1440x900 reference.
#
# Scenes:
#   1. the AI tab with three history rows and the context card;
#   2. a prompt produces the 520 px permission modal;
#   3. allowing a settings plan writes the setting and records history;
#   4. the tidy plan's four real steps in the 520 px modal;
#   5. a tidy plan is captured mid-execution: the 134 px card, the real file
#      count, the accent bar and both buttons;
#   6. clicking 撤销 stops the plan and the service rolls every file back;
#   7. 后台运行 hides the card while the plan finishes, then the toast/history
#      arrive;
#   8. the newest history row's 撤销 restores the moved files;
#   9. the same progress card in the light theme.
#
# Scenes 5–9 capture through the compositor's control socket once the shell
# reaches the state under test. The service can wait after the first move so
# rendering or dispatch delays cannot let the plan finish before the test acts.
set -euo pipefail
export AURORA_DEV_UNSIGNED=1
export AURORA_TEST_SCREENSHOT_CLIENT="$(command -v python3)"

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-ai

TMP="$(mktemp -d /tmp/aurora-ai-ui.XXXXXX)"
export HOME="$TMP/home"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_STATE_HOME="$TMP/home/.local/state"
export XDG_CONFIG_HOME="$TMP/home/.config"
export XDG_DATA_DIRS="$TMP/share"
export XDG_RUNTIME_DIR="$TMP/runtime"
mkdir -p "$XDG_DATA_HOME/applications" "$XDG_STATE_HOME/aurora" \
    "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_DIRS/applications" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
mkdir -p out

# The reference screenshots and input coordinates use the 100% layout.
SETTINGS_FILE="$XDG_CONFIG_HOME/aurora/settings.json"
printf '{"text_size":100}\n' >"$SETTINGS_FILE"

DATA_ROOT="$TMP/assets"
if bash "$ROOT/scripts/install-assets.sh" --destdir "$DATA_ROOT" >/dev/null 2>&1; then
    export XDG_DATA_DIRS="$DATA_ROOT/usr/share:$XDG_DATA_DIRS"
fi

NOW=$(date +%s)
write_history() {
    cat >"$XDG_STATE_HOME/aurora/ai-history.json" <<HIST
{"entries":[
 {"plan_id":"ai-demo-1","summary":"切换到浅色主题","status":"done","detail":"已关闭「深色主题」","time":$((NOW-120))},
 {"plan_id":"ai-demo-2","summary":"搜索「设计」","status":"done","detail":"找到 3 个文件","time":$((NOW-3600))},
 {"plan_id":"ai-demo-3","summary":"打开 Editor","status":"done","detail":"已启动「Editor」","time":$((NOW-86400))}
]}
HIST
}
write_history

AI_LOG="$TMP/ai.log"
AI_RESUME_FILE="$TMP/resume-ai"
# When a scene sets the resume path, the service waits for that file before
# moving the second fixture. The step delay gives the drawer time to open.
start_ai_service() {
    local step="${1:-150}"
    AURORA_AI_TEST_STEP_MS="$step" \
        "$CARGO_TARGET_DIR/debug/aurora-ai" \
        --socket "$XDG_RUNTIME_DIR/aurora-ai.sock" >>"$AI_LOG" 2>&1 &
    AI_PID=$!
    for _ in $(seq 1 100); do
        [[ -S "$XDG_RUNTIME_DIR/aurora-ai.sock" ]] && return 0
        sleep 0.05
    done
    return 1
}
start_ai_service 150 || {
    echo "AI UI test failed: the service did not start" >&2
    exit 1
}

# A control scene exercised one plan; a fresh service (and the design's demo
# history) keeps the next scene's capture from inheriting the last one's rows
# and in-memory undo records.
reset_ai_session() {
    local step="${1:-150}"
    kill "$AI_PID" 2>/dev/null || true
    wait "$AI_PID" 2>/dev/null || true
    rm -f "$XDG_RUNTIME_DIR/aurora-ai.sock" "$AI_RESUME_FILE"
    write_history
    start_ai_service "$step" || {
        echo "AI UI test failed: the service did not restart" >&2
        exit 1
    }
}

COMP_PID=""
SHELL_PID=""
LAST_LOG="$TMP/shell.log"
cleanup() {
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    kill "$AI_PID" 2>/dev/null || true
    wait "$AI_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

fail() {
    echo "AI UI test failed: $*" >&2
    [[ -f "$LAST_LOG" ]] && tail -80 "$LAST_LOG" >&2
    cat "$AI_LOG" >&2
    exit 1
}

wait_for_socket() {
    local socket="$1"
    for _ in $(seq 1 100); do
        [[ -S "$XDG_RUNTIME_DIR/$socket" ]] && return 0
        sleep 0.05
    done
    return 1
}

# --- fixed-frame scenes (the original tab/modal/settings coverage) ---------

run_scene() {
    local out="$1" frame="$2" exit_frame="$3" log="$4"
    shift 4
    local socket="wayland-ai-ui-$$-$RANDOM"
    LAST_LOG="$log"
    : >"$log"
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --size "${SCENE_SIZE:-1440x900}" \
        --screenshot "$out" \
        --screenshot-frame "$frame" \
        --exit-after-frames "$exit_frame" \
        --no-xwayland \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "the compositor socket did not appear"
    env WAYLAND_DISPLAY="$socket" "$@" \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >"$log" 2>&1 &
    SHELL_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
    [[ -s "$out" ]] || fail "no screenshot $out"
}

# --- control-socket scenes ------------------------------------------------

# Start a compositor with no fixed screenshot and a shell that the test drives
# through the AURORA_AI_* hooks. `finish_control_scene` waits for the capture.
run_control_scene() {
    local log="$1"
    shift
    local socket="wayland-ai-ui-$$-$RANDOM"
    LAST_LOG="$log"
    : >"$log"
    timeout 40 "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --size 1440x900 \
        --exit-after-frames 1200 \
        --no-xwayland \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || fail "the compositor socket did not appear"
    for _ in $(seq 1 100); do
        [[ -S "$XDG_RUNTIME_DIR/aurora-control.sock" ]] && break
        sleep 0.05
    done
    env WAYLAND_DISPLAY="$socket" "$@" \
        "$CARGO_TARGET_DIR/debug/aurora-shell" >"$log" 2>&1 &
    SHELL_PID=$!
}

request_screenshot() {
    local path="$1"
    python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" "$path" <<'PY'
import json, socket, sys
client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
client.settimeout(20)
client.connect(sys.argv[1])
client.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n')
assert json.loads(client.makefile().readline())["ok"]
client.sendall((json.dumps({"kind": "screenshot", "path": sys.argv[2]}) + "\n").encode())
data = b""
while b"\n" not in data:
    chunk = client.recv(4096)
    if not chunk:
        break
    data += chunk
response = json.loads(data)
if not response["ok"]:
    sys.exit(response["error"])
PY
}

finish_control_scene() {
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$SHELL_PID" 2>/dev/null || true
    wait "$SHELL_PID" 2>/dev/null || true
    SHELL_PID=""
}

# Wait for the shell to observe a state or for the service to persist it.
wait_for_match() {
    local file="$1" pattern="$2" timeout="${3:-15}"
    local i
    for ((i = 0; i < timeout * 50; i++)); do
        if grep -qE "$pattern" "$file" 2>/dev/null; then
            return 0
        fi
        sleep 0.02
    done
    return 1
}

seed_downloads() {
    rm -rf "$HOME/Downloads" "$HOME/Documents"
    mkdir -p "$HOME/Downloads" "$HOME/Documents"
    printf 'design notes\n' >"$HOME/Downloads/设计笔记.md"
    printf 'roadmap\n' >"$HOME/Downloads/路线图.txt"
    printf 'quote\n' >"$HOME/Downloads/报价单.pdf"
    printf 'shot\n' >"$HOME/Downloads/截图.png"
}

assert_downloads_restored() {
    local name
    for name in 设计笔记.md 路线图.txt 报价单.pdf 截图.png; do
        [[ -f "$HOME/Downloads/$name" ]] \
            || fail "cancel/undo did not restore $name to Downloads"
        [[ ! -e "$HOME/Documents/项目/$name" ]] \
            || fail "cancel/undo left $name in the archive"
    done
}

# Count accent (mint) pixels in a crop. `-fx` keeps this independent of the
# exact accent index; g-r is ~0.6 for the default mint and ~0 for grey/ink.
count_accent() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -fx 'g-r>0.15&&g>0.4?1:0' \
        -format '%[fx:mean*w*h]' info: 2>/dev/null | awk '{ printf "%d\n", $1 + 0.5 }'
}

crop_mean() {
    local file="$1" crop="$2"
    convert "$file" -crop "$crop" +repage -format '%[fx:mean]' info: 2>/dev/null
}

# The drawer is anchored to the top-right at 1440x900: its 402 px width starts
# at x=1038 and its pane (16 px padding) at x=1054, y=99. The AI prompt card is
# 151 px tall, so the progress card starts at y=260 and its `.ai-bar` at +50.
DRAWER_X=1054
PROGRESS_Y=260
progress_card_fill() {
    # A text-free slice of the card above the file lines; the same slice in the
    # 10 px gaps above and below the card is the drawer background.
    crop_mean "$1" "120x18+1300+262"
}
assert_progress_card_height() {
    local file="$1"
    local inside above below
    inside="$(progress_card_fill "$file")"
    above="$(crop_mean "$file" "120x6+1300+252")"
    below="$(crop_mean "$file" "120x6+1300+397")"
    awk -v i="$inside" -v a="$above" -v b="$below" 'BEGIN {
        if (i - a < 0.012 || i - b < 0.012) {
            printf "progress card fill not found: inside=%s above=%s below=%s\n", i, a, b > "/dev/stderr";
            exit 1;
        }
    }' || fail "the progress card is not the delivered 134 px box"
}

assert_no_progress_card() {
    local file="$1"
    local inside above
    inside="$(progress_card_fill "$file")"
    above="$(crop_mean "$file" "120x6+1300+252")"
    awk -v i="$inside" -v a="$above" 'BEGIN {
        if (i - a > 0.008) {
            printf "progress card still painted: inside=%s above=%s\n", i, a > "/dev/stderr";
            exit 1;
        }
    }' || fail "the background run kept drawing the card"
}

# 1. The AI tab.
run_scene out/frame-ai-tab.png 150 220 "$TMP/shell1.log" AURORA_AI_TAB=1
grep -q "smart centre open tab=Ai" "$TMP/shell1.log" || fail "the AI tab did not open"

# 2. A prompt opens the permission modal.
run_scene out/frame-ai-modal.png 200 280 "$TMP/shell2.log" \
    AURORA_AI_TAB=1 AURORA_AI_PROMPT="切换到浅色主题"
grep -q "ai modal open" "$TMP/shell2.log" || fail "the permission modal did not open"

# 3. Allowing writes the real setting and records history.
run_scene out/frame-ai-allow.png 260 340 "$TMP/shell3.log" \
    AURORA_AI_TAB=1 AURORA_AI_PROMPT="切换到浅色主题" AURORA_AI_ALLOW=1
grep -q '"dark": false' "$SETTINGS_FILE" 2>/dev/null \
    || fail "the approved plan did not write the setting"
grep -q '"status": "done"' "$XDG_STATE_HOME/aurora/ai-history.json" 2>/dev/null \
    || fail "the completed plan is missing from history"

# 4. The tidy plan's four real steps, counts and paths in the 520 px modal.
printf '{"text_size":100}\n' >"$SETTINGS_FILE"
for size in 1280x800 1440x900; do
    modal=out/frame-ai-tidy-modal.png
    if [[ "$size" == 1280x800 ]]; then modal=out/frame-ai-tidy-modal-small.png; fi
    reset_ai_session
    seed_downloads
    SCENE_SIZE="$size" run_scene "$modal" 200 280 "$TMP/shell-tidy-modal.log" \
        AURORA_AI_TAB=1 AURORA_AI_PROMPT="整理下载文件夹，按项目归档"
    grep -q "ai modal open" "$TMP/shell-tidy-modal.log" \
        || fail "the tidy permission modal did not open"
    # .modal blurs the drawer too. Sharp glyph edges survive a plain scrim.
    python3 - "$modal" <<'PY'
import sys
from PIL import Image, ImageChops
im = Image.open(sys.argv[1]).convert("L")
w = im.width
left = im.crop((w - 350, 60, w - 50, 210))
right = im.crop((w - 349, 60, w - 49, 210))
edge = ImageChops.difference(left, right).getextrema()[1]
assert edge < 14, f"unblurred drawer behind {sys.argv[1]}: {edge}"
PY
    # The four 34 px rows start 102 px below the centred card's top.
    x=$(((${size%x*} - 520) / 2 + 18))
    y=$(((${size#*x} - 323) / 2 + 113))
    [[ "$(identify -format '%wx%h' "$modal")" == "$size" ]] || fail "wrong size for $modal"
    for step in 0 1 2 3; do
        icon="$(count_accent "$modal" "12x12+$x+$((y + step * 34))")"
        [[ "$icon" -gt 3 ]] || fail "tidy modal step $((step + 1)) is missing"
    done
done

# 5. The progress card mid-execution, with the real 4-file count.
AURORA_AI_TEST_RESUME_FILE="$AI_RESUME_FILE" reset_ai_session
seed_downloads
run_control_scene "$TMP/shell-progress.log" \
    AURORA_AI_TAB=1 \
    AURORA_AI_PROMPT="整理下载文件夹，按项目归档" \
    AURORA_AI_ALLOW=1 \
    AURORA_AI_TEST_SYNC=1

wait_for_match "$TMP/shell-progress.log" 'ai progress drawn: done=1$' 20 \
    || fail "the tidy plan never repainted mid-plan progress"
# Let the drawer animation settle while the first progress frame stays current.
sleep 0.15
request_screenshot out/frame-ai-progress.png >/dev/null \
    || fail "the compositor refused the progress screenshot"
: >"$AI_RESUME_FILE"
finish_control_scene
[[ -s out/frame-ai-progress.png ]] || fail "no progress screenshot"
grep -q "ai execute approved" "$TMP/shell-progress.log" \
    || fail "the tidy plan was never approved"
grep -qE 'ai progress: done=[1-3] total=4' "$TMP/shell-progress.log" \
    || fail "the done/total line is not the real file count"
assert_progress_card_height out/frame-ai-progress.png
# The 3 px bar is partly filled (0 < f < 1), so the accent run is shorter than
# the 370 px track but clearly present.
bar="$(count_accent out/frame-ai-progress.png "370x3+1054+310")"
[[ "$bar" -gt 40 && "$bar" -lt 1100 ]] \
    || fail "the progress bar is not partially filled (accent pixels: $bar)"
# Both 26 px buttons carry their accent label.
left="$(count_accent out/frame-ai-progress.png "181x26+1054+354")"
right="$(count_accent out/frame-ai-progress.png "181x26+1243+354")"
[[ "$left" -gt 20 ]] || fail "the 撤销 button is not painted"
[[ "$right" -gt 20 ]] || fail "the 后台运行 button is not painted"

# 6. 撤销 mid-plan: the service rolls back every completed move.
AURORA_AI_TEST_RESUME_FILE="$AI_RESUME_FILE" reset_ai_session
seed_downloads
run_control_scene "$TMP/shell-cancel.log" \
    AURORA_AI_TAB=1 \
    AURORA_AI_PROMPT="整理下载文件夹，按项目归档" \
    AURORA_AI_ALLOW=1 \
    AURORA_AI_CANCEL_RUN=1

wait_for_match "$TMP/shell-cancel.log" 'ai cancel requested:' 20 \
    || fail "the progress card's 撤销 never fired"
wait_for_match "$TMP/shell-cancel.log" 'ai cancelled:' 20 \
    || fail "the service never confirmed the cancellation"
# The first Cancelled response acknowledges the request. Let the executor see
# it before the next move, then wait for the history it saves after rollback.
[[ "$(find "$HOME/Downloads" -maxdepth 1 -type f | wc -l)" -eq 3 ]] \
    || fail "cancellation did not interrupt the tidy plan after one move"
: >"$AI_RESUME_FILE"
wait_for_match "$XDG_STATE_HOME/aurora/ai-history.json" '"status": "cancelled"' 20 \
    || fail "the cancelled plan did not finish rolling back"
assert_downloads_restored
request_screenshot out/frame-ai-cancelled.png >/dev/null \
    || fail "the compositor refused the cancelled screenshot"
finish_control_scene
[[ -s out/frame-ai-cancelled.png ]] || fail "no cancelled screenshot"
assert_no_progress_card out/frame-ai-cancelled.png

# 7. 后台运行 hides the card, the plan still finishes, the toast and history
#    arrive.
AURORA_AI_TEST_RESUME_FILE="$AI_RESUME_FILE" reset_ai_session
seed_downloads
run_control_scene "$TMP/shell-background.log" \
    AURORA_AI_TAB=1 \
    AURORA_AI_PROMPT="整理下载文件夹，按项目归档" \
    AURORA_AI_ALLOW=1 \
    AURORA_AI_BACKGROUND=1

wait_for_match "$TMP/shell-background.log" 'ai run backgrounded:' 20 \
    || fail "the progress card's 后台运行 never fired"
: >"$AI_RESUME_FILE"
wait_for_match "$TMP/shell-background.log" 'ai done:' 20 \
    || fail "the background plan never completed"
sleep 0.4
request_screenshot out/frame-ai-background.png >/dev/null \
    || fail "the compositor refused the background screenshot"
finish_control_scene
[[ -s out/frame-ai-background.png ]] || fail "no background screenshot"
[[ "$(find "$HOME/Downloads" -maxdepth 1 -type f | wc -l)" -eq 0 ]] \
    || fail "the background plan did not move every file"
grep -q '"summary": "整理下载文件夹"' "$XDG_STATE_HOME/aurora/ai-history.json" \
    || fail "the background plan is missing from history"
grep -q 'toast: Aurora AI' "$TMP/shell-background.log" \
    || fail "the completion toast never fired"
assert_no_progress_card out/frame-ai-background.png

# 8. Post-completion undo from the newest history row.
reset_ai_session
seed_downloads
run_control_scene "$TMP/shell-undo.log" \
    AURORA_AI_TAB=1 \
    AURORA_AI_PROMPT="整理下载文件夹，按项目归档" \
    AURORA_AI_ALLOW=1 \
    AURORA_AI_UNDO=1

wait_for_match "$TMP/shell-undo.log" 'ai done:.*undo=true' 25 \
    || fail "the completed tidy plan did not offer undo"
wait_for_match "$TMP/shell-undo.log" 'ai undo requested:' 20 \
    || fail "the history row's 撤销 never fired"
wait_for_match "$TMP/shell-undo.log" 'ai undone:' 20 \
    || fail "the service never confirmed the undo"
sleep 0.4
assert_downloads_restored
grep -q '"status": "undone"' "$XDG_STATE_HOME/aurora/ai-history.json" \
    || fail "the undone plan is missing from history"
grep -q 'toast: Aurora AI' "$TMP/shell-undo.log" \
    || fail "the undo toast never fired"
request_screenshot out/frame-ai-undo.png >/dev/null \
    || fail "the compositor refused the undo screenshot"
finish_control_scene
[[ -s out/frame-ai-undo.png ]] || fail "no undo screenshot"

# 9. The same card in the light theme (design ai-progress-light.png). The
#    accent bar and labels must still read on the light glass.
printf '{"dark":false,"text_size":100}\n' >"$SETTINGS_FILE"
AURORA_AI_TEST_RESUME_FILE="$AI_RESUME_FILE" reset_ai_session 800
seed_downloads
run_control_scene "$TMP/shell-progress-light.log" \
    AURORA_AI_TAB=1 \
    AURORA_AI_PROMPT="整理下载文件夹，按项目归档" \
    AURORA_AI_ALLOW=1 \
    AURORA_AI_TEST_SYNC=1

wait_for_match "$TMP/shell-progress-light.log" 'ai progress drawn: done=1$' 20 \
    || fail "the light progress card never repainted"
sleep 0.15
request_screenshot out/frame-ai-progress-light.png >/dev/null \
    || fail "the compositor refused the light progress screenshot"
: >"$AI_RESUME_FILE"
finish_control_scene
[[ -s out/frame-ai-progress-light.png ]] || fail "no light progress screenshot"
bar="$(count_accent out/frame-ai-progress-light.png "370x3+1054+310")"
[[ "$bar" -gt 40 && "$bar" -lt 1100 ]] \
    || fail "the light progress bar is not partially filled (accent pixels: $bar)"
left="$(count_accent out/frame-ai-progress-light.png "181x26+1054+354")"
right="$(count_accent out/frame-ai-progress-light.png "181x26+1243+354")"
[[ "$left" -gt 20 ]] || fail "the light 撤销 button is not painted"
[[ "$right" -gt 20 ]] || fail "the light 后台运行 button is not painted"

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- AI service ---"
    cat "$AI_LOG"
    echo "--- undo shell ---"
    cat "$TMP/shell-undo.log"
fi

echo "AI UI test passed:"
echo "  out/frame-ai-tab.png out/frame-ai-modal.png out/frame-ai-allow.png"
echo "  out/frame-ai-tidy-modal.png out/frame-ai-progress.png"
echo "  out/frame-ai-cancelled.png out/frame-ai-background.png"
echo "  out/frame-ai-undo.png out/frame-ai-progress-light.png"
