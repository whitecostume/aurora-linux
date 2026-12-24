#!/usr/bin/env bash
# Source after starting aurora-portal on a private session bus. Send real
# pointer and keyboard events through the approved RemoteDesktop session.
service=org.freedesktop.impl.portal.desktop.aurora
object=/org/freedesktop/portal/desktop
session="$object/session/scene/input"
app=org.aurora.TestClient
call() {
    gdbus call --session --dest "$service" --object-path "$object" \
        --method "org.freedesktop.impl.portal.RemoteDesktop.$1" -- "${@:2}"
}
for _ in {1..100}; do
    gdbus introspect --session --dest "$service" --object-path "$object" >/dev/null 2>&1 && break
    sleep .03
done
[[ $(call CreateSession "$object/request/scene/one" "$session" "$app" '{}') == *'uint32 0'* ]]
[[ $(call SelectDevices "$object/request/scene/two" "$session" "$app" "{'types': <uint32 3>}") == *'uint32 0'* ]]
[[ $(call Start "$object/request/scene/three" "$session" "$app" '' '{}') == *'uint32 0'* ]]
px=0 py=0
move() {
    call NotifyPointerMotion "$session" '{}' "$(($1-px)).0" "$(($2-py)).0" >/dev/null
    px=$1 py=$2
}
button() { call NotifyPointerButton "$session" '{}' "${2:-272}" "$1" >/dev/null; }
click() { move "$1" "$2"; button 1; button 0; }
key() { call NotifyKeyboardKeycode "$session" '{}' "$1" "$2" >/dev/null; }
