#!/usr/bin/env bash
# Round 6 Flagship Chinese IME (UF22) end-to-end verification:
#   * I1: taffy Flex + aurora-scene candidate panel (horizontal, vertical,
#         right-click candidate menu, floating status capsule, NET badge,
#         output-edge auto-flip) + compositor `ime.cursor` query & trusted
#         `aurora-ime-panel` layer-shell gate;
#   * I2: deterministic rime-ice + Octagram LM asset staging & Sogou-habit
#         YAML overlays (rime_ice + 4 Shuangpin schemes);
#   * I3: Sogou `.scel` binary cell dictionary & `.txt` import into user Rime
#         dict, optional Cloud Pinyin default-OFF + consent + audit log +
#         runtime `aurora-ime-status.json` NET badge state;
#   * I4: panel layout + rasterization latency p99 <= 16 ms (60 Hz budget).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-ime -p aurora-appd

BIN="$CARGO_TARGET_DIR/debug"
OUT_DIR="${1:-out/ime-round6}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-ime-round6.XXXXXX)"
COMP_PID=""
cleanup() {
    if [[ -n "$COMP_PID" ]]; then
        kill "$COMP_PID" 2>/dev/null || true
        wait "$COMP_PID" 2>/dev/null || true
    fi
    rm -rf "$TMP"
}
trap cleanup EXIT

export HOME="$TMP/home"
export XDG_CONFIG_HOME="$TMP/config"
export XDG_DATA_HOME="$TMP/data"
export XDG_STATE_HOME="$TMP/state"
export XDG_RUNTIME_DIR="$TMP/run"
export AURORA_SESSION_FILE="$TMP/session.json"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"

# ---- 1. I2: Pinned asset fetcher fixture + Sogou-habit Rime overlays ------
RIME_STAGE="$TMP/rime-data"
bash "$ROOT/scripts/fetch-rime-assets.sh" --dest "$RIME_STAGE" --cache "$TMP/cache" --fixture
test -s "$RIME_STAGE/rime_ice.schema.yaml"
test -s "$RIME_STAGE/wanxiang-lts-zh-hans.gram"
for yaml in default.custom.yaml rime_ice.custom.yaml \
    double_pinyin_flypy.custom.yaml double_pinyin.custom.yaml \
    double_pinyin_mspy.custom.yaml double_pinyin_abc.custom.yaml; do
    test -s "$ROOT/resources/ime/rime/$yaml"
done

# ---- 2. I3: Sogou .scel binary + .txt import into user Rime dict ----------
SCEL_FILE="$TMP/aurora_tech.scel"
python3 - "$SCEL_FILE" <<'PY'
import struct, sys

out = bytearray(0x2628)
out[0:8] = bytes([0x40, 0x15, 0x00, 0x00, 0x44, 0x43, 0x53, 0x01])
name = "Aurora Tech Pack".encode("utf-16le")
out[0x130:0x130 + len(name)] = name
out[0x1540:0x1544] = bytes([0x9D, 0x01, 0x00, 0x00])
pos = 0x1544
syllables = ["ji", "guang", "zhuo", "mian"]
for idx, syl in enumerate(syllables):
    enc = syl.encode("utf-16le")
    out[pos:pos + 4] = struct.pack("<HH", idx, len(enc))
    pos += 4
    out[pos:pos + len(enc)] = enc
    pos += len(enc)

word_bytes = "极光桌面".encode("utf-16le")
out += struct.pack("<HH", 1, len(syllables) * 2)
for idx in range(len(syllables)):
    out += struct.pack("<H", idx)
out += struct.pack("<H", len(word_bytes)) + word_bytes
out += struct.pack("<HH", 10, 888) + bytes(8)

with open(sys.argv[1], "wb") as f:
    f.write(out)
PY

IMPORT_JSON="$("$BIN/aurora-ime-panel" --import-dict "$SCEL_FILE")"
python3 - "$IMPORT_JSON" <<'PY'
import json, sys, os
r = json.loads(sys.argv[1])
assert r["format"] == "scel", r
assert r["meta"]["name"] == "Aurora Tech Pack", r
assert r["entries_parsed"] == 1 and r["entries_written"] == 1, r
assert os.path.isfile(r["rime_dict_path"]), r
content = open(r["rime_dict_path"], encoding="utf-8").read()
assert "极光桌面\tji guang zhuo mian\t888" in content, content
PY

# ---- 3. I3: Optional Privacy Cloud Pinyin (default OFF + consent + audit) -
CLOUD_DEFAULT="$("$BIN/aurora-ime-panel" --cloud-status)"
echo "$CLOUD_DEFAULT" | grep -q '"enabled": false'

if "$BIN/aurora-ime-panel" --cloud-enable >/dev/null 2>&1; then
    echo "Round 6 test failed: Cloud Pinyin enabled without --confirm" >&2
    exit 1
fi

CLOUD_ON="$("$BIN/aurora-ime-panel" --cloud-enable --confirm --cloud-provider google)"
echo "$CLOUD_ON" | grep -q '"enabled": true'
test -s "$XDG_RUNTIME_DIR/aurora-ime-status.json"
grep -q '"net_active":true' "$XDG_RUNTIME_DIR/aurora-ime-status.json"
grep -q 'org.aurora.ime.cloudpinyin' "$XDG_STATE_HOME/aurora/audit/apps.log"

CLOUD_OFF="$("$BIN/aurora-ime-panel" --cloud-disable)"
echo "$CLOUD_OFF" | grep -q '"enabled": false'
grep -q '"net_active":false' "$XDG_RUNTIME_DIR/aurora-ime-status.json"

# ---- 4. I1: Candidate panel (context menu, cloud tag, capsule) ------------
FIXTURE="$TMP/round6-fixture.json"
cat >"$FIXTURE" <<'EOF'
{
  "preedit": "ji'guang'zhuo'mian",
  "preedit_cursor": 17,
  "preedit_segments": ["ji", "guang", "zhuo", "mian"],
  "active_segment": 0,
  "aux_up": "",
  "candidates": [
    {"label": "1.", "text": "极光桌面", "cloud": true},
    {"label": "2.", "text": "极光"},
    {"label": "3.", "text": "激光桌面"}
  ],
  "selected": 0,
  "hovered": 1,
  "layout": "horizontal",
  "has_prev": false,
  "has_next": true,
  "engine_label": "Rime",
  "engine_network_allowed": true,
  "safe_mode": false,
  "context_menu_index": 1,
  "cloud_badge_label": "NET"
}
EOF

printf '{"dark":true,"accent":0,"reduce_motion":false,"reduce_transparency":false,"text_size":100}\n' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"
"$BIN/aurora-ime-panel" \
    --fixture "$FIXTURE" \
    --scale-120 120 \
    --cursor-rect "400,260,2,20" \
    --output-bounds "88,32,1352,868" \
    --render-png "$OUT_DIR/panel-context-dark.png" >/dev/null
test -s "$OUT_DIR/panel-context-dark.png"

"$BIN/aurora-ime-panel" \
    --scale-120 120 \
    --capsule-png "$OUT_DIR/capsule-dark.png" >/dev/null
test -s "$OUT_DIR/capsule-dark.png"

# ---- 5. I1: Compositor `ime.cursor` read-only control query ---------------
SOCKET="wayland-ime-r6-$$"
RUST_LOG="aurora_comp=info,smithay=error" \
    "$BIN/aurora-comp" \
    --backend headless \
    --no-xwayland \
    --size 1440x900 \
    --socket "$SOCKET" \
    --refresh 30 \
    --exit-after-frames 180 \
    >"$TMP/comp.log" 2>&1 &
COMP_PID=$!

for _ in $(seq 1 50); do
    [[ -S "$XDG_RUNTIME_DIR/aurora-control.sock" ]] && break
    sleep 0.05
done
test -S "$XDG_RUNTIME_DIR/aurora-control.sock"

python3 - "$XDG_RUNTIME_DIR/aurora-control.sock" <<'PY'
import json, socket, sys

s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect(sys.argv[1])
s.sendall(b'{"kind":"hello","min_version":2,"max_version":2}\n{"kind":"ime.cursor"}\n')
f = s.makefile("r", encoding="utf-8")
hello = json.loads(f.readline())
assert hello["ok"], hello
resp = json.loads(f.readline())
assert resp["ok"], resp
data = json.loads(resp["data"])
assert data["output"]["width"] > 0 and data["output"]["height"] > 0, data
assert data["scale_120"] >= 60, data
assert data["sensitive"] is False, data
s.close()
PY

kill "$COMP_PID" 2>/dev/null || true
wait "$COMP_PID" 2>/dev/null || true
COMP_PID=""

# ---- 6. I4: Panel layout + rasterization latency benchmark ----------------
BENCH_JSON="$("$BIN/aurora-ime-panel" --benchmark-latency 40 --scale-120 120)"
echo "IME panel latency: $BENCH_JSON"
python3 - "$BENCH_JSON" <<'PY'
import json, sys
b = json.loads(sys.argv[1])
assert b["iterations"] == 40, b
# Software Skia panel pipeline must stay strictly within one 60 Hz refresh (16.7 ms).
assert b["p99_ms"] <= 16.7, f"IME panel p99 latency {b['p99_ms']} ms exceeded 16.7 ms budget"
PY

echo "Round 6 IME (UF22) end-to-end verification passed ($OUT_DIR)"
