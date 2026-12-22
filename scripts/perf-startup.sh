#!/usr/bin/env bash
# Measure new release processes against a fresh headless desktop per sample.
set -euo pipefail
cd "$(dirname "$0")/.."
if [[ ${1:-} != --inside ]]; then
    exec dbus-run-session -- bash scripts/perf-startup.sh --inside
fi
export CARGO_TARGET_DIR="$(realpath "${CARGO_TARGET_DIR:-$PWD/target}")"
export LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export XDG_RUNTIME_DIR="$tmp" HOME="$tmp" XDG_CONFIG_HOME="$tmp/config"
export XDG_DATA_HOME="$tmp/data" XDG_STATE_HOME="$tmp/state" XDG_CACHE_HOME="$tmp/cache"
cp store/index.json "$tmp/index.json"
export AURORA_STORE_URL="file://$tmp/index.json"
export AURORA_STORE_BUILTIN="$tmp/index.json"
export AURORA_INSTALLER_DISKS='sdb:68719476736:Sample SATA' AURORA_APPIMAGE_PREVIEW=confirm
export AURORA_FILES_START="$tmp/docs" AURORA_FIRSTRUN_MARKER="$tmp/marker"
mkdir -p "$tmp/docs" "$tmp/bin"
bash scripts/install-assets.sh --destdir "$tmp" --only fonts >/dev/null
bash scripts/install-assets.sh --destdir "$tmp" --only icons >/dev/null
bash scripts/install-assets.sh --destdir "$tmp" --only wallpapers >/dev/null
export XDG_DATA_DIRS="$tmp/usr/share:/usr/local/share:/usr/share"
export AURORA_TEST_FONT_DIR="$tmp/usr/share/fonts/aurora"
python3 scripts/make-test-appimage.py "$tmp/Sample.AppImage"
cp "$CARGO_TARGET_DIR/debug/aurora-comp" "$tmp/bin/"
cp "$CARGO_TARGET_DIR"/release/aurora-{settings,files,store,term,editor,calendar,lock,polkit-agent,installer,firstrun,app-installer,picker} "$tmp/bin/"
# Use the packaged assets on Linux storage, including the installed font
# path used by release binaries. Never modify the host font directories.
cp "${AURORA_SKIA_SHARED_DIR:-$PWD/out/skia-shared}"/libaurora-skia.so.* "$tmp/bin/"
export LD_LIBRARY_PATH="$tmp/bin${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
# Minimal WSL installations may not even have /usr/share/backgrounds.
share=(--tmpfs /usr/share)
for dir in /usr/share/*; do
    if [[ "$dir" != /usr/share/fonts && "$dir" != /usr/share/backgrounds && -e "$dir" ]]; then
        share+=(--ro-bind "$dir" "$dir")
    fi
done
fonts=()
for dir in /usr/share/fonts/*; do
    if [[ -d "$dir" && "$dir" != /usr/share/fonts/aurora ]]; then
        fonts+=(--ro-bind "$dir" "$dir")
    fi
done
bwrap --ro-bind / / --bind "$tmp" "$tmp" --dev-bind /dev /dev \
    "${share[@]}" "${fonts[@]}" --ro-bind "$AURORA_TEST_FONT_DIR" /usr/share/fonts/aurora \
    --ro-bind "$tmp/usr/share/backgrounds/aurora" /usr/share/backgrounds/aurora \
    -- python3 -u - <<'PY'
import os, re, statistics, subprocess, time, threading
from pathlib import Path
root = Path.home()
apps = {name: [] for name in "settings files store term editor calendar installer firstrun".split()}
apps.update({"app-installer": [root/"Sample.AppImage"], "picker": ["--start", root/"docs", "--out", root/"choice"],
             "polkit-agent": ["--preview"], "lock": ["--boot"], "greeter": ["--greeter"]})
def stop(p):
    p.terminate()
    try:
        p.wait(timeout=2)
    except subprocess.TimeoutExpired:
        p.kill()
        p.wait()
def measure(name, args, index):
    socket = f"startup-{name}-{index}"
    home = root/socket.replace("startup-", "home-")
    home.mkdir()
    os.environ.update(WAYLAND_DISPLAY=socket, HOME=str(home), AURORA_SESSION_FILE=str(home/"session.json"))
    for kind in ("CONFIG", "CACHE", "DATA", "STATE"):
        folder = home/kind.lower()
        folder.mkdir()
        os.environ[f"XDG_{kind}_HOME"] = str(folder)
    log_path = home/"compositor.log"
    with log_path.open("wb") as output:
        comp = subprocess.Popen([root/"bin/aurora-comp","--backend","headless","--no-xwayland","--socket",socket,"--size","1440x900"],
                                stdout=output, stderr=output, env=dict(os.environ, RUST_LOG="info"))
    try:
        # A listening socket can precede wallpaper decode and the first frame.
        for _ in range(500):
            if b"headless first frame rendered" in log_path.read_bytes():
                break
            if comp.poll() is not None:
                raise RuntimeError(log_path.read_text()[-500:])
            time.sleep(.01)
        else:
            raise RuntimeError(f"compositor did not render for {name}")
        binary = root/"bin"/("aurora-"+("lock" if name=="greeter" else name))
        env = dict(os.environ, WAYLAND_DEBUG="client")
        start = time.monotonic_ns()
        app = subprocess.Popen([binary,*args],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
        timeout = threading.Timer(4, app.kill)
        timeout.start()
        log = []
        try:
            surface = None
            # Ignore initial null commits and cursor/icon attachments.
            windows = set()
            for line in app.stderr:
                log.append(line)
                role = re.search(rb"\.get_(?:xdg|lock|layer)_surface\(.*?(wl_surface[@#][0-9]+)", line)
                if role:
                    windows.add(role[1])
                attach = re.search(rb"(wl_surface[@#][0-9]+)\.attach\(.*wl_buffer", line)
                if attach and attach[1] in windows:
                    surface = attach[1]
                if surface and surface+b".commit(" in line:
                    return round((time.monotonic_ns()-start)/1e6,1)
            print(name, b"".join(log)[-500:])
            return None
        finally:
            timeout.cancel()
            stop(app)
    finally:
        stop(comp)
count = int(os.environ.get("SAMPLES", "5"))
if count < 1:
    raise ValueError("SAMPLES must be positive")
failed = False
for name, args in apps.items():
    samples = [measure(name, args, n) for n in range(count)]
    if None in samples:
        print(f"FAIL {name}: missing first commit {samples}")
        failed = True
        continue
    peak = max(samples)
    failed |= peak > 150
    print(f"{'FAIL' if peak > 150 else 'PASS'} {name}: median={statistics.median(samples):.1f} "
          f"max={peak:.1f} ms {samples}")
raise SystemExit(int(failed))
PY
