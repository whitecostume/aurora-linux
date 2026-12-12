#!/usr/bin/env python3
"""Private logind and greetd fixtures for test-login-handoff.sh."""

import json
import socket
import struct
import sys
import threading

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

LOGIN = "org.freedesktop.login1"
MANAGER = LOGIN + ".Manager"
SESSION = LOGIN + ".Session"
SEAT = LOGIN + ".Seat"
PROPERTIES = "org.freedesktop.DBus.Properties"
OBJECT = "/org/freedesktop/login1"
SEAT_PATH = OBJECT + "/seat/seat0"
SELF_PATH = OBJECT + "/session/self"
ALICE_PATH = OBJECT + "/session/alice"
GREETER_PATH = OBJECT + "/session/greeter"


def log(message):
    print(message, flush=True)


class Session(dbus.service.Object):
    def __init__(self, bus_name, path, *, vt, role, locked, active=False):
        super().__init__(bus_name, path)
        service = "greetd" if role == "user" else "greetd-greeter"
        self.values = {
            "VTNr": dbus.UInt32(vt),
            "Active": dbus.Boolean(active),
            "Class": dbus.String(role),
            "Service": dbus.String(service),
            "LockedHint": dbus.Boolean(locked),
            "IdleSinceHintMonotonic": dbus.UInt64(3000 if vt == 1 else 1000),
            "Seat": dbus.Struct(("seat0", dbus.ObjectPath(SEAT_PATH))),
        }

    @dbus.service.method(PROPERTIES, in_signature="ss", out_signature="v")
    def Get(self, interface, name):
        assert interface == SESSION, interface
        return self.values[name]

    @dbus.service.method(PROPERTIES, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        assert interface == SESSION, interface
        return self.values

    @dbus.service.method(SESSION, in_signature="b")
    def SetLockedHint(self, locked):
        self.values["LockedHint"] = dbus.Boolean(locked)
        log(f"logind locked {str(bool(locked)).lower()}")

    @dbus.service.method(SESSION, in_signature="b")
    def SetIdleHint(self, idle):
        log(f"logind idle {str(bool(idle)).lower()}")


class Manager(dbus.service.Object):
    def __init__(self, bus_name, rows):
        super().__init__(bus_name, OBJECT)
        self.rows = rows

    @dbus.service.method(MANAGER, out_signature="a(susso)")
    def ListSessions(self):
        return self.rows


class Seat(dbus.service.Object):
    @dbus.service.method(SEAT, in_signature="u")
    def SwitchTo(self, vt):
        log(f"logind vt {vt}")


def read_message(stream):
    header = stream.read(4)
    assert len(header) == 4, "truncated greetd frame"
    (length,) = struct.unpack("=I", header)
    assert length <= 65536, "oversize greetd frame"
    body = stream.read(length)
    assert len(body) == length, "truncated greetd message"
    return json.loads(body)


def reply(stream, message):
    body = json.dumps(message).encode()
    stream.write(struct.pack("=I", len(body)) + body)
    stream.flush()


def greetd(listener, mode):
    try:
        connection, _ = listener.accept()
        log("greetd connected")
        with connection, connection.makefile("rwb") as stream:
            connection.settimeout(10)
            assert mode in ("accept", "reject"), "handoff unexpectedly used greetd"
            assert read_message(stream) == {"type": "create_session", "username": "alice"}
            reply(stream, {"type": "auth_message", "auth_message_type": "secret",
                           "auth_message": "Test password"})
            assert read_message(stream) == {"type": "post_auth_message_response",
                                            "response": "demo"}
            if mode == "accept":
                reply(stream, {"type": "success"})
                assert read_message(stream) == {
                    "type": "start_session",
                    "cmd": ["/usr/bin/aurora-session --authenticated"],
                    "env": ["XDG_SESSION_TYPE=wayland", "XDG_CURRENT_DESKTOP=Aurora"],
                }
                reply(stream, {"type": "success"})
                log("greetd start_session")
            else:
                reply(stream, {"type": "error", "error_type": "auth_error",
                               "description": "Test rejection"})
                assert read_message(stream) == {"type": "cancel_session"}
                log("greetd cancel_session")
    except Exception as error:
        log(f"mock error: {type(error).__name__}: {error}")


def main():
    mode, greetd_socket = sys.argv[1:]
    DBusGMainLoop(set_as_default=True)
    bus_name = dbus.service.BusName(LOGIN, bus=dbus.SystemBus())
    desktop = mode.startswith("switch-")
    greeter_vt = 2 if desktop or mode in ("back", "resume") else 1
    greeter = ("greeter", 998, "greetd", "seat0", GREETER_PATH)
    alice = ("alice", 1000, "alice", "seat0", ALICE_PATH)
    rows = [] if mode == "switch-new" else [greeter]
    if desktop or mode in ("back", "resume"):
        rows.append(alice)
    objects = [
        Manager(bus_name, rows),
        Seat(bus_name, SEAT_PATH),
        Session(bus_name, SELF_PATH, vt=1 if desktop else greeter_vt,
                role="user" if desktop else "greeter", locked=False,
                active=mode != "inactive"),
        Session(bus_name, GREETER_PATH, vt=greeter_vt, role="greeter", locked=False),
        Session(bus_name, ALICE_PATH, vt=1, role="user", locked=not desktop),
    ]
    if mode == "back":
        # The lower-numbered VT was the last one to hand over to the chooser.
        bob_path = OBJECT + "/session/bob"
        rows.append(("bob", 1001, "bob", "seat0", bob_path))
        objects.append(Session(bus_name, bob_path, vt=3, role="user", locked=True))
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(greetd_socket)
        listener.listen()
        threading.Thread(target=greetd, args=(listener, mode), daemon=True).start()
        log("ready")
        GLib.MainLoop().run()
    # Keep service objects alive until the daemon stops.
    for obj in objects:
        obj.remove_from_connection()


if __name__ == "__main__":
    main()
