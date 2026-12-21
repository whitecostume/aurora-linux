"""Isolated headless workloads for perf.sample. Run via just perf-scenes."""
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import sys
import time

import dbus


tmp, out = map(Path, sys.argv[1:])
bin_dir = tmp / "bin"
rounds = int(os.environ.get("AURORA_PERF_ROUNDS", "5"))
duration = int(os.environ.get("AURORA_PERF_MS", "3000"))
if not (1 <= rounds <= 100 and 1000 <= duration <= 60000):
    sys.exit("Expected 1..100 rounds and 1000..60000 ms")


def wait_for(probe, description):
    for _ in range(200):
        value = probe()
        if value:
            return value
        time.sleep(.05)
    raise RuntimeError(f"Timed out waiting for {description}. Check {out}")


def display_for(pid):
    # Never send X events to a display outside this private compositor.
    for lock in Path("/tmp").glob(".X*-lock"):
        try:
            if lock.read_text().strip() == str(pid):
                number = lock.name[2:-5]
                if Path("/tmp/.X11-unix", "X" + number).is_socket():
                    return ":" + number
        except OSError:
            continue


def drag(cross):
    bus = dbus.SessionBus()
    service = "org.freedesktop.impl.portal.desktop.aurora"
    path = "/org/freedesktop/portal/desktop"
    wait_for(lambda: bus.name_has_owner(service), "private desktop portal")
    portal = dbus.Interface(bus.get_object(service, path),
                            "org.freedesktop.impl.portal.RemoteDesktop")
    session = path + "/session/perf/drag"
    app = "org.aurora.TestClient"
    for i, (call, args) in enumerate([
        (portal.CreateSession, ({},)),
        (portal.SelectDevices, ({"types": dbus.UInt32(3)},)),
        (portal.Start, ("", {})),
    ]):
        code, _ = call(path + f"/request/perf/r{i}", session, app, *args)
        if code != 0:
            raise RuntimeError(f"Portal refused step {i}: {code}")

    portal.NotifyPointerMotion(session, {}, 500., 167.)
    portal.NotifyPointerButton(session, {}, 272, 1)
    x, y = 500, 167

    def move(elapsed):
        nonlocal x, y
        # The two local runs use the same trajectory with and without
        # a second, static output. Only the seam run traverses both screens.
        center, amplitude = (1440, 600) if cross else (720, 260)
        dest = round(center + amplitude * math.sin(2 * math.pi * elapsed))
        portal.NotifyPointerMotion(session, {}, float(dest - x), float(300 - y))
        x, y = dest, 300

    return move, lambda: portal.NotifyPointerButton(session, {}, 272, 0)


# Hold the logical desktop and pointer path fixed. Vary only the physical
# density of the second connector, and reject a silently ignored scale.
seams = {"dual-drag": 1, "dual-150-drag": 1.5, "dual-200-drag": 2}


def measure(scene, processes):
    dual = scene.startswith("dual-")
    dragging = scene.endswith("-drag")
    cross = scene in seams
    scale = seams.get(scene, 1)
    root = tmp / scene
    root.mkdir(mode=0o700)
    config = root / "config"
    (config / "aurora").mkdir(parents=True)
    (config / "aurora/settings.json").write_text('{"dark":true,"reduce_motion":true}')
    env = dict(os.environ, XDG_CONFIG_HOME=str(config), XDG_RUNTIME_DIR=str(root),
               XDG_DATA_HOME=str(root / "data"), XDG_STATE_HOME=str(root / "state"),
               WAYLAND_DISPLAY="wayland-perf", AURORA_SESSION_FILE=str(root / "session.json"))

    def launch(name, *args):
        with (out / f"{scene}-{name}.log").open("w") as log:
            proc = subprocess.Popen([bin_dir / name, *args], env=env,
                                    stdout=log, stderr=subprocess.STDOUT)
        processes.append(proc)
        return proc

    def ready(message):
        wait_for(lambda: message in (out / f"{scene}-aurora-comp.log").read_text(), message)

    options = ["--no-xwayland", "--test-place", "130,150"] if dragging else []
    if dual:
        options += ["--output", f"1440x900+1440+128@{scale}"]
    comp = launch("aurora-comp", "--backend", "headless", "--size", "1440x900",
                  "--socket", env["WAYLAND_DISPLAY"], *options)
    ready("headless first frame rendered")
    launch("aurora-shell")
    ready("new layer surface")
    if dragging:
        launch("aurora-portal")
        launch("aurora-test-client", "--color", "1FC97A")
        ready("test hook: placed window")
        move, release = drag(cross)
    else:
        ready("X11 window manager started")
        env["DISPLAY"] = wait_for(lambda: display_for(comp.pid), "XWayland socket")
        launch("x11-paint", "1" if scene == "x11-full" else "0")
        ready("X11 window mapped")

    start = time.monotonic()

    def tick():
        if dragging:
            move(time.monotonic() - start)
        time.sleep(.008)

    while time.monotonic() - start < 1:
        tick()
    samples = []
    for n in range(1, rounds + 1):
        path = out / f"{scene}-{n}.json"
        with path.open("w") as log:
            sample = subprocess.Popen([bin_dir / "aurora-comp", "--perf-sample-ms", str(duration)],
                                      env=env, stdout=log)
            try:
                while sample.poll() is None:
                    tick()
                if sample.returncode or any(p.poll() is not None for p in processes):
                    raise RuntimeError(f"{scene} exited during sampling")
            finally:
                if sample.poll() is None:
                    sample.kill()
                    sample.wait()
        report = json.loads(path.read_text())
        frames = report["frames"]
        if (report["backend"] != "headless" or report["layout_changed"] or report["perf_osd"]
                or len(report["outputs"]) != (2 if dual else 1) or frames < duration // 100):
            raise RuntimeError(f"Invalid scene or too few frames in {path}")
        expected = [(1440, 900, 1, 0, 0)]
        if dual:
            expected.append((1440 * scale, 900 * scale, scale, 1440, 128))
        if [(o["width"], o["height"], o["scale"], o["x"], o["y"])
                for o in report["outputs"]] != expected:
            raise RuntimeError(f"Wrong output geometry or scale in {path}")
        stats = report["window_cache"]["wayland" if dragging else "x11"]
        if dragging:
            crossing = report["cross_output_move_frames"]
            if report["move_frames"] < frames // 2 or stats["hits"] < frames // 2:
                raise RuntimeError(f"Missing window movement or texture reuse in {path}")
            if (cross and crossing < frames // 5) or (not cross and crossing):
                raise RuntimeError(f"Unexpected cross-output movement in {path}")
        else:
            updates = stats["partial"] + stats["full"]
            if updates < duration // 100:
                raise RuntimeError(f"Missing X11 updates in {path}")
            small = stats["painted_pixels"] / updates < 800 * 520 / 2
            if small != (scene == "x11-tile"):
                raise RuntimeError(f"Unexpected X11 damage area in {path}")
        report.update(scene=scene, round=n)
        samples.append(report)
        print(scene, n, frames, "frames", report["render_ms"], stats, flush=True)
    if dragging:
        release()
    return samples


results = []
scenes = ("x11-tile", "x11-full", "single-drag", "dual-local-drag", *seams)
only = os.environ.get("AURORA_PERF_SCENE")
if only and only not in scenes:
    sys.exit(f"Expected one of {scenes}")
for scene in (only,) if only else scenes:
    processes = []
    try:
        results.extend(measure(scene, processes))
    finally:
        for p in reversed(processes):
            if p.poll() is None:
                p.terminate()
                try:
                    p.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait()

summary = {}
for scene in sorted({r["scene"] for r in results}):
    group = [r for r in results if r["scene"] == scene]
    summary[scene] = {key: statistics.median(r["render_ms"][key] for r in group)
                      for key in ("p50", "p95", "p99")}
    if scene in seams:
        phases = {}
        for phase in ("preview", "after_preview", "crossing"):
            measured = [r["drag_phases"][phase] for r in group if r["drag_phases"][phase]["frames"]]
            phases[phase] = {"frames": sum(r["frames"] for r in measured),
                             "rounds": len(measured)}
            if measured:
                phases[phase].update({key: statistics.median(r["render_ms"][key] for r in measured)
                                      for key in ("p50", "p95", "max")})
        if not all(p["frames"] for p in phases.values()):
            raise RuntimeError(f"Missing snap preview or crossing samples for {scene}")
        summary[scene]["phases"] = phases
        summary[scene]["outputs"] = group[0]["outputs"]
    summary[scene]["cpu_percent"] = statistics.median(r["cpu_percent"] for r in group)
(out / "results.json").write_text(json.dumps({"rounds": rounds, "duration_ms": duration,
    "medians": summary, "samples": results}, indent=2) + "\n")
print("Per-round medians (ms and CPU %)", summary)
