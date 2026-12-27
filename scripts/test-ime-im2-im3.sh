#!/usr/bin/env bash
# IM2 + IM3 end-to-end verification:
#   * IM2: third-party IME engine registry, audited network opt-in/revoke,
#          version rollback, offline dictionary / Rime schema validation,
#          and login safe mode;
#   * IM3: native aurora-scene candidate panel (horizontal & vertical, dark &
#          light, fractional scales, NET badge, and output-edge cursor clamping).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-appd -p aurora-ime

BIN="$CARGO_TARGET_DIR/debug"
OUT_DIR="${1:-out/ime-im2-im3}"
mkdir -p "$OUT_DIR"

TMP="$(mktemp -d /tmp/aurora-ime-im2-im3.XXXXXX)"
cleanup() {
    rm -rf "$TMP"
}
trap cleanup EXIT

export HOME="$TMP/home"
export XDG_CONFIG_HOME="$TMP/config"
export XDG_DATA_HOME="$TMP/data"
export XDG_STATE_HOME="$TMP/state"
export XDG_RUNTIME_DIR="$TMP/run"
mkdir -p "$HOME" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"

# ---- 1. IM2 third-party engine lifecycle & data validation ----------------
"$BIN/aurora-appd" ime-engine register rime --name "Rime" --version "1.0.0" --binary /bin/true
"$BIN/aurora-appd" ime-engine register rime --name "Rime" --version "2.0.0" --binary /bin/false

STATUS="$("$BIN/aurora-appd" ime-engine status)"
echo "$STATUS" | grep -q '"network_allowed": false'
echo "$STATUS" | grep -q '"version": "2.0.0"'
echo "$STATUS" | grep -q '"previous_version": "1.0.0"'

"$BIN/aurora-appd" ime-engine network rime on
"$BIN/aurora-appd" ime-engine status | grep -q '"network_allowed": true'
"$BIN/aurora-appd" ime-engine network rime off
"$BIN/aurora-appd" ime-engine status | grep -q '"network_allowed": false'

"$BIN/aurora-appd" ime-engine rollback rime | grep -q '2.0.0 -> 1.0.0'
"$BIN/aurora-appd" ime-engine status | grep -q '"version": "1.0.0"'

GOOD_DATA="$TMP/rime-good"
mkdir -p "$GOOD_DATA"
printf 'schema:\n  schema_id: luna_pinyin\n' >"$GOOD_DATA/luna_pinyin.schema.yaml"
printf 'name: luna_pinyin\n...\n你好\tni hao\n' >"$GOOD_DATA/luna_pinyin.dict.yaml"
printf 'function filter(input) return input end\n' >"$GOOD_DATA/helper.lua"
REPORT="$("$BIN/aurora-appd" ime-engine validate-data "$GOOD_DATA")"
echo "$REPORT" | grep -q '"dictionaries": 1'
echo "$REPORT" | grep -q '"schemas": 1'
echo "$REPORT" | grep -q '"sandbox_scripts": 1'

BAD_DATA="$TMP/rime-bad"
mkdir -p "$BAD_DATA"
printf '\x7fELF\x02\x01\x01\x00' >"$BAD_DATA/evil.dict"
if "$BIN/aurora-appd" ime-engine validate-data "$BAD_DATA" >/dev/null 2>&1; then
    echo "IM2 test failed: ELF binary disguised as .dict was accepted" >&2
    exit 1
fi

"$BIN/aurora-appd" ime-engine safe-mode on
if "$BIN/aurora-appd" ime-engine run rime >/dev/null 2>&1; then
    echo "IM2 test failed: safe mode allowed third-party engine launch" >&2
    exit 1
fi
"$BIN/aurora-appd" ime-engine safe-mode off

# ---- 2. IM3 scene-tree candidate panel rendering & output clamping --------
FIXTURE="$TMP/fixture.json"
cat >"$FIXTURE" <<'EOF'
{
  "preedit": "jiguang",
  "preedit_cursor": 7,
  "aux_up": "",
  "candidates": [
    {"label": "1.", "text": "极光"},
    {"label": "2.", "text": "激光"},
    {"label": "3.", "text": "集光"},
    {"label": "4.", "text": "极广"}
  ],
  "selected": 0,
  "hovered": 1,
  "layout": "horizontal",
  "has_prev": false,
  "has_next": true,
  "engine_label": "Rime",
  "engine_network_allowed": true,
  "safe_mode": false
}
EOF

printf '{"dark":true,"accent":2,"reduce_motion":false,"reduce_transparency":false,"text_size":100}\n' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"
HORIZ_META="$("$BIN/aurora-ime-panel" \
    --fixture "$FIXTURE" \
    --layout horizontal \
    --scale-120 150 \
    --cursor-rect "1390,860,2,20" \
    --output-bounds "88,32,1352,868" \
    --render-png "$OUT_DIR/panel-horizontal-dark-125x.png")"
test -s "$OUT_DIR/panel-horizontal-dark-125x.png"

python3 - "$HORIZ_META" <<'PY'
import json, sys
meta = json.loads(sys.argv[1])
assert meta["width"] >= 200, meta
assert 36 <= meta["height"] <= 52, meta
assert meta["phys_width"] > meta["width"], meta
p = meta["placement"]
assert p is not None, meta
# Output is [88..1440] x [32..900]; cursor at (1390, 860) must clamp right and flip above.
assert p["x"] + meta["width"] <= 1440 - 8, (p, meta)
assert p["y"] < 860 and p["y"] >= 32 + 8, (p, meta)
PY

printf '{"dark":false,"accent":0,"reduce_motion":true,"reduce_transparency":true,"text_size":125}\n' \
    >"$XDG_CONFIG_HOME/aurora/settings.json"
VERT_META="$("$BIN/aurora-ime-panel" \
    --fixture "$FIXTURE" \
    --layout vertical \
    --scale-120 240 \
    --cursor-rect "12,120,2,20" \
    --output-bounds "88,32,1352,868" \
    --render-png "$OUT_DIR/panel-vertical-light-2x.png")"
test -s "$OUT_DIR/panel-vertical-light-2x.png"

python3 - "$VERT_META" <<'PY'
import json, sys
meta = json.loads(sys.argv[1])
assert meta["height"] > 120, meta
assert meta["placement"]["x"] == 88 + 8, meta
PY

echo "IM2 + IM3 test passed: sandboxed engine registry/rollback/validation + scene-tree candidate panel ($OUT_DIR)"
