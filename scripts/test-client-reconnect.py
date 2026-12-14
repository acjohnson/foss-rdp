#!/usr/bin/env python3
"""Actual Rust window and Flutter ViewerPage recover after a production server restart."""
import json
import os
from pathlib import Path
import queue
import re
import socket
import subprocess as S
import threading
import sys
import traceback
import time


def wait(check, seconds=20):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(.1)
    raise AssertionError('frontend reconnect condition timed out')


class BlipProxy:
    """Loopback forwarding with a controllable real TCP interruption."""
    def __init__(self, target_port):
        self.target_port = target_port
        self.lock = threading.Lock()
        self.sockets = []
        self.listener = socket.socket()
        self.listener.bind(('127.0.0.1', 0))
        self.port = self.listener.getsockname()[1]
        self.listener.listen()
        self.closed = threading.Event()
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while not self.closed.is_set():
            try:
                client, _ = self.listener.accept()
                server = socket.create_connection(('127.0.0.1', self.target_port), timeout=5)
                server.settimeout(None)
            except OSError:
                if not self.closed.is_set():
                    continue
                return
            with self.lock:
                self.sockets.extend((client, server))
            for source, target in ((client, server), (server, client)):
                threading.Thread(target=self.forward, args=(source, target), daemon=True).start()

    @staticmethod
    def forward(source, target):
        try:
            while data := source.recv(65536):
                target.sendall(data)
        except OSError:
            pass
        finally:
            for sock in (source, target):
                try:
                    sock.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
                sock.close()

    def blip(self):
        with self.lock:
            sockets, self.sockets = self.sockets, []
        for sock in sockets:
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            sock.close()

    def close(self):
        self.closed.set()
        self.listener.close()
        self.blip()


def run():
    retain = '--retain' in sys.argv[1:]
    out = Path('client-reconnect-results') / ('retained' if retain else 'restart')
    out.mkdir(exist_ok=True, parents=True)
    children, files, proxies = [], [], []
    def launch(args, name, **kwargs):
        log = (out / (name + '.log')).open('w')
        files.append(log)
        child = S.Popen(args, stdout=log, stderr=S.STDOUT, **kwargs)
        children.append(child)
        return child
    def stop(child):
        child.terminate()
        try:
            child.wait(timeout=5)
        except S.TimeoutExpired:
            child.kill()
            child.wait(timeout=5)
    try:
        displays = []
        for name in ('capture', 'viewer'):
            external = os.environ.get('FOSS_RDP_TEST_VIEWER_DISPLAY') if name == 'viewer' else None
            if external:
                assert re.fullmatch(r':\d+(?:\.\d+)?', external)
                assert external not in displays, 'capture and viewer displays must be isolated'
                displays.append(external)
                continue
            read_fd, write_fd = os.pipe()
            child = launch(['Xvfb', '-displayfd', str(write_fd), '-screen', '0', '640x480x24', '-noreset', '-nolisten', 'tcp'], name, pass_fds=(write_fd,))
            os.close(write_fd)
            ready = queue.Queue()
            def read_display(fd=read_fd):
                with os.fdopen(fd) as pipe:
                    ready.put(pipe.readline().strip())
            threading.Thread(target=read_display, daemon=True).start()
            display = ready.get(timeout=10)
            assert display.isdigit() and child.poll() is None
            displays.append(':' + display)
        source = dict(os.environ, DISPLAY=displays[0])
        viewer = dict(os.environ, DISPLAY=displays[1], GDK_BACKEND='x11', LIBGL_ALWAYS_SOFTWARE='1')
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        def server(name, color):
            S.run(['xsetroot', '-solid', color], env=source, check=True, timeout=5)
            args = ['target/release/foss-rdp-server', '--host', '127.0.0.1', '--port', str(port), '--capture-backend', 'x11', '--no-audio']
            if retain:
                args.extend(['--input-backend', 'x11'])
            else:
                args.append('--no-input')
            child = launch(args, name, env=source)
            wait(lambda: 'listening on' in (out / (name + '.log')).read_text())
            return child
        def tool(*args):
            return S.run(['xdotool', *args], env=viewer, capture_output=True, text=True, timeout=5)
        cli = None
        # Test-only launcher override allows the actual Darwin CLI under
        # Darling to reuse the same rendered-pixel/reconnect/input acceptance.
        frontends = os.environ.get('FOSS_RDP_TEST_FRONTENDS', 'rust,flutter').split(',')
        assert frontends and all(kind in ('rust', 'flutter') for kind in frontends)
        for kind in frontends:
            current = server(kind + '-server-1', '#2266aa')
            proxy = BlipProxy(port) if retain else None
            if proxy:
                proxies.append(proxy)
            connect_port = proxy.port if proxy else port
            if kind == 'rust':
                command = json.loads(os.environ.get('FOSS_RDP_TEST_RUST_COMMAND', '["target/release/foss-rdp-client"]'))
                assert isinstance(command, list) and command and all(isinstance(arg, str) for arg in command)
                args = command + ['--host', '127.0.0.1', '--port', str(connect_port)]
                if not retain:
                    args.append('--view-only')
                cli = launch(args, kind + '-viewer', env=viewer)
                wait(lambda: 'session connected generation 1' in (out / 'rust-viewer.log').read_text())
            else:
                cli = launch([str(Path('flutter/build/linux/x64/release/bundle/foss_rdp_client').resolve())], kind + '-viewer', env=dict(viewer, FOSS_RDP_PROBE_PORT=str(connect_port), FOSS_RDP_PROBE_RECONNECT='1'))
                wait(lambda: 'FRDP_PROBE_FIRST_IMAGE' in (out / 'flutter-viewer.log').read_text())
            if retain:
                if kind == 'rust':
                    window = wait(lambda: tool('search', '--name', 'foss-rdp.*127.0.0.1:' + str(connect_port)).stdout.strip().splitlines())[-1]
                else:
                    window = wait(lambda: tool('search', '--onlyvisible', '--pid', str(cli.pid)).stdout.strip().splitlines())[-1]
                # GTK's generated shell can exceed this 640x480 Xvfb screen;
                # its centered image would put fixed test coordinates in the
                # letterbox (correctly ignored by production pointer mapping).
                tool('windowsize', '--sync', window, '640', '480')
                tool('windowfocus', window)
                tool('mousemove', '--window', window, '20', '20')
                # Exercise production input initialization too, not video-only
                # resumption. The initial motion triggers backend approval.
                def input_ready():
                    # Repeat native motion while waiting for the resize/layout
                    # and approval worker, rather than depending on one frame.
                    tool('mousemove', '--window', window, '300', '240')
                    tool('mousemove', '--window', window, '310', '245')
                    return 'input backend ready' in (out / (kind + '-server-1.log')).read_text()
                wait(input_ready)
                tool('mousemove', '--window', window, '320', '250')
                proxy.blip()
                S.run(['xsetroot', '-solid', '#aa4422'], env=source, check=True, timeout=5)
            else:
                stop(current)
                time.sleep(1)
                assert cli.poll() is None, f'{kind} viewer exited on drop'
                current = server(kind + '-server-2', '#aa4422')
            if kind == 'rust':
                wait(lambda: 'session connected generation 2' in (out / 'rust-viewer.log').read_text())
                window = wait(lambda: tool('search', '--name', 'foss-rdp.*127.0.0.1:' + str(connect_port)).stdout.strip().splitlines())[-1]
                def new_pixels():
                    # Capture actual visible screen composition. AppKit-compatible
                    # runtimes may use a separate native layer window: reading only
                    # the titled window backing pixmap excludes its Metal surface.
                    # Source and viewer have distinct X displays, so the source's
                    # xsetroot cannot satisfy this rendered-pixel assertion.
                    pixels = S.run(['import', '-window', 'root', '-depth', '8', 'rgba:-'], env=viewer, capture_output=True, timeout=5, check=True).stdout
                    if len(pixels) != 640 * 480 * 4:
                        return False
                    pixel = pixels[(240 * 640 + 320) * 4:][:3]
                    return list(pixel) if len(pixel) == 3 and pixel[0] > 150 and pixel[2] < 80 else False
                try:
                    rgb = wait(new_pixels)
                except AssertionError:
                    # Preserve actual presentation evidence, including compatibility
                    # runtime window geometry; never substitute decoded memory.
                    S.run(['import', '-window', window, str((out / (kind + '-failed-window.png')).resolve())], env=viewer, timeout=5)
                    S.run(['import', '-window', 'root', str((out / (kind + '-failed-root.png')).resolve())], env=viewer, timeout=5)
                    for query in (('getwindowgeometry', '--shell', window), ('getwindowname', window)):
                        print('::error::Viewer presentation diagnostics ' + str(query) + ' ' + tool(*query).stdout.replace('\n', '%0A'), flush=True)
                    histogram = S.run(['convert', str((out / (kind + '-failed-window.png')).resolve()), '-format', '%c', 'histogram:info:-'], capture_output=True, text=True, timeout=5).stdout
                    print('::error::Viewer pixel histogram ' + histogram[:2500].replace('\n', '%0A'), flush=True)
                    import base64
                    thumbnail = S.run(['convert', str((out / (kind + '-failed-root.png')).resolve()), '-resize', '160x120', 'png:-'], capture_output=True, timeout=5).stdout
                    print('::notice title=viewer-root-thumbnail-png-base64::' + base64.b64encode(thumbnail).decode(), flush=True)
                    raise
                if not retain:
                    stop(current)
                    wait(lambda: 'reconnecting' in tool('getwindowname', window).stdout)
                # Hold across UI ticks; a synthetic press+release shorter than
                # one minifb update can be missed by its is_key_down polling.
                tool('keydown', '--window', window, 'ctrl+alt+shift+q')
                try:
                    cli.wait(timeout=5)
                    assert cli.returncode == 0
                finally:
                    # The Darwin runner deliberately reuses its native display
                    # between restart/retained cases. Never leave quit-chord keys held
                    # for the next actual viewer process.
                    tool('keyup', 'ctrl+alt+shift+q')
                print('::notice::Rust viewer reconnect accepted ' + json.dumps({'generation': 2, 'rendered_rgb': rgb, 'exit_during_retry': 'not_applicable' if retain else 'pass'}))
            else:
                cli.wait(timeout=25)
                assert cli.returncode == 0, (out / 'flutter-viewer.log').read_text()[-2500:]
                match = re.search(r'FRDP_CLIENT_TIMING_JSON (\{[^\n]+\})', (out / 'flutter-viewer.log').read_text())
                assert match, 'missing Flutter completion report'
                report = json.loads(match[1])
                assert report['native']['connection']['generation'] >= 2
                (out / 'flutter-reconnect.json').write_text(json.dumps(report, indent=2) + '\n')
                print('::notice::Flutter viewer reconnect accepted ' + json.dumps({'connection': report['native']['connection'], 'rendered_rgb': report['synthetic_ui_image_rgb']}))
                if not retain:
                    stop(current)
            if retain:
                log_path = out / (kind + '-server-1.log')
                wait(lambda: 'stream worker released' in log_path.read_text())
                log = log_path.read_text()
                assert log.count('stream started: display') == 1, 'capture selection repeated'
                assert log.count('input backend ready') == 1, 'control backend recreated'
                assert log.count('resumed retained capture/control session') == 1
                assert current.poll() is None, 'server restarted during retention acceptance'
                print('::notice::Retained consent resources accepted ' + json.dumps({'client': kind, 'capture_initializations': 1, 'control_initializations': 1, 'resumes': 1, 'explicit_close_cleanup': 'pass'}))
                stop(current)
                proxy.close()
    finally:
        for proxy in proxies:
            proxy.close()
        for child in reversed(children):
            stop(child)
        for file in files:
            file.close()


if __name__ == '__main__':
    try:
        run()
    except Exception as error:
        mode = 'retained' if '--retain' in sys.argv[1:] else 'restart'
        logs = '\n'.join(path.name + ': ' + path.read_text(errors='replace')[-700:] for path in (Path('client-reconnect-results') / mode).glob('*.log'))
        detail = (traceback.format_exc(limit=3)[:1500] + '\n' + logs[-2000:]).replace('%', '%25').replace('\n', '%0A').replace('\r', '%0D')
        print('::error::Viewer reconnect: ' + detail, flush=True)
        raise
