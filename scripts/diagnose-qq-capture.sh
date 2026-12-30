#!/usr/bin/env bash
# Run as the desktop user. Report only tool availability and portal method
# names. Never log screenshots, message bodies, window titles or arguments.
set -euo pipefail
app=com.qq.QQ
if command -v flatpak >/dev/null && flatpak info "$app" >/dev/null 2>&1; then
    LC_ALL=C flatpak info "$app" | grep -E 'Version:|Commit:' || true
    # Zypak may put the renderer first. Only the launcher namespace contains
    # Xvfb, and flatpak enter does not inherit the launcher's final DISPLAY.
    instances=$(flatpak ps --columns=application,instance | awk -v app="$app" '$1==app {print $2}')
    for instance in $instances; do
        echo 'Flatpak QQ instance'
        flatpak enter "$instance" sh -c '
            for name in grim spectacle; do
                if [ -x "/app/bin/$name" ] || [ -x "/usr/bin/$name" ]; then
                    echo "$name installed in /app/bin or /usr/bin"
                else
                    echo "$name missing from /app/bin and /usr/bin"
                fi
            done
            for name in /proc/[0-9]*/comm; do
                read -r cmd 2>/dev/null <"$name" || continue
                if [ "$cmd" = Xvfb ]; then echo "Xvfb running"; break; fi
            done
        ' || echo 'Flatpak process inspection unavailable'
    done
fi
echo 'Click QQ screenshot now. Monitoring session-wide portal methods for 20 seconds.'
{
    timeout 20 busctl --user monitor \
        --match="type='method_call',interface='org.freedesktop.portal.ScreenCast'" \
        --match="type='method_call',interface='org.freedesktop.portal.Screenshot'" \
        --match="type='method_call',interface='org.aurora.AppImageScreenshot'" ||
        { status=$?; [[ $status == 124 ]] || exit "$status"; }
} | awk '/Interface=org\.(freedesktop\.portal\.(ScreenCast|Screenshot)|aurora\.AppImageScreenshot) / {
    for(i=1;i<=NF;i++) if ($i ~ /^(Interface|Member)=/) printf "%s ", $i
    print ""; fflush()
}'
echo 'Monitor finished.'
