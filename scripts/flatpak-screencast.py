"""Run inside an installed Flatpak runtime with PyGObject and pipewiresrc."""
import os
import subprocess

from gi.repository import Gio, GLib

assert os.path.exists("/.flatpak-info")
bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
service = "org.freedesktop.portal.Desktop"
root = "/org/freedesktop/portal/desktop"
interface = "org.freedesktop.portal.ScreenCast"


def request(method, signature, *args):
    loop = GLib.MainLoop()
    result = []

    def response(_bus, _sender, _path, _interface, _member, parameters):
        result.append(parameters.unpack())
        loop.quit()

    subscription = bus.signal_subscribe(
        service, "org.freedesktop.portal.Request", "Response", None, None,
        Gio.DBusSignalFlags.NONE, response,
    )
    bus.call_sync(service, root, interface, method, GLib.Variant(signature, args),
                  None, Gio.DBusCallFlags.NONE, 5000, None)
    timer = GLib.timeout_add_seconds(5, loop.quit)
    loop.run()
    bus.signal_unsubscribe(subscription)
    assert result and result[0][0] == 0, (method, result)
    GLib.source_remove(timer)
    return result[0][1]


session = request("CreateSession", "(a{sv})", {
    "session_handle_token": GLib.Variant("s", "aurora_frames"),
})["session_handle"]
request("SelectSources", "(oa{sv})", session, {"types": GLib.Variant("u", 1)})
node, props = request("Start", "(osa{sv})", session, "", {})["streams"][0]
width, height = props["size"]
reply, fds = bus.call_with_unix_fd_list_sync(
    service, root, interface, "OpenPipeWireRemote",
    GLib.Variant("(oa{sv})", (session, {})), None, Gio.DBusCallFlags.NONE, 5000, None, None,
)
fd = fds.get(reply.unpack()[0])
try:
    data = subprocess.run(
        ["gst-launch-1.0", "-q", "pipewiresrc", f"fd={fd}", f"path={node}",
         "num-buffers=3", "!", "video/x-raw,format=BGRx", "!", "fdsink", "fd=1"],
        pass_fds=[fd], stdout=subprocess.PIPE, timeout=9, check=True,
    ).stdout
finally:
    os.close(fd)
size = width * height * 4
assert size > 0 and len(data) == 3 * size, (len(data), size)
for start in range(0, len(data), size):
    # The blue test window must be present, not just a nonuniform wallpaper.
    blue = sum(data[p] > 155 and data[p] > data[p + 2] + 60
               for p in range(start, start + size, 40))
    assert blue > 1000, ("missing blue window", blue)
print(f"Flatpak frames ok: 3 x {width}x{height}")
