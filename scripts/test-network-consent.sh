#!/usr/bin/env bash
# Exercise the Wayland consent surface and, with slirp4netns 1.3+, the actual
# offline-to-online transition against a local HTTP server.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp --features aurora-comp/test-hooks -p aurora-appd -p aurora-picker
BIN="$CARGO_TARGET_DIR/debug"
TMP="$(mktemp -d /tmp/aurora-network-consent.XXXXXX)"
OUT="${AURORA_NETWORK_TEST_OUTPUT:-$ROOT/out/network-consent}"
mkdir -p "$OUT" "$TMP/config/aurora" "$TMP/runtime" "$TMP/data/aurora" "$TMP/state"
chmod 700 "$TMP/runtime"
ln -s "$ROOT/resources/assets/wallpapers" "$TMP/data/aurora/backgrounds"
export AURORA_ASSET_DIR="$ROOT/resources/assets" AURORA_SESSION_FILE="$TMP/session.json"
export XDG_CONFIG_HOME="$TMP/config" XDG_DATA_HOME="$TMP/data" XDG_STATE_HOME="$TMP/state"
export XDG_RUNTIME_DIR="$TMP/runtime" WAYLAND_DISPLAY="wayland-consent"
COMP_PID= SERVER_PID= APP_PID=
cleanup() {
    for pid in "$APP_PID" "$COMP_PID" "$SERVER_PID"; do
        [[ -z "$pid" ]] || kill "$pid" 2>/dev/null || true
    done
    rm -rf "$TMP"
}
trap cleanup EXIT

scene() {
    local name="$1" dark="$2" accent="$3" motion="$4" transparency="$5"
    local status=0 expected="${6:-1}"
    local mode=--confirm-network
    if [[ "$name" == camera-* ]]; then mode=--confirm-camera; fi
    if [[ "$name" == screenshot-* ]]; then mode=--confirm-screenshot; fi
    local -a options=(--screenshot-frame 80 --screenshot "$OUT/$name.png")
    if (( $# == 7 )); then
        if [[ "$7" == *TAB* ]]; then
            options=(--test-installer-keys "$7")
        else
            options=(--test-click-frame 70 --test-click "$7")
        fi
    fi
    printf '{"dark":%s,"accent":%s,"reduce_motion":%s,"reduce_transparency":%s,"language":"zh-CN"}\n' \
        "$dark" "$accent" "$motion" "$transparency" > "$XDG_CONFIG_HOME/aurora/settings.json"
    rm -f "$AURORA_SESSION_FILE"
    "$BIN/aurora-comp" --backend headless --no-xwayland --size 1440x900 \
        --socket "$WAYLAND_DISPLAY" --exit-after-frames 105 \
        "${options[@]}" > "$TMP/comp.log" 2>&1 &
    COMP_PID=$!
    for _ in {1..80}; do
        [[ ! -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]] || break
        sleep .03
    done
    timeout 5 "$BIN/aurora-picker" "$mode" --app 'Firefox (org.mozilla.firefox)' \
        > "$TMP/picker.log" 2>&1 || status=$?
    wait "$COMP_PID"
    COMP_PID=
    if [[ "$status" != "$expected" ]] || { (( $# != 7 )) && [[ ! -s "$OUT/$name.png" ]]; }; then
        tail -10 "$TMP/comp.log" >&2
        cat "$TMP/picker.log" >&2
        echo "$name: picker returned $status, expected $expected" >&2
        exit 1
    fi
}

scene deny true 2 true false 11 264,289
scene once true 2 true false 0 369,289
scene always true 2 true false 10 473,289
scene dark true 2 false false
scene light false 2 false false
scene blue true 0 false false
scene violet true 1 false false
scene amber true 3 false false
scene reduced true 2 true true
scene camera-deny true 2 true false 11 369,289
scene camera-allow true 2 true false 0 473,289
scene camera-dark true 2 false false
scene camera-light false 2 false false
scene camera-blue true 0 false false
scene camera-violet true 1 false false
scene camera-amber true 3 false false
scene camera-reduced true 2 true true
scene screenshot-deny true 2 true false 11 264,289
scene screenshot-once true 2 true false 0 369,289
scene screenshot-always true 2 true false 10 473,289
scene screenshot-key-deny true 2 true false 11 TABRET
scene screenshot-key-once true 2 true false 0 TABTABRET
scene screenshot-key-always true 2 true false 10 TABTABTABRET
scene screenshot-dark true 2 false false
scene screenshot-light false 2 false false
scene screenshot-blue true 0 false false
scene screenshot-violet true 1 false false
scene screenshot-amber true 3 false false
scene screenshot-reduced true 2 true true

python3 - "$OUT" <<'PY'
from pathlib import Path
import re
from subprocess import check_output
import sys

directory = Path(sys.argv[1])
points = [(104, 145), (97, 145), (160, 145), (544, 145), (104, 132), (104, 324),
          (85, 145), (558, 145), (228, 279), (332, 279), (436, 279), (315, 279),
          (418, 279), (435, 279), (435, 297), (435, 309)]
sample = "%wx%h " + " ".join(f"%[pixel:p{{{x},{y}}}]" for x, y in points)
scenes = dict(dark="3ddba0", light="0e9b6c", blue="406eff",
              violet="8b5cf6", amber="f59e0b", reduced="3ddba0")
scenes.update({f"{mode}-{name}": color for name, color in scenes.copy().items()
               for mode in ("camera", "screenshot")})
for name, color in scenes.items():
    result = check_output(["convert", str(directory / f"{name}.png"),
                           "-depth", "8", "-format", sample, "info:"], text=True)
    size, *values = result.split()
    assert size == "1440x900", (name, size)
    pixels = dict(zip(points, (tuple(map(int, re.findall(r"\d+", value)[:3])) for value in values)))
    accent = tuple(bytes.fromhex(color))
    surface = pixels[104, 145]
    # Only the card occupies the standard first-window position. The body
    # starts after 34px of SSD and spans the delivered 448 by 194 pixels.
    assert all(pixels[x, 145] == surface for x in (97, 160, 544)), name
    assert pixels[104, 132] == pixels[104, 324] == surface, name
    assert all(pixels[x, 145] != surface for x in (85, 558)), name
    assert all(pixels[x, 279] != surface for x in (332, 436)), name
    assert (pixels[228, 279] == surface) == name.startswith("camera-"), name
    assert all(pixels[x, 279] == surface for x in (315, 418)), name
    assert pixels[435, 279] == pixels[435, 297] == accent, name
    assert pixels[435, 309] == surface, name
PY

if [[ ${1:-} == --scene-only ]]; then
    exit 0
fi
if ! /usr/bin/slirp4netns --help 2>&1 | grep -q tapfd; then
    echo "Network consent transport requires slirp4netns 1.3 or newer." >&2
    exit 1
fi

mkdir -p "$TMP/bin" "$TMP/share/aurora"
ln "$BIN/aurora-appd" "$TMP/bin/aurora-appd" 2>/dev/null || cp "$BIN/aurora-appd" "$TMP/bin/"
cp resources/network-resolv.conf "$TMP/share/aurora/"
export NETWORK_QA_DIR="$TMP" AURORA_APPD_NO_CGROUP=1 AURORA_NETWORK_PROMPTS=1
cat > "$TMP/bin/aurora-picker" <<'PICKER'
#!/bin/sh
printf '%s\n' "$*" >> "$NETWORK_QA_DIR/prompts"
while [ ! -s "$NETWORK_QA_DIR/choice" ]; do sleep .05; done
exit "$(cat "$NETWORK_QA_DIR/choice")"
PICKER
chmod +x "$TMP/bin/aurora-picker"

server_ip="$(ip -4 route get 1.1.1.1 | sed -n 's/.* src \([^ ]*\).*/\1/p' | head -1)"
python3 - "$server_ip" "$TMP" <<'PY' > "$TMP/http.log" 2>&1 &
import http.server
from pathlib import Path
import sys

class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"approved")

with http.server.HTTPServer((sys.argv[1], 0), Handler) as server:
    Path(sys.argv[2], "port").write_text(str(server.server_port))
    server.serve_forever()
PY
SERVER_PID=$!
for _ in {1..80}; do
    [[ ! -s "$TMP/port" ]] || break
    sleep .03
done
url="http://$server_ip:$(cat "$TMP/port")"
policy_dir="$XDG_CONFIG_HOME/aurora/policies"
appd="$TMP/bin/aurora-appd"
curl_app() {
    "$appd" run --id "$1" -- /usr/bin/curl --silent --fail --max-time 1 \
        --retry 5 --retry-all-errors --retry-delay 1 "$url/$1"
}

"$appd" run --id org.example.Idle -- /usr/bin/sleep .4
[[ ! -e "$TMP/prompts" ]]
for choice in once always deny; do
    id="org.example.$choice"
    : > "$TMP/prompts"
    rm -f "$TMP/choice"
    curl_app "$id" > "$TMP/body" &
    APP_PID=$!
    for _ in {1..80}; do
        [[ ! -s "$TMP/prompts" ]] || break
        sleep .05
    done
    grep -qx -- "--confirm-network --app $id" "$TMP/prompts"
    if grep -Fq "/$id " "$TMP/http.log"; then
        echo "$id reached the server before consent" >&2
        exit 1
    fi
    case "$choice" in
        once)
            printf '0\n' > "$TMP/choice"
            wait "$APP_PID"
            grep -qx approved "$TMP/body"
            [[ ! -e "$policy_dir/$id.json" ]]
            ;;
        always)
            printf '10\n' > "$TMP/choice"
            wait "$APP_PID"
            grep -qx approved "$TMP/body"
            grep -q '"network": true' "$policy_dir/$id.json"
            curl_app "$id" | grep -qx approved
            ;;
        deny)
            printf '11\n' > "$TMP/choice"
            if wait "$APP_PID"; then exit 1; fi
            grep -q '"network": false' "$policy_dir/$id.json"
            if "$appd" run --id "$id" -- /usr/bin/curl --silent --fail --max-time 1 "$url/$id"; then
                exit 1
            fi
            if grep -Fq "/$id " "$TMP/http.log"; then
                echo "$id reached the server after denial" >&2
                exit 1
            fi
            ;;
    esac
    APP_PID=
    [[ "$(wc -l < "$TMP/prompts")" -eq 1 ]]
done
echo "Network consent passed (1440x900 scenes, allow once, remember and deny)."
