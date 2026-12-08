#!/bin/sh
# Guest-side helper: request one compositor screenshot and wait for the file.
set -eu
out="${1:?usage: aurora-vm-shot /path/out.png}"
rm -f "$out"
python3 - "$out" <<'PY'
import json, socket, sys
path = sys.argv[1]
sock = socket.socket(socket.AF_UNIX)
sock.settimeout(5)
sock.connect("/run/aurora-vm/aurora-control.sock")
sock.sendall((json.dumps({"kind": "screenshot", "path": path}) + "\n").encode())
try:
    print(sock.recv(4096).decode().strip())
except OSError:
    pass
PY
i=0
while [ ! -s "$out" ] && [ "$i" -lt 100 ]; do
    i=$((i + 1))
    sleep 0.1
done
[ -s "$out" ]