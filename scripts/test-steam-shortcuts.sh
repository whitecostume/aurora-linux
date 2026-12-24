#!/usr/bin/env bash
# Add and remove a Flatpak Steam shortcut while the shell stays running.
set -euo pipefail
cd "$(dirname "$0")/.."
source scripts/lib-wait.sh
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-comp -p aurora-shell -p aurora-portal
tmp=$(mktemp -d /tmp/aurora-steam.XXXXXX)
pids=()
cleanup() {
    if (($? != 0)); then tail -n 15 -- "$tmp/"*.log >&2; fi
    for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done
    for pid in "${pids[@]}"; do wait "$pid" 2>/dev/null || true; done
    rm -rf "$tmp"
}
trap cleanup EXIT
bin="$tmp/bin"
out="$PWD/out/steam-shortcuts"
stage_scene_binaries "$bin" aurora-comp aurora-shell aurora-portal
export HOME="$tmp/home" XDG_RUNTIME_DIR="$tmp/run" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_DIRS="$tmp/share" XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state"
export XDG_DESKTOP_DIR="$HOME/Desktop" AURORA_SESSION_FILE="$tmp/session.json"
export WAYLAND_DISPLAY=aurora-steam AURORA_PORTAL_AUTO_APPROVE=1 AURORA_ASSET_DIR="$PWD/resources/assets"
unset DISPLAY
mkdir -m 700 "$XDG_RUNTIME_DIR"
mkdir -p "$out" "$HOME" "$XDG_CONFIG_HOME/aurora" "$XDG_DATA_DIRS/applications"
printf '{"text_size":100,"dock_pins":[],"reduce_motion":true}\n' >"$XDG_CONFIG_HOME/aurora/settings.json"
cat >"$bin/aurora-appd" <<'EOF'
#!/bin/sh
printf '%s\n' "$@" >"$HOME/argv"
EOF
chmod +x "$bin/aurora-appd"
NO_COLOR=1 RUST_LOG=aurora_comp=info "$bin/aurora-comp" --backend headless --size 1440x900 \
    --socket "$WAYLAND_DISPLAY" >"$tmp/comp.log" 2>&1 & pids+=("$!")
wait_for_socket "$WAYLAND_DISPLAY"
"$bin/aurora-shell" >"$tmp/shell.log" 2>&1 & pids+=("$!")
"$bin/aurora-portal" >"$tmp/portal.log" 2>&1 & pids+=("$!")
wait_for_log "$tmp/comp.log" "shell connected"
source scripts/lib-scene-input.sh

# Count the fixture's magenta pixels separately in the grid and Dock.
expect_icon() {
    local file="$out/$1.png" count
    for _ in {1..12}; do
        sleep .2
        rm -f "$file"
        capture_headless "$file"
        for _ in {1..100}; do [[ ! -s "$file" ]] || break; sleep .03; done
        count=$(convert "$file" -crop "$2" +repage -fill black +opaque '#ff00cc' \
            -fill white -opaque '#ff00cc' -format '%[fx:round(mean*w*h)]' info:) || continue
        if (( count >= $3 && count <= $4 )); then return; fi
    done
    echo "Unexpected icon pixel count for $1: $count" >&2
    return 1
}
click 45 98
wait_for_log "$tmp/shell.log" 'launcher open'
steam="$HOME/.var/app/com.valvesoftware.Steam"
icons="$steam/.local/share/icons/hicolor/128x128/apps"
mkdir -p "$steam/Desktop" "$icons"
convert -size 128x128 xc:'#ff00cc' "$icons/steam_icon_42.png"
cat >"$steam/Desktop/Test.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Test Game
Exec=steam steam://rungameid/42
Icon=steam_icon_42
EOF
expect_icon added 140x125+210+260 800 10000
move 284 330
button 1 273
button 0 273
sleep .2
click 310 380
wait_for_log "$tmp/shell.log" 'dock pinned steam-game-42'
click 284 330
wait_for_log "$HOME/argv" 'rungameid'
diff -u <(printf '%s\n' flatpak --id com.valvesoftware.Steam -- steam://rungameid/42) "$HOME/argv"
expect_icon pinned 85x900+0+0 300 5000
rm "$steam/Desktop/Test.desktop"
expect_icon uninstalled 85x900+0+0 0 0
click 45 98
sleep .3
expect_icon removed 140x125+210+260 0 0
echo "Steam shortcut sync, pinning, launch arguments and removal passed"
