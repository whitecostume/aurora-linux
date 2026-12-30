#!/usr/bin/env python3
"""Drive the ScreenCast frontend through one monitor stream."""
import os
import stat
import subprocess
import sys

import dbus
import dbus.mainloop.glib
from gi.repository import GLib

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)

sandbox = "--appimage" in sys.argv
bus = dbus.SessionBus()
unique = bus.get_unique_name().lstrip(":").replace(".", "_")
desktop = bus.get_object(
    "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", introspect=not sandbox
)
screencast = dbus.Interface(desktop, "org.freedesktop.portal.ScreenCast")

loop = GLib.MainLoop()


def call_and_wait(token, method, *args):
    request = f"/org/freedesktop/portal/desktop/request/{unique}/{token}"
    box = {}

    def response(code, results):
        box["code"] = int(code)
        box["results"] = results
        loop.quit()

    receiver = bus.add_signal_receiver(
        response,
        signal_name="Response",
        dbus_interface="org.freedesktop.portal.Request",
        path=request,
    )
    handle = method(*args)
    if str(handle) != request:
        print(f"unexpected request handle {handle}, expected {request}", file=sys.stderr)
        sys.exit(1)
    loop.run()
    bus.remove_signal_receiver(receiver)
    return box.get("code"), box.get("results")


options = {
    "handle_token": dbus.String("create", variant_level=1),
    "session_handle_token": dbus.String("screen", variant_level=1),
}
code, results = call_and_wait("create", screencast.CreateSession, options)
if code != 0 or "session_handle" not in results:
    print(f"CreateSession failed: {code} {results}", file=sys.stderr)
    sys.exit(1)
session = dbus.ObjectPath(results["session_handle"])
print("session", session)

network_displays = "--network-displays" in sys.argv
code, _ = call_and_wait(
    "select",
    screencast.SelectSources,
    session,
    {
        "handle_token": dbus.String("select", variant_level=1),
        "types": dbus.UInt32(7 if network_displays else 1, variant_level=1),
        "cursor_mode": dbus.UInt32(2 if network_displays else 1, variant_level=1),
        "multiple": dbus.Boolean(False, variant_level=1),
    },
)
if code != 0:
    print(f"SelectSources failed: {code}", file=sys.stderr)
    sys.exit(1)

code, results = call_and_wait(
    "start",
    screencast.Start,
    session,
    "",
    {"handle_token": dbus.String("start", variant_level=1)},
)
if code != 0:
    print(f"Start failed: {code} {results}", file=sys.stderr)
    sys.exit(1)
streams = results.get("streams")
if not streams:
    print(f"Start returned no streams: {results}", file=sys.stderr)
    sys.exit(1)
node_id, properties = streams[0]
size = properties.get("size", (0, 0))
width, height = int(size[0]), int(size[1])
if int(node_id) == 0 or width <= 0 or height <= 0:
    print(f"invalid stream: {streams}", file=sys.stderr)
    sys.exit(1)
print(f"node-id {int(node_id)} size {width}x{height}")

fd = screencast.OpenPipeWireRemote(session, dbus.Dictionary({}, signature="sv"))
raw = fd.take()
mode = os.fstat(raw).st_mode
folder = os.path.dirname(os.path.realpath(__file__))
if sandbox and os.path.isfile(os.path.join(folder, "libgstpipewire.so")):
    # A valid node and remote can still negotiate buffers without any storage.
    frames = subprocess.run(
        ["gst-launch-1.0", "-q", "pipewiresrc", f"fd={raw}", f"path={int(node_id)}",
         "num-buffers=3", "!", "video/x-raw,format=BGRx", "!", "fdsink", "fd=1"],
        pass_fds=[raw], stdout=subprocess.PIPE, check=True, timeout=9,
        env=dict(os.environ, GST_PLUGIN_PATH=folder),
    ).stdout
    size_bytes = width * height * 4
    assert len(frames) == 3 * size_bytes, len(frames)
    for offset in range(0, len(frames), size_bytes):
        blue = sum(frames[p] > 155 and frames[p] > frames[p + 2] + 60
                   for p in range(offset, offset + size_bytes, 40))
        assert blue > 1000, ("missing blue window", blue)
    print(f"AppImage frames ok: 3 x {width}x{height}")
os.close(raw)
if not stat.S_ISSOCK(mode):
    print("OpenPipeWireRemote did not return a socket", file=sys.stderr)
    sys.exit(1)
print("pipewire-remote ok")

if sandbox:
    # Access is provided solely by the frontend fd, never by a socket bind.
    assert not os.path.exists("/run/app/pipewire-0")
    print("AppImage stream fd ok")
else:
    nodes = subprocess.run(
        ["pw-cli", "ls", "Node"], capture_output=True, text=True
    ).stdout
    if "aurora-screencast" not in nodes or "Video" not in nodes:
        print(f"the PipeWire node is missing: {nodes}", file=sys.stderr)
        sys.exit(1)
    print("pipewire node ok")

dbus.Interface(
    bus.get_object("org.freedesktop.portal.Desktop", session, introspect=not sandbox),
    "org.freedesktop.portal.Session",
).Close()
print("closed")
if network_displays:
    print("network-displays source options ok")
