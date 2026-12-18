#!/usr/bin/env bash
# Exercise the shipped restart policy and OnFailure with private unit names.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --quiet -p aurora-notify
tmp=$(mktemp -d)
unit="aurora-test-ime-${tmp##*.}"
handler="$unit-failed"
dir="/run/user/$UID/systemd/user"
mkdir -p "$dir" "$tmp/config/aurora"
listener=
cleanup() {
    systemctl --user stop "$unit.service" "$handler.service" 2>/dev/null || true
    systemctl --user reset-failed "$unit.service" 2>/dev/null || true
    rm -f "$dir/$unit.service" "$dir/$handler.service"
    systemctl --user daemon-reload
    [[ -z $listener ]] || kill "$listener" 2>/dev/null || true
    rm -rf "$tmp"
}
trap cleanup EXIT
printf '%s\n' '{"language":"en"}' >"$tmp/config/aurora/settings.json"
python3 - "$tmp" <<'PY' &
import json, socket, sys
with socket.socket(socket.AF_UNIX) as s:
    s.bind(sys.argv[1]+"/aurora-notify.sock")
    s.settimeout(20)
    s.listen()
    with s.accept()[0] as peer:
        message=json.loads(peer.makefile().readline())
        assert "direct input" in message["body"], message
PY
listener=$!
sed -e '/^ConditionPathExists=/d' -e '/^PartOf=/d' -e '/^After=/d' \
    -e "s/^OnFailure=.*/OnFailure=$handler.service/" \
    -e "s|^ExecStart=.*|ExecStart=/bin/sh -c 'echo attempt >> $tmp/attempts; exit 1'|" \
    resources/systemd/user/aurora-ime.service >"$dir/$unit.service"
sed -e '/^PartOf=/d' -e '/^After=/d' \
    -e "s|/usr/bin/aurora-notify|$CARGO_TARGET_DIR/debug/aurora-notify|" \
    -e "/^Type=/a Environment=XDG_RUNTIME_DIR=$tmp XDG_CONFIG_HOME=$tmp/config" \
    resources/systemd/user/aurora-ime-failed.service >"$dir/$handler.service"
systemctl --user daemon-reload
systemctl --user start "$unit.service"
wait "$listener"
listener=
[[ $(wc -l <"$tmp/attempts") == 3 ]]
# systemd 255 retains "exit-code" on the last failed invocation.
systemctl --user is-failed --quiet "$unit.service"
[[ $(systemctl --user show "$unit.service" -p NRestarts --value) == 3 ]]
echo "IME restart limit passed: three attempts and one direct-input notification"
