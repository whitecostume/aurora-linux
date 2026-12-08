#!/usr/bin/env bash
# End-to-end guest input check: QEMU sends key events through the emulated
# keyboard, libinput/aurora-comp deliver them to the focused terminal, and the
# terminal creates a file only if every hop worked.
#
#   just vm-drm-input
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"

VM_DIR="${AURORA_VM_DIR:-$ROOT/out/vm}"
SSH_PORT="${AURORA_VM_SSH_PORT:-2223}"
MONITOR="${AURORA_VM_MONITOR:-/tmp/aurora-vm-$UID-monitor.sock}"
KEY="${XDG_RUNTIME_DIR:-/tmp}/aurora-vm/id_ed25519"
[[ -f "$KEY" ]] || KEY="$VM_DIR/id_ed25519"
OUT="$VM_DIR/drm-input.png"

if [[ ! -S "$MONITOR" ]]; then
    echo "QEMU monitor is not available; (re)start the VM with: just vm-drm-stop && just vm-drm" >&2
    exit 1
fi

ssh_opts=(
    -i "$KEY"
    -p "$SSH_PORT"
    -o StrictHostKeyChecking=no
    -o UserKnownHostsFile=/dev/null
    -o ConnectTimeout=10
    -o BatchMode=yes
    -o LogLevel=ERROR
)

guest() {
    ssh "${ssh_opts[@]}" aurora@127.0.0.1 "$@"
}

if ! guest true 2>/dev/null; then
    echo "guest SSH is not reachable" >&2
    exit 1
fi

guest "sudo rm -f /tmp/vm-typed" || true

# Type: touch /tmp/vm-typed <Return>
# HMP key names: letters are their own name, space=spc, /=slash, -=minus.
python3 - "$MONITOR" <<'PY'
import socket, sys, time

path = sys.argv[1]
keys = [
    "t", "o", "u", "c", "h", "spc",
    "slash", "t", "m", "p", "slash",
    "v", "m", "minus", "t", "y", "p", "e", "d",
    "ret",
]
sock = socket.socket(socket.AF_UNIX)
sock.settimeout(3)
sock.connect(path)
time.sleep(0.2)
try:
    sock.recv(4096)
except OSError:
    pass
# Park the pointer in a corner, then click the middle of the terminal so the
# keyboard focus is unambiguous before typing.
for command in (
    b"mouse_move -4000 -4000\n",
    b"mouse_move 640 384\n",
    b"mouse_button 1\n",
    b"mouse_button 0\n",
):
    sock.sendall(command)
    time.sleep(0.15)
for key in keys:
    sock.sendall(f"sendkey {key}\n".encode())
    time.sleep(0.06)
time.sleep(0.5)
PY

typed=0
for _ in $(seq 1 30); do
    if guest "test -f /tmp/vm-typed" 2>/dev/null; then
        typed=1
        break
    fi
    sleep 0.5
done
if [[ "$typed" -ne 1 ]]; then
    echo "input test failed: the typed shell command did not run" >&2
    guest "sudo journalctl -u aurora-drm-demo --no-pager -n 15" >&2 || true
    exit 1
fi

if ! guest "pgrep -x aurora-comp >/dev/null"; then
    echo "input test failed: compositor exited after pointer input" >&2
    exit 1
fi

"$ROOT/scripts/vm/qemu-drm-demo.sh" screenshot "$OUT" >/dev/null
echo "Input test passed: keyboard typed /tmp/vm-typed, pointer events accepted"
echo "screenshot: $OUT"