#!/usr/bin/env bash
# Performance gate: frame time, CPU and memory of the headless compositor.
#
# The absolute numbers are llvmpipe numbers (CI/WSL); the plan's hardware
# budget is 8.3 ms p95 at 120 Hz, <1% idle CPU and <300 MB RSS. This test fails
# on a regression against the defaults below, and prints the hardware targets
# so the gap is visible instead of being mistaken for a pass.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-test-client

if ! command -v jq >/dev/null 2>&1; then
    echo "perf test needs jq (install it with scripts/setup-dev.sh)" >&2
    exit 1
fi

if [[ -n "${XDG_RUNTIME_DIR:-}" && -d "${XDG_RUNTIME_DIR}" ]]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
else
    RUNTIME_DIR="$(mktemp -d /tmp/aurora-perf-test.XXXXXX)"
    chmod 700 "$RUNTIME_DIR"
    export XDG_RUNTIME_DIR="$RUNTIME_DIR"
fi

# `--record-baseline` is a mode, not an output directory, so it is consumed
# before the positional argument is read.
RECORD_BASELINE=0
if [[ "${1:-}" == "--record-baseline" ]]; then
    RECORD_BASELINE=1
    shift
fi
OUT_DIR="${1:-out}"
mkdir -p "$OUT_DIR"
LOADED="$OUT_DIR/perf-loaded.json"
IDLE="$OUT_DIR/perf-idle.json"
HOME_DIR="$(mktemp -d /tmp/aurora-perf-home.XXXXXX)"

COMP_PID=""
SHELL_PID=""
CLIENT_PID=""
cleanup() {
    [[ -n "$CLIENT_PID" ]] && kill "$CLIENT_PID" 2>/dev/null || true
    [[ -n "$SHELL_PID" ]] && kill "$SHELL_PID" 2>/dev/null || true
    [[ -n "$COMP_PID" ]] && kill "$COMP_PID" 2>/dev/null || true
    rm -rf "$HOME_DIR"
    return 0
}
trap cleanup EXIT

COMP="$CARGO_TARGET_DIR/debug/aurora-comp"
SHELL="$CARGO_TARGET_DIR/debug/aurora-shell"
CLIENT="$CARGO_TARGET_DIR/debug/aurora-test-client"

# ---- loaded: panel (acrylic) + one window (Mica, shadow, rounded corners) --
SOCKET="wayland-perf-loaded-$$"
rm -f "$LOADED"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$COMP" --backend headless \
    --socket "$SOCKET" \
    --no-xwayland \
    --exit-after-frames 240 \
    --perf-report "$LOADED" \
    --perf-warmup-frames 60 \
    >"$OUT_DIR/perf-loaded.log" 2>&1 &
COMP_PID=$!

sleep 0.4
env -u XDG_CONFIG_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY="$SOCKET" \
    "$SHELL" >"$OUT_DIR/perf-shell.log" 2>&1 &
SHELL_PID=$!

sleep 0.2
env -u XDG_CONFIG_HOME HOME="$HOME_DIR" WAYLAND_DISPLAY="$SOCKET" \
    timeout 15s "$CLIENT" --color 3B82F6 >"$OUT_DIR/perf-client.log" 2>&1 &
CLIENT_PID=$!

if ! wait "$COMP_PID"; then
    echo "Perf test failed: the loaded compositor exited with an error" >&2
    tail -20 "$OUT_DIR/perf-loaded.log" >&2
    exit 1
fi
COMP_PID=""
kill "$SHELL_PID" "$CLIENT_PID" 2>/dev/null || true
wait "$SHELL_PID" 2>/dev/null || true
wait "$CLIENT_PID" 2>/dev/null || true
SHELL_PID=""
CLIENT_PID=""

# The numbers are only meaningful if the panel and the window actually mapped.
grep -q "new layer surface" "$OUT_DIR/perf-loaded.log" || {
    echo "Perf test failed: the shell panel did not map" >&2
    tail -20 "$OUT_DIR/perf-loaded.log" >&2
    exit 1
}
grep -q "mapped window" "$OUT_DIR/perf-loaded.log" || {
    echo "Perf test failed: the test client did not map" >&2
    tail -20 "$OUT_DIR/perf-loaded.log" >&2
    exit 1
}

# ---- idle: wallpaper only, no clients -------------------------------------
# With frame skipping on, an idle desktop draws nothing, so the run is bounded
# by wall clock rather than by drawn frames. 2.5 s minus the 0.5 s warm-up
# leaves the same ~2 s measurement window the loaded run uses.
SOCKET="wayland-perf-idle-$$"
rm -f "$IDLE"
RUST_LOG="${RUST_LOG:-aurora_comp=info,smithay=error}" \
    env -u XDG_CONFIG_HOME HOME="$HOME_DIR" \
    "$COMP" --backend headless \
    --socket "$SOCKET" \
    --no-xwayland \
    --exit-after-ms 2500 \
    --perf-report "$IDLE" \
    --perf-warmup-frames 30 \
    >"$OUT_DIR/perf-idle.log" 2>&1 &
COMP_PID=$!
if ! wait "$COMP_PID"; then
    echo "Perf test failed: the idle compositor exited with an error" >&2
    tail -20 "$OUT_DIR/perf-idle.log" >&2
    exit 1
fi
COMP_PID=""

for report in "$LOADED" "$IDLE"; do
    [[ -s "$report" ]] || {
        echo "Perf test failed: no report at $report" >&2
        exit 1
    }
done

# ---- thresholds -----------------------------------------------------------
# llvmpipe is a software renderer: the p95 gate is the 60 fps frame budget,
# not the hardware 120 Hz target. Raise the limits when running slower CI.
#
# The absolute budget assumes a fast host. A slower machine can be given its
# own baseline instead: `scripts/test-perf.sh --record-baseline` stores the
# current numbers, and later runs compare against them (1.5x for p95, 1.2x for
# RSS) so a regression is still caught. The file lives under out/, so it is
# per-machine and never committed.
BASELINE="${AURORA_PERF_BASELINE:-$OUT_DIR/perf-baseline.json}"
P95_LIMIT="${AURORA_PERF_P95_MS:-16.7}"
RSS_LIMIT_MB="${AURORA_PERF_RSS_MB:-300}"
IDLE_CPU_LIMIT="${AURORA_PERF_IDLE_CPU:-10}"

loaded_frames="$(jq -r '.frames' "$LOADED")"
loaded_p50="$(jq -r '.render_ms.p50' "$LOADED")"
loaded_p95="$(jq -r '.render_ms.p95' "$LOADED")"
loaded_max="$(jq -r '.render_ms.max' "$LOADED")"
loaded_cpu="$(jq -r '.cpu_percent' "$LOADED")"
loaded_peak="$(jq -r '.peak_rss_kb' "$LOADED")"

idle_frames="$(jq -r '.frames' "$IDLE")"
idle_p95="$(jq -r '.render_ms.p95' "$IDLE")"
idle_cpu="$(jq -r '.cpu_percent' "$IDLE")"
idle_peak="$(jq -r '.peak_rss_kb' "$IDLE")"

awk -v a="$loaded_p50" -v b="$loaded_p95" -v c="$loaded_max" \
    -v d="$loaded_cpu" -v e="$loaded_peak" \
    'BEGIN { printf "loaded: p50 %.2f ms  p95 %.2f ms  max %.2f ms  cpu %.1f%%  peak %.0f MB\n", a, b, c, d, e / 1024 }'
awk -v a="$idle_p95" -v b="$idle_cpu" -v c="$idle_peak" \
    'BEGIN { printf "idle:   p95 %.2f ms  cpu %.1f%%  peak %.0f MB\n", a, b, c / 1024 }'

(( loaded_frames >= 120 )) || {
    echo "Perf test failed: loaded run measured only $loaded_frames frames" >&2
    exit 1
}
(( idle_frames >= 60 )) || {
    echo "Perf test failed: idle run measured only $idle_frames ticks" >&2
    exit 1
}
if (( RECORD_BASELINE )); then
    # Recording is a maintenance step on a new machine; the limits derived
    # below are printed so the recorded numbers are visible in the log.
    cat >"$BASELINE.tmp" <<JSON
{
  "recorded_with": "scripts/test-perf.sh --record-baseline",
  "backend": "headless",
  "loaded_render_p95_ms": $loaded_p95,
  "loaded_peak_rss_kb": $loaded_peak,
  "idle_render_p95_ms": $idle_p95,
  "idle_cpu_percent": $idle_cpu
}
JSON
    mv "$BASELINE.tmp" "$BASELINE"
    echo "recorded a perf baseline in $BASELINE"
fi

if [[ -f "$BASELINE" ]]; then
    base_p95="$(jq -r '.loaded_render_p95_ms' "$BASELINE")"
    base_rss="$(jq -r '.loaded_peak_rss_kb' "$BASELINE")"
    # 1.5x headroom absorbs run-to-run noise on a shared host while still
    # failing on a real regression (a doubled frame time is not noise).
    p95_limit="$(awk -v base="$base_p95" 'BEGIN { printf "%.2f", base * 1.5 }')"
    rss_limit_kb="$(awk -v base="$base_rss" -v max="$RSS_LIMIT_MB" \
        'BEGIN { printf "%.0f", (base * 1.2 < max * 1024 ? base * 1.2 : max * 1024) }')"
    echo "using the baseline in $BASELINE: p95 <= ${p95_limit} ms (1.5x ${base_p95})"
else
    p95_limit="$P95_LIMIT"
    rss_limit_kb="$(awk -v limit="$RSS_LIMIT_MB" 'BEGIN { printf "%.0f", limit * 1024 }')"
fi

awk -v value="$loaded_p95" -v limit="$p95_limit" 'BEGIN { exit !(value <= limit) }' || {
    echo "Perf test failed: loaded render p95 ${loaded_p95} ms > ${p95_limit} ms" >&2
    exit 1
}
awk -v value="$idle_p95" -v limit="$p95_limit" 'BEGIN { exit !(value <= limit) }' || {
    echo "Perf test failed: idle render p95 ${idle_p95} ms > ${p95_limit} ms" >&2
    exit 1
}
awk -v value="$loaded_peak" -v limit="$rss_limit_kb" \
    'BEGIN { exit !(value <= limit) }' || {
    echo "Perf test failed: loaded peak RSS ${loaded_peak} kB > ${rss_limit_kb} kB" >&2
    exit 1
}
awk -v value="$idle_peak" -v limit="$RSS_LIMIT_MB" \
    'BEGIN { exit !(value <= limit * 1024) }' || {
    echo "Perf test failed: idle peak RSS ${idle_peak} kB > ${RSS_LIMIT_MB} MB" >&2
    exit 1
}
awk -v value="$idle_cpu" -v limit="$IDLE_CPU_LIMIT" 'BEGIN { exit !(value <= limit) }' || {
    echo "Perf test failed: idle CPU ${idle_cpu}% > ${IDLE_CPU_LIMIT}% of one core" >&2
    exit 1
}

echo "Perf test passed (llvmpipe): p95 <= ${p95_limit} ms," \
    "peak RSS <= $((rss_limit_kb / 1024)) MB, idle CPU <= ${IDLE_CPU_LIMIT}%." \
    "Hardware targets: p95 < 8.3 ms @120Hz, idle CPU < 1%."
