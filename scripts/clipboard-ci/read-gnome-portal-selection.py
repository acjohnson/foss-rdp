#!/usr/bin/python3
"""Read both formats from the same selection as an ordinary Wayland app."""
import os
from pathlib import Path

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, GLib, Gtk


app = Gtk.Application(application_id="org.fossrdp.ClipboardProbe")
expected = iter([
    ("text/html", b"<b>Portal clipboard</b>"),
    ("text/plain;charset=utf-8", b"Portal clipboard"),
])
status = 1


def activate(application):
    window = Gtk.ApplicationWindow(application=application, title="Clipboard reader")
    window.fullscreen()
    window.present()
    clipboard = Gdk.Display.get_default().get_clipboard()

    def read_next():
        global status
        item = next(expected, None)
        if item is None:
            status = 0
            application.quit()
            return
        mime, payload = item

        def finish(source, result):
            try:
                stream, actual_mime = source.read_finish(result)
                assert actual_mime == mime, actual_mime
                assert stream.read_bytes(1024, None).get_data() == payload, mime
                assert stream.read_bytes(1, None).get_size() == 0, mime
                print(f"GTK Wayland read {mime}", flush=True)
                read_next()
            except (GLib.Error, AssertionError) as error:
                print(f"Clipboard read failed: {error}", flush=True)
                application.quit()

        clipboard.read_async([mime], GLib.PRIORITY_DEFAULT, None, finish)

    ready_file = Path(os.environ["XDG_RUNTIME_DIR"]) / "foss-rdp-clipboard-reader-ready"

    mapped_file = ready_file.with_name("foss-rdp-clipboard-reader-mapped")

    def ready():
        if window.get_mapped() and not mapped_file.exists():
            mapped_file.touch()
            print("GTK Wayland window mapped", flush=True)
        if not window.is_active():
            return GLib.SOURCE_CONTINUE
        if not ready_file.exists():
            print("GTK Wayland window focused; waiting for portal offer", flush=True)
            ready_file.touch()
        formats = clipboard.get_formats()
        if not formats.contain_mime_type("text/html"):
            return GLib.SOURCE_CONTINUE
        print(f"GTK Wayland offer: {formats.to_string()}", flush=True)
        read_next()
        return GLib.SOURCE_REMOVE

    GLib.timeout_add(50, ready)


app.connect("activate", activate)
app.run([])
raise SystemExit(status)
