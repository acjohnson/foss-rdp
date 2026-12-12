#!/usr/bin/env python3
"""Real Linux GTK wheel + production ViewerPage pan/zoom -> native FFI/TCP."""
import json
import os
from pathlib import Path
import queue
import re
import socket
import struct
import subprocess as S
import tempfile
import threading
import time
from av_stamp_proxy import StampProxy


def wait(check, seconds=15):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = check()
        if value:
            return value
        time.sleep(.05)
    raise AssertionError('Flutter scroll acceptance timed out')


class InputObserver(StampProxy):
    def __init__(self, port):
        self.wheels = []
        super().__init__(port)

    def copy(self, source, target, perturb):
        if perturb:
            return super().copy(source, target, False)
        try:
            while not self.closed.is_set():
                size = struct.unpack('!I', self.exact(source, 4))[0]
                assert 0 < size <= 16 * 1024 * 1024
                data = self.exact(source, size)
                message = json.loads(data)
                event = message.get('event', {})
                if message.get('type') == 'input' and event.get('type') == 'wheel':
                    self.wheels.append((event['dx'], event['dy']))
                target.sendall(struct.pack('!I', size) + data)
        except (EOFError, OSError):
            pass
        except Exception as error:
            self.errors.append(str(error))


def run():
    out = Path('client-reconnect-results/scroll')
    out.mkdir(parents=True, exist_ok=True)
    children, files = [], []
    proxy = None
    def launch(args, name, **kwargs):
        log = (out / (name + '.log')).open('w')
        files.append(log)
        process = S.Popen(args, stdout=log, stderr=S.STDOUT, **kwargs)
        children.append(process)
        return process
    try:
        displays = []
        for name in ('source', 'viewer'):
            read_fd, write_fd = os.pipe()
            launch(['Xvfb', '-displayfd', str(write_fd), '-screen', '0', '1000x800x24',
                    '-noreset', '-nolisten', 'tcp'], name, pass_fds=(write_fd,))
            os.close(write_fd)
            ready = queue.Queue()
            def display_ready(fd=read_fd):
                with os.fdopen(fd) as pipe:
                    ready.put(pipe.readline().strip())
            threading.Thread(target=display_ready, daemon=True).start()
            display = ready.get(timeout=10)
            assert display.isdigit()
            displays.append(':' + display)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        launch(['target/release/foss-rdp-server', '--host', '127.0.0.1', '--port', str(port),
                '--capture-backend', 'x11', '--no-input', '--no-audio'], 'server',
               env=dict(os.environ, DISPLAY=displays[0]))
        wait(lambda: 'listening on' in (out / 'server.log').read_text())
        proxy = InputObserver(port)
        with tempfile.TemporaryDirectory(prefix='frdp-scroll-') as temp:
            gate = Path(temp) / 'pan'
            env = dict(os.environ, DISPLAY=displays[1], GDK_BACKEND='x11', LIBGL_ALWAYS_SOFTWARE='1',
                       FOSS_RDP_PROBE_SCROLL='1', FOSS_RDP_PROBE_PORT=str(proxy.port),
                       FOSS_RDP_SCROLL_GATE=str(gate))
            viewer = launch([str(Path('flutter/build/linux/x64/release/bundle/foss_rdp_client').resolve())],
                            'flutter', env=env)
            def center():
                match = re.search(r'FRDP_SCROLL_READY (\{[^\n]+\})', (out / 'flutter.log').read_text())
                return json.loads(match[1]) if match else None
            point = wait(center)
            def tool(*args):
                return S.run(['xdotool', *map(str, args)], env=env, capture_output=True, text=True,
                             timeout=5, check=True).stdout.strip()
            window = wait(lambda: tool('search', '--onlyvisible', '--pid', viewer.pid).splitlines())[-1]
            tool('windowfocus', window)
            tool('mousemove', '--sync', '--window', window, round(point['x']), round(point['y']))
            for count, button in enumerate((4, 5, 6, 7), 1):
                tool('click', button)
                wait(lambda: len(proxy.wheels) >= count, 3)
            mouse = proxy.wheels[:]
            assert len(mouse) == 4, mouse
            assert [tuple((v > 0) - (v < 0) for v in pair) for pair in mouse] == [(0,-1),(0,1),(-1,0),(1,0)], mouse
            gate.touch()
            wait(lambda: 'FRDP_SCROLL_DONE' in (out / 'flutter.log').read_text())
            wait(lambda: viewer.poll() is not None)
            assert viewer.returncode == 0
            touchpad = proxy.wheels[4:]
            assert touchpad == [(0,-3),(0,3),(-3,0),(3,0),(-.25,.5)], touchpad
            assert not proxy.errors, proxy.errors
            report = {'gtk_mouse_axes': mouse, 'framework_touchpad_axes': touchpad,
                      'pinch_rotation_extra_wheels': 0}
            (out / 'acceptance.json').write_text(json.dumps(report, indent=2) + '\n')
            print('::notice::Flutter Linux scroll accepted ' + json.dumps(report, separators=(',', ':')))
    finally:
        if proxy:
            proxy.close()
        for child in reversed(children):
            child.terminate()
            try:
                child.wait(timeout=5)
            except S.TimeoutExpired:
                child.kill()
                child.wait(timeout=5)
        for stream in files:
            stream.close()


if __name__ == '__main__':
    try:
        run()
    except Exception as error:
        for log in Path('client-reconnect-results/scroll').glob('*.log'):
            print(log.name, log.read_text(errors='replace')[-1800:])
        print('::error::Flutter scroll acceptance failed: ' + str(error).replace('\n', '%0A'))
        raise
