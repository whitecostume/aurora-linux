#!/usr/bin/env python3
"""Drive the RemoteDesktop frontend through one portal session."""
import sys

import dbus
import dbus.mainloop.glib
from gi.repository import GLib

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)

bus = dbus.SessionBus()
unique = bus.get_unique_name().lstrip(":").replace(".", "_")
desktop = bus.get_object(
    "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop"
)
portal = dbus.Interface(desktop, "org.freedesktop.portal.RemoteDesktop")
clipboard_portal = dbus.Interface(desktop, "org.freedesktop.portal.Clipboard")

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
        return None, None
    loop.run()
    bus.remove_signal_receiver(receiver)
    return box.get("code"), box.get("results")


options = {
    "handle_token": dbus.String("create", variant_level=1),
    "session_handle_token": dbus.String("rdsession", variant_level=1),
}
code, results = call_and_wait("create", portal.CreateSession, options)
if code != 0 or "session_handle" not in results:
    print(f"CreateSession failed: {code} {results}", file=sys.stderr)
    sys.exit(1)
session = results["session_handle"]
print("session", session)

code, _ = call_and_wait(
    "select",
    portal.SelectDevices,
    session,
    {"handle_token": dbus.String("select", variant_level=1), "types": dbus.UInt32(3, variant_level=1)},
)
if code != 0:
    print(f"SelectDevices failed: {code}", file=sys.stderr)
    sys.exit(1)

# Clipboard access is requested before the session starts; Start reports
# whether the backend enabled it.
clipboard_portal.RequestClipboard(session, {})

code, results = call_and_wait(
    "start",
    portal.Start,
    session,
    "",
    {"handle_token": dbus.String("start", variant_level=1)},
)
if code != 0:
    print(f"Start failed: {code} {results}", file=sys.stderr)
    sys.exit(1)
if not results.get("clipboard_enabled", False):
    print(f"Start did not enable the clipboard: {results}", file=sys.stderr)
    sys.exit(1)
print("devices", int(results.get("devices", 0)))
print("clipboard", bool(results.get("clipboard_enabled", False)))

portal.NotifyKeyboardKeycode(session, {}, 28, 1)
portal.NotifyKeyboardKeycode(session, {}, 28, 0)

dbus.Interface(
    bus.get_object("org.freedesktop.portal.Desktop", session),
    "org.freedesktop.portal.Session",
).Close()
print("closed")