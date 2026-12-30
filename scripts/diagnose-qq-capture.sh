#!/usr/bin/env bash
# Run as the desktop user in Aurora. No screenshots, arguments, environment
# dumps, window titles or message payloads are written to the report.
set -eu
app=com.qq.QQ
flatpak info "$app" | grep -Ei 'version|版本|commit|提交' || true
instance=$(flatpak ps --columns=application,instance | awk -v app="$app" '$1==app {print $2;exit}')
if [[ -z "$instance" ]]; then echo 'Start Flatpak QQ first.'; exit 1; fi
flatpak enter "$instance" sh -c '
    echo "Wayland=${WAYLAND_DISPLAY:+yes} X11=${DISPLAY:+yes}"
    for name in grim spectacle; do
        if command -v "$name" >/dev/null; then echo "$name available"; else echo "$name absent"; fi
    done
    for name in /proc/[0-9]*/comm; do
        read -r cmd <"$name" 2>/dev/null || continue
        if [ "$cmd" = Xvfb ]; then echo "Xvfb running"; break; fi
    done
' || echo 'Flatpak process inspection unavailable'
echo 'Click QQ screenshot now. Monitoring portal method names for 20 seconds.'
timeout 20 busctl --user monitor --match="type='method_call',interface='org.freedesktop.portal.ScreenCast'" \
    --match="type='method_call',interface='org.freedesktop.portal.Screenshot'" |
    awk '/Interface=org.freedesktop.portal.(ScreenCast|Screenshot) / {
        for(i=1;i<=NF;i++) if ($i ~ /^(Interface|Member)=/) printf "%s ", $i
        print ""; fflush()
    }'
echo 'Monitor finished.'
