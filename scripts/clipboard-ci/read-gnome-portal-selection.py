#!/usr/bin/python3
"""Read both formats from the same selection as an ordinary Wayland app."""
import os
from pathlib import Path

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("GdkWayland", "4.0")
from gi.repository import Gdk, GdkWayland, GLib, Gtk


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
                data = bytearray()
                while len(data) <= len(payload):
                    chunk = stream.read_bytes(len(payload) + 1 - len(data), None).get_data()
                    if not chunk:
                        break
                    data.extend(chunk)
                assert data == payload, f"{mime}: got {bytes(data)!r}, expected {payload!r}"
                print(f"GTK Wayland read {mime}", flush=True)
                read_next()
            except (GLib.Error, AssertionError) as error:
                print(f"Clipboard read failed: {error}", flush=True)
                application.quit()

        clipboard.read_async([mime], GLib.PRIORITY_DEFAULT, None, finish)

    runtime_dir = Path(os.environ["XDG_RUNTIME_DIR"])
    exported = False

    def save_handle(_surface, handle, *_args):
        if not handle:
            print("GTK could not export its Wayland toplevel", flush=True)
            application.quit()
            return
        temporary = runtime_dir / "foss-rdp-clipboard-reader-handle.tmp"
        temporary.write_text(handle.removeprefix("wayland:"))
        temporary.rename(runtime_dir / "foss-rdp-clipboard-reader-handle")
        print("GTK Wayland parent handle exported", flush=True)

    def ready():
        nonlocal exported
        if window.get_mapped() and not exported:
            exported = True
            surface = window.get_surface()
            assert isinstance(surface, GdkWayland.WaylandToplevel)
            if not surface.export_handle(save_handle, None):
                application.quit()
                return GLib.SOURCE_REMOVE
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
