#!/usr/bin/env bash
# Observe real registry requests independently of the bootc command fixtures.
set -euo pipefail

command -v podman >/dev/null || { echo "Podman is required" >&2; exit 1; }
export NO_PROXY=127.0.0.1 no_proxy=127.0.0.1
unset CONTAINER_HOST CONTAINER_CONNECTION

python3 - <<'PY'
import gzip
import hashlib
import http.server
import io
import json
import subprocess
import tarfile
import tempfile
import threading

objects = {"/v2/": ("application/json", b"{}")}
repo = "/v2/aurora/test"


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def blob(kind, data):
    mime = "application/vnd.oci.image." + kind
    objects[repo + "/blobs/" + digest(data)] = (mime, data)
    return {"mediaType": mime, "digest": digest(data), "size": len(data)}


layers, diff_ids = [], []
for i in range(4):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w") as archive:
        archive.addfile(tarfile.TarInfo(f"layer-{i}"))
    diff_ids.append(digest(buf.getvalue()))
    layers.append(blob("layer.v1.tar+gzip", gzip.compress(buf.getvalue(), mtime=0)))

config = {"architecture": "amd64", "os": "linux",
          "rootfs": {"type": "layers", "diff_ids": diff_ids}}
manifest = {"schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": blob("config.v1+json", json.dumps(config).encode()), "layers": layers}
data = json.dumps(manifest).encode()
for key in ("beta", digest(data)):
    objects[repo + "/manifests/" + key] = (manifest["mediaType"], data)

condition = threading.Condition()
pending, requests = set(), []
peak = 0


class Registry(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_HEAD(self):
        self.do_GET()

    def do_GET(self):
        global peak
        if self.path not in objects:
            self.send_error(404)
            return
        mime, value = objects[self.path]
        layer = self.command == "GET" and mime.endswith(".tar+gzip")
        if layer:
            # Count requests before sending any response bytes. Give other
            # workers a chance to arrive, even with tiny compressed layers.
            with condition:
                requests.append(self.path)
                pending.add(self.path)
                peak = max(peak, len(pending))
                condition.notify_all()
                condition.wait_for(lambda: peak == len(layers), timeout=2)
                pending.discard(self.path)
        self.send_response(200)
        self.send_header("Docker-Distribution-API-Version", "registry/2.0")
        self.send_header("Docker-Content-Digest", digest(value))
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(value)))
        self.end_headers()
        if self.command == "GET":
            self.wfile.write(value)


with tempfile.TemporaryDirectory(prefix="aurora-layers-") as tmp, \
     http.server.ThreadingHTTPServer(("127.0.0.1", 0), Registry) as server:
    threading.Thread(target=server.serve_forever, daemon=True).start()
    ref = f"127.0.0.1:{server.server_port}/aurora/test:beta"
    podman = ["podman", "--root", tmp + "/root", "--runroot", tmp + "/run",
              "--tmpdir", tmp + "/tmp", "--storage-driver=vfs"]
    pull = podman + ["pull", "--quiet", "--tls-verify=false", ref]
    listing = podman + ["image", "list", "--format", "{{.Repository}}:{{.Tag}}", ref]
    try:
        subprocess.run(pull, check=True, timeout=60)
        if peak < 2 or len(set(requests)) != len(layers):
            raise SystemExit("Expected concurrent GETs for distinct layers on the first pull")
        if ref not in subprocess.check_output(listing, text=True, timeout=30).splitlines():
            raise SystemExit("Podman did not list the seeded release reference")
        count = len(requests)
        subprocess.run(pull, check=True, timeout=60)
        if len(requests) != count:
            raise SystemExit("Podman downloaded cached layers again")
        print(f"Podman fetched {len(layers)} layers, peak {peak} concurrent GETs, repeat pull fetched 0 layers")
    finally:
        server.shutdown()
PY
