#!/usr/bin/env python3
"""Exercise the Clipboard backend's transfer and read paths."""
import os
import subprocess
import sys
import time

import dbus
import dbus.mainloop.glib
from gi.repository import GLib

MIME = "text/plain; charset=utf-8"
PAYLOAD = b"hello from the aurora clipboard"
HELD = b"held by the session clipboard"
SERVICE = "org.freedesktop.impl.portal.desktop.aurora"
OBJECT = "/org/freedesktop/portal/desktop"
SESSION = "/org/freedesktop/portal/desktop/session/clip/1"
HANDLE1 = "/org/freedesktop/portal/desktop/request/clip/1"
HANDLE2 = "/org/freedesktop/portal/desktop/request/clip/2"
HANDLE3 = "/org/freedesktop/portal/desktop/request/clip/3"
APP = "org.aurora.ClipboardTest"

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
portal = bus.get_object(SERVICE, OBJECT)
remote = dbus.Interface(portal, "org.freedesktop.impl.portal.RemoteDesktop")
clipboard = dbus.Interface(portal, "org.freedesktop.impl.portal.Clipboard")


def fail(message):
    print(f"clipboard test failed: {message}", file=sys.stderr)
    sys.exit(1)


code, _ = remote.CreateSession(HANDLE1, SESSION, APP, {})
if int(code) != 0:
    fail(f"CreateSession -> {code}")
code, _ = remote.SelectDevices(HANDLE2, SESSION, APP, {})
if int(code) != 0:
    fail(f"SelectDevices -> {code}")
clipboard.RequestClipboard(SESSION, {})
code, results = remote.Start(HANDLE3, SESSION, APP, "", {})
if int(code) != 0:
    fail(f"Start -> {code}")
if not results.get("clipboard_enabled", False):
    fail(f"Start did not enable the clipboard: {results}")

transfers = 0


def on_transfer(session, mime, serial):
    global transfers
    if str(session) != SESSION:
        return
    fd = clipboard.SelectionWrite(SESSION, int(serial))
    os.write(fd.take(), PAYLOAD)
    clipboard.SelectionWriteDone(SESSION, int(serial), True)
    transfers += 1


bus.add_signal_receiver(
    on_transfer,
    signal_name="SelectionTransfer",
    dbus_interface="org.freedesktop.impl.portal.Clipboard",
    path=OBJECT,
)

# The session owns the selection; a data-control reader triggers the transfer.
clipboard.SetSelection(
    SESSION, {"mime_types": dbus.Array([MIME], signature="s", variant_level=1)}
)
time.sleep(0.3)

shell = os.environ.get("AURORA_SHELL", "aurora-shell")
reader = subprocess.Popen(
    [shell, "--probe-data-control-read", "--mime", MIME],
    stdout=subprocess.PIPE,
    stderr=subprocess.STDOUT,
    text=True,
)
loop = GLib.MainLoop()


def poll_reader():
    if reader.poll() is not None:
        loop.quit()
        return False
    return True


GLib.timeout_add(100, poll_reader)
GLib.timeout_add(8000, lambda: (loop.quit(), False)[1])
loop.run()
reader_output = reader.communicate(timeout=2)[0]
if transfers < 1:
    fail(f"no SelectionTransfer was answered ({transfers})")
if PAYLOAD.decode() not in reader_output:
    fail(f"the reader did not receive the transfer: {reader_output!r}")
print(reader_output, end="")

# Release ownership and read a selection installed by a data-control client.
clipboard.SetSelection(SESSION, {"mime_types": dbus.Array([], signature="s")})
holder = subprocess.Popen(
    [shell, "--probe-data-control-hold", "--text", HELD.decode(), "--seconds", "8"],
    stdout=subprocess.PIPE,
    stderr=subprocess.STDOUT,
    text=True,
)
time.sleep(0.8)
fd = clipboard.SelectionRead(SESSION, MIME)
raw = fd.take()
received = bytearray()
while True:
    chunk = os.read(raw, 4096)
    if not chunk:
        break
    received.extend(chunk)
os.close(raw)
holder.terminate()
try:
    holder_output = holder.communicate(timeout=2)[0]
except subprocess.TimeoutExpired:
    holder.kill()
    holder_output = holder.communicate()[0]
print(holder_output, end="")
if HELD not in received:
    fail(f"SelectionRead returned the wrong bytes: {bytes(received)!r}")

dbus.Interface(
    bus.get_object(SERVICE, SESSION), "org.freedesktop.impl.portal.Session"
).Close()
print("clipboard transfer ok")
print("clipboard read ok")