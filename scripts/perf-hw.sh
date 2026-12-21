#!/usr/bin/env bash
# Run from a terminal on the unlocked desktop. The installed compositor
# owns the DRM seat. Starting another one would benchmark a different session.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --locked --release -p aurora-comp
comp="$CARGO_TARGET_DIR/release/aurora-comp"
out="out/perf-hw/$(date -u +%Y%m%dT%H%M%SZ)-$$"
mkdir -p "$out"
ms="${AURORA_PERF_MS:-10000}"
rounds="${AURORA_PERF_ROUNDS:-1}"
[[ $rounds =~ ^[1-9][0-9]*$ && $ms =~ ^[0-9]+$ ]] || exit 2
echo "Reports: $out"
"$comp" --perf-sample-ms 200 >"$out/session.json"
jq -e '.build == "release" and .backend == "drm" and (.layout_changed | not)' "$out/session.json" >/dev/null || {
    echo "Run inside an unlocked release DRM session with current sampling support." >&2
    exit 1
}
jq '{backend,build,beta,perf_osd,renderer,outputs}' "$out/session.json"
if jq -e '.perf_osd == true' "$out/session.json" >/dev/null; then
    echo "For idle and direct scanout baselines, start the compositor with AURORA_PERF_OSD=0." >&2
fi
uname -srmo >"$out/kernel.txt"
if command -v systemd-detect-virt >/dev/null; then
    systemd-detect-virt >"$out/virtualization.txt" || true
fi
if command -v lspci >/dev/null; then
    lspci -nnk >"$out/pci.txt" || true
fi

# The operator drives real applications. Do not inject input into another
# user's desktop or bypass Aurora's portal policy for a benchmark.
measure() {
    local scene="$1" instruction="$2" path="$out/$round-$1.json"
    printf '\nRound %s, %s (%s ms)\n%s\n' "$round" "$scene" "$ms" "$instruction"
    read -r -p 'Press Enter when ready. Sampling starts in 3 seconds. '
    sleep 3
    "$comp" --perf-sample-ms "$ms" >"$path.tmp"
    jq -e --slurpfile baseline "$out/session.json" --arg scene "$scene" --argjson round "$round" '
        if (.layout_changed or .outputs != $baseline[0].outputs or
            .compositor_pid != $baseline[0].compositor_pid or .renderer != $baseline[0].renderer)
        then error("Output, renderer or session changed. Repeat the run.")
        elif (($scene == "drag" or $scene == "launcher" or $scene == "video-4k" or $scene == "blur") and .frames < 2 and .drm_planes.submissions < 2)
        then error("No animation frames measured. Check the workload.")
        else . + {scene: $scene, round: $round} end
        | if $scene == "idle" then .estimated_missed_refresh_percent = null else . end
    ' "$path.tmp" >"$path"
    rm -f -- "$path.tmp"
    jq '{scene, frames, render_ms, frame_ms, estimated_missed_refresh_percent,
         multi_output_mixed_refresh, gpu_elapsed_ms, gpu_samples, gpu_stages_ms,
         cpu_stages_ms, gpu_memory_kb, gpu_memory_delta_kb, presentation,
         drm_planes, loop_wakeups, cpu_percent, rss_kb, peak_rss_kb}' "$path"
    if jq -e '(.outputs | length) > 1 and (.scene == "drag" or .scene == "blur")' "$path" >/dev/null; then
        jq -r '
            "Multi-output cadence (mixed_refresh=\(.multi_output_mixed_refresh)): " +
            ([.presentation[] | "\(.output)@\(.refresh_hz)Hz flips=\(.flips) missed=\(.missed_refresh_percent // "vrr")%"] | join(", "))
        ' "$path"
    fi
}
for ((round=1; round<=rounds; ++round)); do
    measure idle 'Leave the desktop static, with no video or animations.'
    measure drag 'Continuously drag one window left and right across the desktop.'
    measure launcher 'Repeatedly open and close the launcher, letting each animation finish.'
    measure video-4k 'Play the same 3840x2160 clip fullscreen at normal speed.'
    measure blur 'Drag a window behind overlapping translucent panels with blur enabled.'
done
jq -s '.' "$out"/[0-9]*-*.json >"$out/results.json"
echo "Saved $out/results.json"
