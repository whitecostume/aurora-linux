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
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-ime -p aurora-appd -p aurora-shell

BIN="$CARGO_TARGET_DIR/debug"
OUT_DIR="${1:-out/ime-round6}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-ime-round6.XXXXXX)"
COMP_PID=""
SHELL_PID=""
PANEL_PID=""
CLIENT_PID=""
cleanup() {
    for pid in "$CLIENT_PID" "$PANEL_PID" "$SHELL_PID" "$COMP_PID"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
            wait "$pid" 2>/dev/null || true
        fi
    done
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
assert data["active"] is False, data
s.close()
PY

kill "$COMP_PID" 2>/dev/null || true
wait "$COMP_PID" 2>/dev/null || true
COMP_PID=""

# ---- 5b. Live Ribbon `.ime-ribbon-pill` + IME dropdown menu (`aurora-ime-menu`)
printf '{"language":"zh-CN","dark":true,"accent":2,"reduce_motion":true,"reduce_transparency":false,"text_size":100}\n' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"
printf '{"lang_label":"中","chinese_active":true,"current_im":"rime","punct_chinese":true,"traditional":false,"net_active":true}\n' \
    >"$XDG_RUNTIME_DIR/aurora-ime-status.json"
chmod 600 "$XDG_RUNTIME_DIR/aurora-ime-status.json"

SOCKET_MENU="wayland-ime-probe-$$"
RUST_LOG="aurora_comp=info,smithay=error" \
    "$BIN/aurora-comp" \
    --backend headless \
    --no-xwayland \
    --size 1440x900 \
    --socket "$SOCKET_MENU" \
    --refresh 30 \
    --exit-after-frames 180 \
    >"$TMP/comp-probe.log" 2>&1 &
COMP_PID=$!

for _ in $(seq 1 50); do
    [[ -S "$XDG_RUNTIME_DIR/$SOCKET_MENU" ]] && break
    sleep 0.05
done
test -S "$XDG_RUNTIME_DIR/$SOCKET_MENU"

WAYLAND_DISPLAY="$SOCKET_MENU" AURORA_LAYOUT_DUMP=1 AURORA_PERF_OSD=0 \
    AURORA_ASSET_DIR="$ROOT/resources/assets" \
    "$BIN/aurora-shell" >"$TMP/shell-probe.log" 2>&1 &
SHELL_PID=$!

for _ in $(seq 1 80); do
    grep -q "layout name=ribbon.ime " "$TMP/shell-probe.log" 2>/dev/null && break
    sleep 0.05
done
grep -q "layout name=ribbon.ime " "$TMP/shell-probe.log"

read -r IME_CX IME_CY < <(python3 - "$TMP/shell-probe.log" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="ignore").read()
def rect(name):
    m = list(re.finditer(r"layout name=" + re.escape(name) + r" x=(\d+) y=(\d+) w=(\d+) h=(\d+)", text))
    assert m, f"missing {name}"
    return tuple(map(int, m[-1].groups()))
cx, cy, cw, ch = rect("ribbon.clock")
ix, iy, iw, ih = rect("ribbon.ime")
assert iy == 5 and ih == 22, (ix, iy, iw, ih)
assert ix + iw + 6 == cx, f"ime pill right edge ({ix+iw}) should sit 6px left of clock ({cx})"
print(ix + iw // 2, iy + ih // 2)
PY
)

kill "$SHELL_PID" "$COMP_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
wait "$COMP_PID" 2>/dev/null || true
SHELL_PID=""
COMP_PID=""

# Click `ribbon.ime` to open `aurora-ime-menu`, capture screenshot, and verify menu layout.
SOCKET_CLICK="wayland-ime-click-$$"
RUST_LOG="aurora_comp=info,smithay=error" \
    "$BIN/aurora-comp" \
    --backend headless \
    --no-xwayland \
    --size 1440x900 \
    --socket "$SOCKET_CLICK" \
    --refresh 30 \
    --test-click-frame 60 \
    --test-click "${IME_CX},${IME_CY}" \
    --screenshot "$OUT_DIR/ribbon-ime-menu-dark.png" \
    --screenshot-frame 110 \
    --exit-after-frames 130 \
    >"$TMP/comp-menu.log" 2>&1 &
COMP_PID=$!

for _ in $(seq 1 50); do
    [[ -S "$XDG_RUNTIME_DIR/$SOCKET_CLICK" ]] && break
    sleep 0.05
done
WAYLAND_DISPLAY="$SOCKET_CLICK" AURORA_LAYOUT_DUMP=1 AURORA_PERF_OSD=0 \
    AURORA_ASSET_DIR="$ROOT/resources/assets" \
    "$BIN/aurora-shell" >"$TMP/shell-menu.log" 2>&1 &
SHELL_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

test -s "$OUT_DIR/ribbon-ime-menu-dark.png"
read -r ROW0_CX ROW0_CY < <(python3 - "$TMP/shell-menu.log" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="ignore").read()
def rect(name):
    m = list(re.finditer(r"layout name=" + re.escape(name) + r" x=(\d+) y=(\d+) w=(\d+) h=(\d+)", text))
    assert m, f"missing {name}"
    return tuple(map(int, m[-1].groups()))
mx, my, mw, mh = rect("ime.menu")
assert my == 36 and mw >= 196 and mh >= 120, (mx, my, mw, mh)
r0x, r0y, r0w, r0h = rect("ime.menu.row.0")
print(r0x + r0w // 2, r0y + r0h // 2)
PY
)

# Click `ribbon.ime` then row 0 (`keyboard-us`) and verify status flips to English.
SOCKET_SELECT="wayland-ime-select-$$"
RUST_LOG="aurora_comp=info,smithay=error" \
    "$BIN/aurora-comp" \
    --backend headless \
    --no-xwayland \
    --size 1440x900 \
    --socket "$SOCKET_SELECT" \
    --refresh 30 \
    --test-click-frame 60 \
    --test-click "${IME_CX},${IME_CY}" \
    --test-click "${ROW0_CX},${ROW0_CY}" \
    --exit-after-frames 140 \
    >"$TMP/comp-select.log" 2>&1 &
COMP_PID=$!

for _ in $(seq 1 50); do
    [[ -S "$XDG_RUNTIME_DIR/$SOCKET_SELECT" ]] && break
    sleep 0.05
done
WAYLAND_DISPLAY="$SOCKET_SELECT" AURORA_LAYOUT_DUMP=1 AURORA_PERF_OSD=0 \
    AURORA_ASSET_DIR="$ROOT/resources/assets" \
    "$BIN/aurora-shell" >"$TMP/shell-select.log" 2>&1 &
SHELL_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

grep -q "ime menu: selected keyboard-us" "$TMP/shell-select.log"
grep -q '"chinese_active":false' "$XDG_RUNTIME_DIR/aurora-ime-status.json"

# Re-open `aurora-ime-menu` while English (`keyboard-us`) is active and verify
# Chinese-only punctuation/script toggles are omitted.
SOCKET_EN_MENU="wayland-ime-en-menu-$$"
RUST_LOG="aurora_comp=info,smithay=error" \
    "$BIN/aurora-comp" \
    --backend headless \
    --no-xwayland \
    --size 1440x900 \
    --socket "$SOCKET_EN_MENU" \
    --refresh 30 \
    --test-click-frame 60 \
    --test-click "${IME_CX},${IME_CY}" \
    --screenshot "$OUT_DIR/ribbon-ime-menu-en-dark.png" \
    --screenshot-frame 110 \
    --exit-after-frames 130 \
    >"$TMP/comp-en-menu.log" 2>&1 &
COMP_PID=$!

for _ in $(seq 1 50); do
    [[ -S "$XDG_RUNTIME_DIR/$SOCKET_EN_MENU" ]] && break
    sleep 0.05
done
WAYLAND_DISPLAY="$SOCKET_EN_MENU" AURORA_LAYOUT_DUMP=1 AURORA_PERF_OSD=0 \
    AURORA_ASSET_DIR="$ROOT/resources/assets" \
    "$BIN/aurora-shell" >"$TMP/shell-en-menu.log" 2>&1 &
SHELL_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$SHELL_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
SHELL_PID=""

test -s "$OUT_DIR/ribbon-ime-menu-en-dark.png"
python3 - "$TMP/shell-menu.log" "$TMP/shell-en-menu.log" <<'PY'
import re, sys

def parse(path):
    text = open(path, encoding="utf-8", errors="ignore").read()
    menu = list(re.finditer(r"layout name=ime\.menu x=(\d+) y=(\d+) w=(\d+) h=(\d+)", text))
    assert menu, f"missing ime.menu in {path}"
    rows = sorted({int(m.group(1)) for m in re.finditer(r"layout name=ime\.menu\.row\.(\d+) ", text)})
    seps = sorted({int(m.group(1)) for m in re.finditer(r"layout name=ime\.menu\.sep\.(\d+) ", text)})
    return tuple(map(int, menu[-1].groups())), rows, seps

zh_menu, zh_rows, zh_seps = parse(sys.argv[1])
en_menu, en_rows, en_seps = parse(sys.argv[2])
assert len(en_rows) == len(zh_rows) - 2, (zh_rows, en_rows)
assert len(en_seps) == 1 and len(zh_seps) == 2, (zh_seps, en_seps)
assert en_menu[3] < zh_menu[3], (zh_menu, en_menu)
PY

# ---- 5c. Live focus-gated floating capsule (`aurora-ime-capsule`) ---------
# Verify the capsule stays hidden when no text input is focused, and appears
# at the bottom-right corner as soon as a text-input-v3 field gains focus.
SOCKET_CAP="wayland-ime-cap-$$"
RUST_LOG="aurora_comp=info,smithay=error" \
    "$BIN/aurora-comp" \
    --backend headless \
    --no-xwayland \
    --size 1440x900 \
    --socket "$SOCKET_CAP" \
    --refresh 30 \
    --test-click-frame 90 \
    --test-click "300,200" \
    --screenshot "$OUT_DIR/live-capsule-dark.png" \
    --screenshot-frame 150 \
    --exit-after-frames 180 \
    >"$TMP/comp-cap.log" 2>&1 &
COMP_PID=$!

for _ in $(seq 1 50); do
    [[ -S "$XDG_RUNTIME_DIR/$SOCKET_CAP" ]] && break
    sleep 0.05
done
test -S "$XDG_RUNTIME_DIR/$SOCKET_CAP"

# Start a private D-Bus for aurora-ime-panel and launch the live daemon.
IME_BUS_CFG="$TMP/ime-bus.conf"
cat >"$IME_BUS_CFG" <<EOF
<busconfig>
  <listen>unix:path=$XDG_RUNTIME_DIR/aurora-ime.bus</listen>
  <type>session</type><auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
  </policy>
</busconfig>
EOF
dbus-daemon --nofork --config-file="$IME_BUS_CFG" >"$TMP/ime-bus.log" 2>&1 &
BUS_PID=$!
for _ in $(seq 1 40); do
    [[ -S "$XDG_RUNTIME_DIR/aurora-ime.bus" ]] && break
    sleep 0.05
done

WAYLAND_DISPLAY="$SOCKET_CAP" "$BIN/aurora-ime" --log "$TMP/ime-stub.log" >"$TMP/ime-stub.err" 2>&1 &
IME_STUB_PID=$!

WAYLAND_DISPLAY="$SOCKET_CAP" "$BIN/aurora-ime-panel" >"$TMP/panel-cap.log" 2>&1 &
PANEL_PID=$!
sleep 0.35

# Before any text input is focused, the floating capsule must NOT be mapped.
if grep -q "input method capsule shown" "$TMP/comp-cap.log"; then
    echo "Round 6 test failed: floating capsule mapped before any text input focused" >&2
    cat "$TMP/comp-cap.log" >&2
    exit 1
fi

# Launch aurora-text-input; the scheduled click at frame 90 focuses it.
WAYLAND_DISPLAY="$SOCKET_CAP" "$BIN/aurora-text-input" --out "$TMP/ti.txt" >"$TMP/ti.log" 2>&1 &
CLIENT_PID=$!

wait "$COMP_PID" || true
COMP_PID=""
kill "$CLIENT_PID" "$PANEL_PID" "$IME_STUB_PID" "$BUS_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true
wait "$PANEL_PID" 2>/dev/null || true
wait "$IME_STUB_PID" 2>/dev/null || true
wait "$BUS_PID" 2>/dev/null || true
CLIENT_PID=""
PANEL_PID=""

grep -q "input method capsule shown" "$TMP/comp-cap.log" || {
    echo "Round 6 test failed: aurora-ime-capsule was not mapped after focusing text input" >&2
    cat "$TMP/comp-cap.log" >&2
    cat "$TMP/panel-cap.log" >&2
    exit 1
}
test -s "$OUT_DIR/live-capsule-dark.png"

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
