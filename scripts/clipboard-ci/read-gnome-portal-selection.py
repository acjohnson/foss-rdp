#!/usr/bin/python3
"""Paste and copy rich text and PNG as an ordinary GTK Wayland app."""
import os
import struct
import zlib
from pathlib import Path

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("GdkWayland", "4.0")
from gi.repository import Gdk, GdkWayland, GLib, Gtk


app = Gtk.Application(application_id="org.fossrdp.ClipboardProbe")
runtime_dir = Path(os.environ["XDG_RUNTIME_DIR"])
live_server = os.environ.get("FOSS_RDP_GNOME_CLIPBOARD_LIVE") == "1"
expected = iter([
    ("text/html", b"<b>Portal clipboard</b>"),
    ("text/plain;charset=utf-8", b"Portal clipboard"),
    ("image/png", (runtime_dir / "foss-rdp-clipboard-out.png").read_bytes()),
])
status = 1


def reverse_png():
    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data)))

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", 2, 1, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(bytes([0, 33, 44, 55, 0, 100, 110, 120, 128])))
        + chunk(b"IEND", b"")
    )


def activate(application):
    window = Gtk.ApplicationWindow(application=application, title="Clipboard reader")
    window.fullscreen()
    window.present()
    clipboard = Gdk.Display.get_default().get_clipboard()

    def publish_text():
        providers = [
            Gdk.ContentProvider.new_for_bytes("text/html", GLib.Bytes.new(b"<i>GTK clipboard</i>")),
            Gdk.ContentProvider.new_for_bytes(
                "text/plain;charset=utf-8", GLib.Bytes.new(b"GTK clipboard")
            ),
        ]
        assert clipboard.set_content(Gdk.ContentProvider.new_union(providers))
        print("GTK Wayland published HTML and plain text", flush=True)

    def read_next():
        item = next(expected, None)
        if item is None:
            image = Gdk.ContentProvider.new_for_bytes("image/png", GLib.Bytes.new(reverse_png()))
            if not live_server:
                assert clipboard.set_content(Gdk.ContentProvider.new_union([
                    Gdk.ContentProvider.new_for_bytes("text/html", GLib.Bytes.new(b"<i>GTK clipboard</i>")),
                    Gdk.ContentProvider.new_for_bytes(
                        "text/plain;charset=utf-8", GLib.Bytes.new(b"GTK clipboard")
                    ),
                    image,
                ]))
            else:
                assert clipboard.set_content(image)
            print("GTK Wayland published reverse selection", flush=True)

            def done():
                global status
                if not (runtime_dir / "foss-rdp-clipboard-reverse-verified").is_file():
                    return GLib.SOURCE_CONTINUE
                status = 0
                application.quit()
                return GLib.SOURCE_REMOVE

            GLib.timeout_add(25, done)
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
                if mime == "image/png":
                    texture = Gdk.Texture.new_from_bytes(GLib.Bytes.new(bytes(data)))
                    assert (texture.get_width(), texture.get_height()) == (1, 2)
                print(f"GTK Wayland read {mime}", flush=True)
                if live_server and mime == "text/plain;charset=utf-8":
                    publish_text()

                    def await_png():
                        if not clipboard.get_formats().contain_mime_type("image/png"):
                            return GLib.SOURCE_CONTINUE
                        read_next()
                        return GLib.SOURCE_REMOVE

                    GLib.timeout_add(25, await_png)
                else:
                    read_next()
            except (GLib.Error, AssertionError) as error:
                print(f"Clipboard transfer failed: {error}", flush=True)
                application.quit()

        clipboard.read_async([mime], GLib.PRIORITY_DEFAULT, None, finish)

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
