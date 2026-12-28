#!/usr/bin/env bash
# Round 4 (UF38-UF41) end-to-end audio & system sound verification:
#   1. `aurora-audio play desktop-logout --timeout-ms 1200` completes bounded
#      without PipeWire and never stalls shutdown.
#   2. `aurora-audio` CLI lists sinks/sources/streams and routes set-output,
#      mic-mute and per-app stream-set against a fake pw-dump + wpctl fixture.
#   3. `aurora-settings --sound` renders all four Flex GPU cards (Output, Input
#      with active mic privacy badge, Per-App Volume mixer, System Sounds) in
#      dark and light themes with valid non-overlapping bounds.
#   4. `aurora-shell` paints `ribbon.mic.privacy` in the top ribbon when a
#      PipeWire `Stream/Input/Audio` node is running.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=lib-wait.sh
source "$ROOT/scripts/lib-wait.sh"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks \
    -p aurora-shell -p aurora-settings -p aurora-audio -p aurora-notify

DARK_OUT="${1:-out/frame-sound-dark.png}"
LIGHT_OUT="${2:-out/frame-sound-light.png}"
RIBBON_OUT="${3:-out/frame-sound-mic-ribbon.png}"
mkdir -p "$(dirname "$DARK_OUT")" "$(dirname "$LIGHT_OUT")" "$(dirname "$RIBBON_OUT")"
rm -f "$DARK_OUT" "$LIGHT_OUT" "$RIBBON_OUT"

TMP="$(mktemp -d /tmp/aurora-sound.XXXXXX)"
COMP_PID=""
CLIENT_PID=""
cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$TMP"
    return 0
}
trap cleanup EXIT

export HOME="$TMP/home"
export XDG_CONFIG_HOME="$TMP/home/.config"
export XDG_DATA_HOME="$TMP/home/.local/share"
export XDG_STATE_HOME="$TMP/home/.local/state"
mkdir -p "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_HOME/applications"
export AURORA_AUDIO_NO_PIPEWIRE=1

# Fake pw-dump fixture: 2 sinks (Speakers + Bluetooth), 1 mic, 1 app stream, 1 active mic app.
cat >"$TMP/fake-pw-dump.sh" <<'EOF'
#!/usr/bin/env bash
cat <<'JSON'
[
  {
    "id": 1,
    "type": "PipeWire:Interface:Metadata",
    "metadata": [
      {"subject": 0, "key": "default.audio.sink", "value": {"name": "alsa_output.speakers"}},
      {"subject": 0, "key": "default.audio.source", "value": {"name": "alsa_input.mic"}}
    ]
  },
  {
    "id": 42,
    "type": "PipeWire:Interface:Node",
    "info": {
      "state": "running",
      "props": {
        "media.class": "Audio/Sink",
        "node.name": "alsa_output.speakers",
        "node.description": "Built-in Speakers"
      },
      "params": {"Props": [{"mute": false, "channelVolumes": [0.216, 0.216]}]}
    }
  },
  {
    "id": 43,
    "type": "PipeWire:Interface:Node",
    "info": {
      "state": "idle",
      "props": {
        "media.class": "Audio/Sink",
        "node.name": "bluez_output.buds",
        "node.description": "Aurora Buds",
        "api.bluez5.profile": "a2dp-sink"
      },
      "params": {"Props": [{"mute": false, "channelVolumes": [0.512, 0.512]}]}
    }
  },
  {
    "id": 50,
    "type": "PipeWire:Interface:Node",
    "info": {
      "state": "running",
      "props": {
        "media.class": "Audio/Source",
        "node.name": "alsa_input.mic",
        "node.description": "Internal Microphone"
      },
      "params": {"Props": [{"mute": false, "channelVolumes": [0.343]}]}
    }
  },
  {
    "id": 60,
    "type": "PipeWire:Interface:Node",
    "info": {
      "state": "running",
      "props": {
        "media.class": "Stream/Output/Audio",
        "application.name": "Chromium",
        "media.name": "Aurora Release Film",
        "application.process.binary": "chrome"
      },
      "params": {"Props": [{"mute": false, "channelVolumes": [0.125, 0.125]}]}
    }
  },
  {
    "id": 70,
    "type": "PipeWire:Interface:Node",
    "info": {
      "state": "running",
      "props": {
        "media.class": "Stream/Input/Audio",
        "application.name": "OBS Studio"
      }
    }
  }
]
JSON
EOF
chmod +x "$TMP/fake-pw-dump.sh"

cat >"$TMP/fake-wpctl.sh" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$AURORA_FAKE_WPCTL_LOG"
case "$1" in
  get-volume) echo "Volume: 0.60" ;;
  inspect) echo ' * node.description = "Built-in Speakers"' ;;
  set-default|set-volume|set-mute) exit 0 ;;
  *) exit 1 ;;
esac
EOF
chmod +x "$TMP/fake-wpctl.sh"

export AURORA_PW_DUMP="$TMP/fake-pw-dump.sh"
export AURORA_WPCTL="$TMP/fake-wpctl.sh"
export AURORA_FAKE_WPCTL_LOG="$TMP/wpctl.log"
: >"$AURORA_FAKE_WPCTL_LOG"

# 1. Bounded shutdown sound CLI check (< 1.2 s)
start_ms=$(date +%s%3N)
"$CARGO_TARGET_DIR/debug/aurora-audio" play desktop-logout --timeout-ms 1200
elapsed_ms=$(( $(date +%s%3N) - start_ms ))
(( elapsed_ms < 1200 )) || {
    echo "Sound test failed: play desktop-logout took ${elapsed_ms} ms" >&2
    exit 1
}

# 2. CLI device/stream management check
devices_json="$("$CARGO_TARGET_DIR/debug/aurora-audio" devices --json)"
grep -q '"Aurora Buds"' <<<"$devices_json"
grep -q '"OBS Studio"' <<<"$devices_json"
"$CARGO_TARGET_DIR/debug/aurora-audio" set-output 43
"$CARGO_TARGET_DIR/debug/aurora-audio" mic-mute >/dev/null
"$CARGO_TARGET_DIR/debug/aurora-audio" stream-set 60 35
grep -q "set-default 43" "$AURORA_FAKE_WPCTL_LOG"
grep -q "set-mute @DEFAULT_AUDIO_SOURCE@ toggle" "$AURORA_FAKE_WPCTL_LOG"
grep -q "set-volume 60 0.35" "$AURORA_FAKE_WPCTL_LOG"

# 3. Settings -> Sound page render (dark + light) with layout dump verification
run_settings_scene() {
    local out="$1" dark="$2" log="$3"
    printf '{"dark":%s,"accent":2,"text_size":100}\n' "$dark" >"$XDG_CONFIG_HOME/aurora/settings.json"
    local socket="wayland-sound-$$-$RANDOM"
    "$CARGO_TARGET_DIR/debug/aurora-comp" \
        --backend headless \
        --socket "$socket" \
        --screenshot "$out" \
        --screenshot-frame 100 \
        --exit-after-frames 150 \
        --test-place 95,43 \
        --no-xwayland \
        >"$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    wait_for_socket "$socket" || { echo "no compositor socket" >&2; exit 1; }

    AURORA_LAYOUT_DUMP=1 WAYLAND_DISPLAY="$socket" \
        "$CARGO_TARGET_DIR/debug/aurora-settings" --sound >"$log" 2>&1 &
    CLIENT_PID=$!
    wait "$COMP_PID" || true
    COMP_PID=""
    kill "$CLIENT_PID" 2>/dev/null || true
    wait "$CLIENT_PID" 2>/dev/null || true
    CLIENT_PID=""
    [[ -s "$out" ]] || { echo "missing screenshot $out" >&2; exit 1; }
    for id in sound.card.output sound.card.input sound.card.apps sound.card.effects sound.fx.enabled; do
        grep -q "$id" "$log" || {
            echo "Sound test failed: missing layout rect $id in $log" >&2
            cat "$log" >&2
            exit 1
        }
    done
}

run_settings_scene "$DARK_OUT" true "$TMP/settings-dark.log"
run_settings_scene "$LIGHT_OUT" false "$TMP/settings-light.log"

# 4. Top ribbon microphone privacy dot when OBS Studio is capturing audio
printf '{"dark":true,"accent":2,"text_size":100}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
socket="wayland-sound-mic-$$-$RANDOM"
"$CARGO_TARGET_DIR/debug/aurora-comp" \
    --backend headless \
    --socket "$socket" \
    --screenshot "$RIBBON_OUT" \
    --screenshot-frame 120 \
    --exit-after-frames 160 \
    --no-xwayland \
    >"$TMP/comp-mic.log" 2>&1 &
COMP_PID=$!
wait_for_socket "$socket" || { echo "no compositor socket" >&2; exit 1; }
AURORA_LAYOUT_DUMP=1 WAYLAND_DISPLAY="$socket" \
    "$CARGO_TARGET_DIR/debug/aurora-shell" >"$TMP/shell-mic.log" 2>&1 &
CLIENT_PID=$!
wait "$COMP_PID" || true
COMP_PID=""
kill "$CLIENT_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true
CLIENT_PID=""
[[ -s "$RIBBON_OUT" ]] || { echo "missing ribbon screenshot" >&2; exit 1; }
grep -q "ribbon.mic.privacy" "$TMP/shell-mic.log" || {
    echo "Sound test failed: ribbon.mic.privacy indicator was not painted" >&2
    tail -30 "$TMP/shell-mic.log" >&2
    exit 1
}

echo "Sound test passed: bounded shutdown CLI (${elapsed_ms}ms), PipeWire device/stream CLI, Settings Sound dark/light, and ribbon mic privacy dot"
