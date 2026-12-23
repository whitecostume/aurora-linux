#!/usr/bin/env bash
# aurora-ai protocol test: a real Unix socket, one approval round trip and the
# audit/history files it leaves behind.
#
# The service is driven directly rather than through the shell, so this covers
# the security boundary on its own: 0600 socket, SO_PEERCRED (same uid here),
# nonce required exactly once, the typed actions and the audit chain.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-ai

# A9: aurora-shell must depend only on the protocol crate, never on the AI
# runtime or appd.
python3 - <<'PY'
import json, subprocess
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version=1", "--no-deps"], text=True))
pkgs = {p["name"]: p for p in meta["packages"]}
shell_deps = {d["name"] for d in pkgs["aurora-shell"]["dependencies"]}
assert "aurora-ai-proto" in shell_deps, f"aurora-shell missing aurora-ai-proto: {sorted(shell_deps)}"
assert "aurora-ai" not in shell_deps, f"aurora-shell must not depend on aurora-ai: {sorted(shell_deps)}"
assert "aurora-appd" not in shell_deps, f"aurora-shell must not depend on aurora-appd: {sorted(shell_deps)}"
proto_deps = {d["name"] for d in pkgs["aurora-ai-proto"]["dependencies"] if d.get("kind") is None}
assert proto_deps == {"serde"}, f"aurora-ai-proto runtime deps must be minimal: {sorted(proto_deps)}"
PY

command -v python3 >/dev/null || {
    echo "AI protocol test needs python3" >&2
    exit 1
}

TMP="$(mktemp -d /tmp/aurora-ai-test.XXXXXX)"
export HOME="$TMP/home"
export XDG_RUNTIME_DIR="$TMP/runtime"
export XDG_CONFIG_HOME="$TMP/home/.config"
export XDG_STATE_HOME="$TMP/home/.local/state"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_DATA_DIRS="$TMP/share"
mkdir -p "$HOME/Documents" "$HOME/Downloads/keepdir" "$XDG_RUNTIME_DIR" \
    "$XDG_CONFIG_HOME" "$XDG_STATE_HOME" "$XDG_DATA_HOME/applications" \
    "$XDG_DATA_DIRS/applications"
chmod 700 "$XDG_RUNTIME_DIR"
printf 'quarterly numbers\n' >"$HOME/Documents/quarterly-report.txt"
# The tidy scene: three complete files, an unfinished download, a dotfile and
# a directory that must all stay where they are.
printf 'report\n' >"$HOME/Downloads/report.txt"
printf 'notes\n' >"$HOME/Downloads/notes.md"
printf 'photo\n' >"$HOME/Downloads/photo.png"
printf 'half\n' >"$HOME/Downloads/big.part"
printf 'hidden\n' >"$HOME/Downloads/.hidden"
printf 'nested\n' >"$HOME/Downloads/keepdir/inside.txt"

# One desktop entry for the planner's open-app path. It is planned (and then
# cancelled), not executed: the sandbox belongs to appd's own tests.
cat >"$XDG_DATA_DIRS/applications/org.aurora.Editor.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Editor
Exec=/usr/bin/true
ENTRY

SOCKET="$XDG_RUNTIME_DIR/aurora-ai.sock"
LOG="$(mktemp)"
PID=""

cleanup() {
    if [[ -n "$PID" ]]; then
        kill "$PID" 2>/dev/null || true
        wait "$PID" 2>/dev/null || true
    fi
    rm -rf "$TMP"
    rm -f "$LOG"
}
trap cleanup EXIT

AURORA_AI_TEST_STEP_MS=50 "$CARGO_TARGET_DIR/debug/aurora-ai" --socket "$SOCKET" >"$LOG" 2>&1 &
PID=$!

for _ in $(seq 1 100); do
    [[ -S "$SOCKET" ]] && break
    sleep 0.05
done
if [[ ! -S "$SOCKET" ]]; then
    echo "AI protocol test failed: the socket did not appear" >&2
    cat "$LOG" >&2
    exit 1
fi

mode="$(stat -c '%a' "$SOCKET")"
if [[ "$mode" != "600" ]]; then
    echo "AI protocol test failed: socket mode is $mode, expected 600" >&2
    exit 1
fi

python3 - "$SOCKET" <<'PY'
import json
import os
import socket
import sys

path = sys.argv[1]
sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
sock.connect(path)
reader = sock.makefile("rb")


def send(request):
    sock.sendall(json.dumps(request).encode() + b"\n")


def read():
    line = reader.readline()
    if not line:
        raise SystemExit("service closed the connection")
    return json.loads(line)


def require(condition, message):
    if not condition:
        raise SystemExit(message)


# 1. A setting plan and a full approval loop.
send({"type": "plan", "prompt": "切换到浅色主题"})
plan_msg = read()
require(plan_msg["type"] == "plan", f"expected a plan, got {plan_msg}")
plan = plan_msg["plan"]
nonce = plan_msg["nonce"]
require(plan["actions"][0]["kind"] == "toggle_setting", "wrong action")
require(plan["actions"][0]["value"] is False, "light theme must set dark=false")
require(plan["steps"][0]["scope"] == "写入设置", "wrong step scope")

# A wrong nonce must not execute.
err = None
send({"type": "execute", "plan_id": plan["id"], "nonce": "not-the-nonce"})
err = read()
require(err["type"] == "error", f"wrong nonce was accepted: {err}")

send({"type": "execute", "plan_id": plan["id"], "nonce": nonce})
started = read()
require(started["type"] == "started" and started["total"] == 1, f"no started: {started}")
progress = read()
require(progress["type"] == "progress" and progress["done"] == 1, f"no progress: {progress}")
done = read()
require(done["type"] == "done", f"no done: {done}")
require("深色" in done["summary"], f"unexpected summary: {done}")

# The setting file is the real one the compositor polls.
settings_path = os.path.join(os.environ["XDG_CONFIG_HOME"], "aurora", "settings.json")
settings = json.load(open(settings_path))
require(settings["dark"] is False, "the setting write did not land")

# Replaying the same nonce must fail.
send({"type": "execute", "plan_id": plan["id"], "nonce": nonce})
err = read()
require(err["type"] == "error", f"the nonce was accepted twice: {err}")

# 2. History is readable and contains the completed plan.
send({"type": "history", "limit": 5})
history = read()
require(history["type"] == "history", f"expected history, got {history}")
require(history["entries"][0]["plan_id"] == plan["id"], "history is missing the plan")
require(history["entries"][0]["status"] == "done", "history status is wrong")

# 3. A search plan executes read-only and counts the fixture file.
send({"type": "plan", "prompt": "搜索 quarterly"})
search_plan = read()
require(search_plan["type"] == "plan", f"expected search plan, got {search_plan}")
send({
    "type": "execute",
    "plan_id": search_plan["plan"]["id"],
    "nonce": search_plan["nonce"],
})
require(read()["type"] == "started", "search did not start")
search_progress = read()
require(search_progress["type"] == "progress", "search did not progress")
require("1 个文件" in search_progress["detail"], f"search count: {search_progress}")
require(read()["type"] == "done", "search did not finish")

# 4. Open-app planning resolves the desktop entry; cancel before execution.
send({"type": "plan", "prompt": "打开 Editor"})
open_plan = read()
require(open_plan["type"] == "plan", f"expected open plan, got {open_plan}")
require(open_plan["plan"]["actions"][0]["kind"] == "open_app", "wrong open action")
send({"type": "cancel", "plan_id": open_plan["plan"]["id"]})
require(read()["type"] == "cancelled", "cancel did not cancel")
send({
    "type": "execute",
    "plan_id": open_plan["plan"]["id"],
    "nonce": open_plan["nonce"],
})
require(read()["type"] == "error", "a cancelled plan executed")

# 5. Tidy Downloads: one typed move per complete top-level file, four design
# steps, per-file progress, and an undo that puts every file back.
downloads = os.path.join(os.environ["HOME"], "Downloads")
documents = os.path.join(os.environ["HOME"], "Documents")
send({"type": "plan", "prompt": "整理下载文件夹，按项目归档"})
tidy_msg = read()
require(tidy_msg["type"] == "plan", f"tidy was not planned: {tidy_msg}")
tidy = tidy_msg["plan"]
tidy_nonce = tidy_msg["nonce"]
require(len(tidy["actions"]) == 3, f"expected one action per file: {tidy['actions']}")
require(all(a["kind"] == "move_files" for a in tidy["actions"]), "tidy must only move files")
require(len(tidy["steps"]) == 4, f"the design has four steps: {tidy['steps']}")
require(len(tidy["writes"]) == 3, f"the plan must list its writes: {tidy['writes']}")
require(
    all(path.startswith(documents + os.sep) for path in tidy["writes"]),
    f"a write is outside Documents: {tidy['writes']}",
)
send({"type": "execute", "plan_id": tidy["id"], "nonce": tidy_nonce})
started = read()
require(started["type"] == "started" and started["total"] == 3, f"no started: {started}")
for index in range(1, 4):
    progress = read()
    require(progress["type"] == "progress", f"no progress: {progress}")
    require(progress["done"] == index and progress["total"] == 3, f"progress: {progress}")
    require(" → " in progress["detail"], f"per-file detail: {progress}")
tidy_done = read()
require(tidy_done["type"] == "done", f"tidy did not finish: {tidy_done}")
require(tidy_done["undo"], "a filesystem plan must promise undo")

archive = os.path.join(documents, "项目")
for name in ("report.txt", "notes.md", "photo.png"):
    require(os.path.isfile(os.path.join(archive, name)), f"{name} was not archived")
    require(not os.path.exists(os.path.join(downloads, name)), f"{name} is still in Downloads")
for name in ("big.part", ".hidden"):
    require(os.path.isfile(os.path.join(downloads, name)), f"{name} was touched")
require(os.path.isdir(os.path.join(downloads, "keepdir")), "the directory was moved")
require(
    os.path.isfile(os.path.join(downloads, "keepdir", "inside.txt")),
    "the directory's contents were touched",
)

send({"type": "history", "limit": 5})
history = read()
require(history["type"] == "history", f"expected history, got {history}")
require(history["entries"][0]["plan_id"] == tidy["id"], "the tidy row is missing")
require(history["entries"][0]["status"] == "done", "the tidy row is not done")

send({"type": "undo", "plan_id": tidy["id"]})
undone = read()
require(undone["type"] == "undone", f"undo failed: {undone}")
require("3" in undone["detail"], f"undo detail: {undone}")
for name in ("report.txt", "notes.md", "photo.png"):
    require(os.path.isfile(os.path.join(downloads, name)), f"{name} was not restored")
    require(not os.path.exists(os.path.join(archive, name)), f"{name} is still archived")
for name in ("big.part", ".hidden"):
    require(os.path.isfile(os.path.join(downloads, name)), f"{name} moved during undo")
require(
    os.path.isfile(os.path.join(downloads, "keepdir", "inside.txt")),
    "the directory moved during undo",
)
send({"type": "history", "limit": 5})
after_undo = read()
require(after_undo["type"] == "history", f"expected history after undo: {after_undo}")
require(after_undo["entries"][0]["plan_id"] == tidy["id"], "the undo row is missing")
require(after_undo["entries"][0]["status"] == "undone", "the history did not record undo")

# Undo is offered once; the record is consumed.
send({"type": "undo", "plan_id": tidy["id"]})
require(read()["type"] == "error", "the undo record was consumed twice")

# 5b. A source that disappears after planning leaves the completed part
# reversible: the executor returns an error but keeps the typed undo record.
for name in ("report.txt", "notes.md", "photo.png"):
    os.replace(os.path.join(downloads, name), os.path.join(archive, name))
for name in ("late-a.txt", "late-b.txt"):
    with open(os.path.join(downloads, name), "w", encoding="utf-8") as handle:
        handle.write(name)
send({"type": "plan", "prompt": "整理下载文件夹，按项目归档"})
partial_msg = read()
require(partial_msg["type"] == "plan", f"partial tidy was not planned: {partial_msg}")
partial = partial_msg["plan"]
require(len(partial["actions"]) == 2, f"expected two late files: {partial['actions']}")
os.remove(os.path.join(downloads, "late-b.txt"))
send({"type": "execute", "plan_id": partial["id"], "nonce": partial_msg["nonce"]})
require(read()["type"] == "started", "partial tidy did not start")
first = read()
require(first["type"] == "progress", f"first file did not move: {first}")
partial_error = read()
require(partial_error["type"] == "error", f"the missing file was ignored: {partial_error}")
require(not os.path.exists(os.path.join(downloads, "late-a.txt")), "late-a did not move")
send({"type": "undo", "plan_id": partial["id"]})
partial_undo = read()
require(partial_undo["type"] == "undone", f"partial undo failed: {partial_undo}")
require("1" in partial_undo["detail"], f"partial undo detail: {partial_undo}")
require(
    os.path.isfile(os.path.join(downloads, "late-a.txt")),
    "the completed half was not reversed",
)
os.remove(os.path.join(downloads, "late-a.txt"))

# 5c. Cancelling between two actions rolls the completed part back, and the
# executing connection answers with its own `cancelled` detail.
for name in ("cancel-a.txt", "cancel-b.txt", "cancel-c.txt"):
    with open(os.path.join(downloads, name), "w", encoding="utf-8") as handle:
        handle.write(name)
send({"type": "plan", "prompt": "整理下载文件夹，按项目归档"})
cancel_msg = read()
require(cancel_msg["type"] == "plan", f"cancel tidy was not planned: {cancel_msg}")
require(len(cancel_msg["plan"]["actions"]) == 3, f"cancel actions: {cancel_msg}")
send({
    "type": "execute",
    "plan_id": cancel_msg["plan"]["id"],
    "nonce": cancel_msg["nonce"],
})
require(read()["type"] == "started", "cancel tidy did not start")
first = read()
require(first["type"] == "progress", f"cancel tidy did not move: {first}")
send({"type": "cancel", "plan_id": cancel_msg["plan"]["id"]})
cancel_replies = [read(), read()]
require(
    all(reply["type"] == "cancelled" for reply in cancel_replies),
    f"expected two cancellations: {cancel_replies}",
)
cancel_details = [reply["detail"] for reply in cancel_replies]
require(
    any(detail == "已请求取消" for detail in cancel_details),
    f"the cancel request was not acknowledged: {cancel_details}",
)
require(
    any("已取消" in detail and "恢复" in detail for detail in cancel_details),
    f"the rollback was not reported: {cancel_details}",
)
for name in ("cancel-a.txt", "cancel-b.txt", "cancel-c.txt"):
    require(
        os.path.isfile(os.path.join(downloads, name)),
        f"{name} stayed half-moved after cancel",
    )
    require(not os.path.exists(os.path.join(archive, name)), f"{name} is still archived")
    os.remove(os.path.join(downloads, name))

# 6. An unsupported task is refused with the supported set, not guessed.
send({"type": "plan", "prompt": "帮我写一封给供应商的邮件"})
unsupported = read()
require(unsupported["type"] == "error", f"unsupported task was accepted: {unsupported}")
require("打开应用" in unsupported["message"], "the refusal does not name the supported set")

# 7. The service reads the interface language from settings.json on each
# request, so plan text follows a change made in Settings without a restart.
config = os.path.join(os.environ["XDG_CONFIG_HOME"], "aurora")
os.makedirs(config, exist_ok=True)
with open(os.path.join(config, "settings.json"), "w", encoding="utf-8") as handle:
    json.dump({"language": "en"}, handle)
send({"type": "plan", "prompt": "switch to light theme"})
english = read()
require(english["type"] == "plan", f"expected an English plan, got {english}")
require(
    english["plan"]["summary"] == "Turn off Dark theme",
    f"summary did not follow settings.json: {english['plan']['summary']}",
)
require(
    english["plan"]["steps"][0]["scope"] == "Write settings",
    f"scope did not follow settings.json: {english['plan']['steps'][0]['scope']}",
)

# 8. Settings undo restores the old value through the same checked file.
send({
    "type": "execute",
    "plan_id": english["plan"]["id"],
    "nonce": english["nonce"],
})
require(read()["type"] == "started", "the English setting plan did not start")
require(read()["type"] == "progress", "the English setting plan did not progress")
require(read()["type"] == "done", "the English setting plan did not finish")
with open(settings_path, encoding="utf-8") as handle:
    require(json.load(handle)["dark"] is False, "the English plan did not write dark=false")
send({"type": "undo", "plan_id": english["plan"]["id"]})
settings_undo = read()
require(settings_undo["type"] == "undone", f"setting undo failed: {settings_undo}")
with open(settings_path, encoding="utf-8") as handle:
    require(json.load(handle)["dark"] is True, "undo did not restore dark=true")

print("ai protocol ok")
PY

AUDIT="$XDG_STATE_HOME/aurora/audit/apps.log"
if [[ ! -s "$AUDIT" ]]; then
    echo "AI protocol test failed: no audit log" >&2
    cat "$LOG" >&2
    exit 1
fi
grep -q '"event":"ai"' "$AUDIT" || {
    echo "AI protocol test failed: the audit log has no ai event" >&2
    cat "$AUDIT" >&2
    exit 1
}
grep -q '"phase":"execute"' "$AUDIT" || {
    echo "AI protocol test failed: the audit log has no execute phase" >&2
    exit 1
}
grep -q '"result":"done"' "$AUDIT" || {
    echo "AI protocol test failed: the audit log has no done result" >&2
    exit 1
}
grep -q '"phase":"undo"' "$AUDIT" || {
    echo "AI protocol test failed: the audit log has no undo phase" >&2
    exit 1
}

HISTORY="$XDG_STATE_HOME/aurora/ai-history.json"
[[ -s "$HISTORY" ]] || {
    echo "AI protocol test failed: no history file" >&2
    exit 1
}
mode="$(stat -c '%a' "$HISTORY")"
if [[ "$mode" != "600" ]]; then
    echo "AI protocol test failed: history mode is $mode, expected 600" >&2
    exit 1
fi

# The chain's seq/prev/hash structure and `aurora-appd audit` acceptance are
# covered by `aurora-ai`'s unit test (`plan_and_execution_entries_extend_the_audit_chain`);
# this scene test checks the fields the UI and an operator rely on without
# building the whole appd binary.

if [[ "${AURORA_DEBUG:-0}" == "1" ]]; then
    echo "--- service ---"
    cat "$LOG"
    echo "--- audit ---"
    cat "$AUDIT"
fi

echo "AI protocol test passed: socket 0600, approval, tidy+undo, search, cancel, audit chain"
