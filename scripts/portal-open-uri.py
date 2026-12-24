#!/usr/bin/env python3
"""Check chooser replies and follow real OpenFile requests to their handlers."""
from pathlib import Path
import sys
import time

import dbus
import dbus.mainloop.glib
from gi.repository import Gio, GLib

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
root = Path.home()
frontend = "org.freedesktop.portal.Desktop"
desktop = "/org/freedesktop/portal/desktop"
unique = bus.get_unique_name().lstrip(":").replace(".", "_")


def chooser():
    # Stand in for the frontend to force cases OpenFile can short-circuit.
    bus.request_name(frontend)
    backend = dbus.Interface(
        bus.get_object("org.freedesktop.impl.portal.desktop.aurora", desktop),
        "org.freedesktop.impl.portal.AppChooser",
    )
    prefs = root / "config/mimeapps.list"
    for index, (choices, reply, expected) in enumerate([
        ([], "", 1),
        (["aurora-editor"], "remember\tother", 1),
        (["aurora-editor"], "aurora-editor", 0),
        (["aurora-editor"], "remember\taurora-editor", 0),
    ]):
        (root / "reply").write_text(reply + "\n")
        code, results = backend.ChooseApplication(
            f"{desktop}/request/{unique}/c{index}", "", "", choices,
            {"filename": "Test.txt", "content_type": "text/plain"},
        )
        assert code == expected, (code, results)
        if not code:
            assert results["choice"] == "aurora-editor"
        assert (root / "choices").read_text().splitlines() == [
            "--choose-app", "Test.txt", "text/plain", "", *choices,
        ]
        if index < 3:
            assert not prefs.exists()
    assert "text/plain=aurora-editor.desktop;" in prefs.read_text()
    prefs.unlink()
    (root / "reply").write_text("")


def open_files():
    portal = dbus.Interface(bus.get_object(frontend, desktop), "org.freedesktop.portal.OpenURI")
    cases = [
        ("txt", b"hello", "aurora-editor"),
        ("png", b"\x89PNG\r\n\x1a\n", "org.gnome.Loupe"),
        ("pdf", b"%PDF-1.4\n", "org.chromium.Chromium"),
        ("mp4", b"\0\0\0\x18ftypmp42", "org.gnome.Showtime"),
        ("AppImage", b"\x7fELF\x02\x01\x01\0AI\x02", "aurora-appimage-install"),
        ("flatpakref", b"[Flatpak Ref]\nName=org.example.App\n", "aurora-flatpak-install"),
        ("mp3", b"ID3", "org.gnome.Decibels"),
        ("py", b"print(1)", "aurora-editor"),
    ]
    launches = root / "launches"
    for index, (ext, contents, expected) in enumerate(cases):
        path = root / f"Test download.{ext}"
        path.write_bytes(contents)
        mime = Gio.File.new_for_path(str(path)).query_info(
            "standard::content-type", Gio.FileQueryInfoFlags.NONE, None,
        ).get_content_type()
        app = Gio.AppInfo.get_default_for_type(mime, False)
        assert app and app.get_id() == expected + ".desktop", (ext, mime, app)
        loop = GLib.MainLoop()
        responses = []

        def response(code, results):
            responses.append(int(code))
            loop.quit()

        token = f"open{index}"
        handle = f"{desktop}/request/{unique}/{token}"
        receiver = bus.add_signal_receiver(
            response, signal_name="Response",
            dbus_interface="org.freedesktop.portal.Request", path=handle,
        )
        launches.write_text("")
        with path.open("rb") as file:
            assert portal.OpenFile("", dbus.types.UnixFd(file.fileno()), {"handle_token": token}) == handle
            loop.run()
        receiver.remove()
        assert responses == [0], (ext, responses)
        for _ in range(100):
            if launches.stat().st_size:
                break
            time.sleep(0.02)
        assert launches.read_text() == f"{expected}\t{path}\n", (ext, launches.read_text())
        print(ext, mime, expected, flush=True)


if sys.argv[1] == "chooser":
    chooser()
else:
    open_files()
