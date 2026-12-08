#!/usr/bin/env bash
echo "=== sysfs network ==="
ls /sys/class/net/ 2>/dev/null
echo "=== wireless ==="
ls -d /sys/class/net/*/wireless 2>/dev/null || echo none
echo "=== sysfs sound ==="
ls /sys/class/sound/ 2>/dev/null || echo none
echo "=== /proc/asound ==="
ls /proc/asound/ 2>/dev/null | head -5 || echo none
echo "=== dbus tools ==="
command -v busctl dbus-send 2>/dev/null
echo "=== NetworkManager service ==="
ls /usr/lib/systemd/system/NetworkManager.service 2>/dev/null || echo "no NM unit"
