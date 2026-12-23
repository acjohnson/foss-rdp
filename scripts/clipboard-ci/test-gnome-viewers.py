#!/usr/bin/python3
"""Exercise the release viewers as normal Wayland apps against an X11 server."""
import os
import re
import signal
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from pathlib import Path

import gi

gi.require_version('Gtk', '4.0')
gi.require_version('Gdk', '4.0')
from gi.repository import Gdk, Gio, GLib, Gtk


PLAIN = 'text/plain;charset=utf-8'
HTML = 'text/html'
PNG = 'image/png'


def png(width, height, rows):
    def chunk(kind, data):
        return (struct.pack('>I', len(data)) + kind + data
                + struct.pack('>I', zlib.crc32(kind + data)))

    return (b'\x89PNG\r\n\x1a\n'
            + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 6, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(b''.join(b'\0' + bytes(row) for row in rows)))
            + chunk(b'IEND', b''))


ITEMS = {
    'baseline': {PLAIN: b'Pre-session clipboard, not for export'},
    'local-text': {PLAIN: 'Viewer 📝'.encode(), HTML: '<b>Viewer 📝</b>'.encode()},
    'remote-text': {PLAIN: 'Server 📝'.encode(), HTML: '<i>Server 📝</i>'.encode()},
    'local-png': {PNG: png(2, 1, [[33, 44, 55, 0, 100, 110, 120, 128]])},
    'focused-png': {PNG: png(2, 2, [[9, 8, 7, 6, 5, 4, 3, 2], [80, 70, 60, 255, 11, 22, 33, 0]])},
    'remote-png': {PNG: png(1, 2, [[120, 30, 250, 255], [255, 50, 10, 77]])},
}


def peer(directory):
    app = Gtk.Application(flags=Gio.ApplicationFlags.NON_UNIQUE)

    def activate(app):
        window = Gtk.ApplicationWindow(application=app, title='Clipboard CI peer')
        if os.environ['GDK_BACKEND'] == 'wayland':
            window.maximize()
        else:
            window.set_default_size(350, 200)
        window.present()
        clipboard = window.get_display().get_clipboard()
        pending = False
        previous = ''
        last_offer = None
        last_diagnostic = None

        def tick():
            nonlocal previous, pending, last_offer
            (directory / 'focus').write_text(str(window.is_active()))
            if pending or not (directory / 'command').exists():
                return True
            command = (directory / 'command').read_text()
            if not command or command == previous:
                return True
            action, name = command.split()
            item = ITEMS[name]
            if action == 'copy':
                providers = [Gdk.ContentProvider.new_for_bytes(mime, GLib.Bytes.new(data))
                             for mime, data in item.items()]
                assert clipboard.set_content(Gdk.ContentProvider.new_union(providers))
                previous = command
                (directory / 'done').write_text(command)
                return True
            formats_string = clipboard.get_formats().to_string()
            if last_offer != (command, formats_string):
                last_offer = (command, formats_string)
                print(f'{command}: selection offers {formats_string}', flush=True)
            if not all(clipboard.get_formats().contain_mime_type(mime) for mime in item if mime != PLAIN):
                return True
            pending = True
            formats = iter(item.items())

            def read_next():
                nonlocal previous, pending
                entry = next(formats, None)
                if entry is None:
                    previous = command
                    (directory / 'done').write_text(command)
                    pending = False
                    return
                mime, expected = entry

                def record(message):
                    nonlocal last_diagnostic
                    key = (command, message)
                    if key != last_diagnostic:
                        print(f'{command}: {message}', flush=True)
                        last_diagnostic = key

                if mime == PLAIN:
                    def finish_text(source, result):
                        nonlocal pending
                        try:
                            actual = source.read_text_finish(result)
                            if actual == expected.decode():
                                read_next()
                                return
                            record(f'plain text mismatch: {actual!r}')
                        except GLib.Error as err:
                            record(f'plain text error: {err}')
                        pending = False

                    clipboard.read_text_async(None, finish_text)
                    return

                def finish(source, result):
                    nonlocal pending
                    try:
                        stream, actual = source.read_finish(result)
                    except GLib.Error as err:
                        record(f'{mime} open error: {err}')
                        pending = False
                        return
                    data = bytearray()

                    def read_chunk(stream, result):
                        nonlocal pending
                        try:
                            chunk = stream.read_bytes_finish(result).get_data()
                        except GLib.Error as err:
                            record(f'{mime} read error: {err}')
                            pending = False
                            return
                        data.extend(chunk)
                        if chunk and len(data) <= len(expected):
                            read_more()
                        elif actual == mime and data == expected:
                            # Exact PNG equality includes dimensions and raw
                            # RGBA, including color under transparent pixels.
                            read_next()
                        else:
                            record(f'{mime} mismatch: {actual} {bytes(data)!r}')
                            pending = False

                    def read_more():
                        stream.read_bytes_async(len(expected) + 1 - len(data),
                                                GLib.PRIORITY_DEFAULT, None, read_chunk)

                    read_more()

                clipboard.read_async([mime], GLib.PRIORITY_DEFAULT, None, finish)

            read_next()
            return True

        GLib.timeout_add(50, tick)

    app.connect('activate', activate)
    return app.run([])


def contents(path):
    return path.read_text(errors='replace') if path.exists() else ''


def wait_for(label, condition, seconds=12):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        value = condition()
        if value:
            return value
        time.sleep(.05)
    raise RuntimeError(f'timed out: {label}')


class Seat:
    """Use Mutter's test-session virtual keyboard, never its clipboard API."""
    def __init__(self):
        self.bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)
        self.name = 'org.gnome.Mutter.RemoteDesktop'
        self.path = '/org/gnome/Mutter/RemoteDesktop'
        self.interface = self.name
        self.path, = self.call('CreateSession').unpack()
        self.interface += '.Session'
        self.call('Start')
        # Mutter starts headless without libinput devices. Trigger creation of
        # both virtual devices before any app binds the Wayland seat.
        self.chord(Gdk.KEY_Shift_L)
        self.call('NotifyPointerMotionRelative', GLib.Variant('(dd)', (1., 0.)))

    def call(self, method, args=None):
        return self.bus.call_sync(self.name, self.path, self.interface, method, args,
                                  None, Gio.DBusCallFlags.NONE, 5000, None)

    def key(self, keysym, pressed):
        self.call('NotifyKeyboardKeysym', GLib.Variant('(ub)', (keysym, pressed)))

    def chord(self, *keys):
        for key in keys:
            self.key(key, True)
        for key in reversed(keys):
            self.key(key, False)
        time.sleep(.12)


def run(root, kind, executable):
    logs = root / 'logs'
    logs.mkdir()
    processes = []

    def spawn(name, args, backend):
        env = dict(os.environ, GDK_BACKEND=backend)
        if backend == 'wayland':
            env.pop('DISPLAY', None)  # No XWayland or accidental X11 clipboard backend.
        else:
            for key in ('WAYLAND_DISPLAY', 'XDG_CURRENT_DESKTOP', 'XDG_SESSION_TYPE'):
                env.pop(key, None)
        with (logs / name).open('w') as log:
            proc = subprocess.Popen(args, env=env, stdout=log, stderr=subprocess.STDOUT)
        processes.append(proc)
        return proc

    def peer_command(side, action, item, wait=True):
        path = root / side
        command = f'{action} {item}'
        if side == 'local' and action == 'copy':
            # Supply a recent real seat event before GTK claims the Wayland
            # selection. Activation by itself need not grant that serial.
            seat.chord(Gdk.KEY_space)
        (path / 'next').write_text(command)
        (path / 'next').replace(path / 'command')
        if wait:
            wait_for(f'{side} {command}', lambda: contents(path / 'done') == command)
            print(f'{kind}: {side} verified {command}', flush=True)

    seat = Seat()
    try:
        peers = {}
        for side, backend in [('remote', 'x11'), ('local', 'wayland')]:
            path = root / side
            path.mkdir()
            peers[side] = spawn(side, [sys.executable, __file__, '--peer', path], backend)

        def activate(proc, local):
            request = Path(os.environ['XDG_RUNTIME_DIR']) / 'foss-rdp-focus-window'
            pending = request.with_suffix('.tmp')
            pending.write_text(str(proc.pid))
            pending.replace(request)
            wait_for('Shell window activation', lambda: not request.exists())
            wait_for('Wayland keyboard focus', lambda: proc.poll() is None
                     and contents(root / 'local/focus') == str(local))

        activate(peers['local'], True)
        peer_command('local', 'copy', 'baseline')
        spawn('server', ['/fixtures/clipboard-viewers/foss-rdp-server', '--listen', '127.0.0.1:0',
                         '--capture-backend', 'x11', '--no-input', '--no-audio'], 'x11')
        port = wait_for('server listen', lambda: re.search(
            r'listening on 127\.0\.0\.1:(\d+)', contents(logs / 'server')))[1]
        viewer = spawn('viewer', [executable, f'127.0.0.1:{port}'] if kind == 'cli'
                       else [executable], 'wayland')

        def switch(local):
            activate(peers['local'] if local else viewer, local)

        switch(False)
        if kind == 'flutter':
            time.sleep(1)
            seat.chord(Gdk.KEY_Tab)
            seat.chord(Gdk.KEY_Control_L, Gdk.KEY_a)
            for char in '127.0.0.1':
                seat.chord(ord(char))
            seat.chord(Gdk.KEY_Tab)
            seat.chord(Gdk.KEY_Control_L, Gdk.KEY_a)
            for char in port:
                seat.chord(ord(char))
            seat.chord(Gdk.KEY_Return)

        wait_for('viewer stream', lambda: 'stream started:' in contents(logs / 'server'))
        # Leave the existing desktop selection in place for negotiation and
        # baseline sampling before simulating a copy in the other GTK app.
        time.sleep(1)
        for fmt in ('text', 'png'):
            switch(True)
            peer_command('local', 'copy', f'local-{fmt}')
            switch(False)
            peer_command('remote', 'paste', f'local-{fmt}')
            # Deliver the remote copy while the viewer is in the background;
            # the subsequent focus transition supplies a fresh seat serial.
            switch(True)
            peer_command('remote', 'copy', f'remote-{fmt}')
            time.sleep(.6)
            switch(False)
            # Poll with the viewer focused before switching to the paste target.
            # Retry focus cycles if a clipboard poll races the switch.
            peer_command('local', 'paste', f'remote-{fmt}', wait=False)
            for _ in range(8):
                time.sleep(.6)
                switch(True)
                time.sleep(.3)
                if contents(root / 'local/done') == f'paste remote-{fmt}':
                    break
                switch(False)
            else:
                raise RuntimeError(f'{kind}: Wayland peer did not receive remote {fmt}')
            print(f'{kind}: Wayland peer verified incoming {fmt}', flush=True)
            switch(False)

        # Publish another, distinct PNG with the viewer already focused. Wait
        # for Mutter to report the offer before switching away to paste it.
        # The focus epoch proves the window never lost focus in between.
        runtime = Path(os.environ['XDG_RUNTIME_DIR'])
        trace = runtime / 'compositor.log'
        focus_state = runtime / 'foss-rdp-focus-state'
        focused = wait_for('viewer has compositor focus', lambda: (
            state if (state := contents(focus_state)).endswith(f' {viewer.pid}') else None))
        offset = trace.stat().st_size
        peer_command('remote', 'copy', 'focused-png')

        def published_without_refocus():
            if contents(focus_state) != focused:
                raise RuntimeError(f'{kind}: viewer lost focus before publishing PNG')
            with trace.open() as log:
                log.seek(offset)
                requests = log.read()
            # Require the PNG source's set_selection and Mutter's subsequent
            # MIME advertisement, not merely the client's write request.
            return re.search(
                r'wl_data_source#(\d+)\.offer\("image/png"\).*?'
                r'wl_data_device#\d+\.set_selection\(wl_data_source#\1,.*?'
                r'-> wl_data_offer#\d+\.offer\("image/png"\)',
                requests, re.DOTALL)

        wait_for(f'{kind} continuously focused PNG publication', published_without_refocus)
        switch(True)
        peer_command('local', 'paste', 'focused-png')
        print(f'{kind}: verified exact PNG delivered without refocusing viewer', flush=True)
    except Exception as error:
        print(f'::error title=GNOME {kind} viewer assertion::{error}', flush=True)
        for log in sorted(logs.iterdir()):
            print(f'--- {log.name} ---\n{contents(log)[-3000:]}', file=sys.stderr)
        # Preserve fixture failures even when the runner's log download fails.
        detail = '\n'.join(f'{log.name}: {contents(log)[-500:]}' for log in sorted(logs.iterdir()))
        detail = detail.replace('%', '%25').replace('\r', '%0D').replace('\n', '%0A')
        print(f'::error title=GNOME {kind} viewer processes::{detail}', flush=True)
        raise
    finally:
        for proc in reversed(processes):
            if proc.poll() is None:
                proc.send_signal(signal.SIGKILL)
            proc.wait()
        seat.call('Stop')


if __name__ == '__main__':
    if sys.argv[1] == '--peer':
        sys.exit(peer(Path(sys.argv[2])))
    with tempfile.TemporaryDirectory(prefix='foss-gnome-viewer-') as directory:
        run(Path(directory), *sys.argv[1:])
