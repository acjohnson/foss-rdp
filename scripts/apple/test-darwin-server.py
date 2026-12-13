#!/usr/bin/env python3
"""Actual Darwin CoreGraphics server -> real portal/PipeWire -> Linux FFI decode.

The compositor and portal are real. Chooser-free consent is confined to this
isolated test desktop; it is not evidence of Apple's TCC implementation.
"""
import ctypes as C
import json
import os
from pathlib import Path
import queue
import re
import signal
import socket as net
import struct
import subprocess as S
import sys
import tempfile
import threading
import time
import traceback


class Info(C.Structure):
    _fields_ = [('width', C.c_uint32), ('height', C.c_uint32), ('fps', C.c_uint32)]


class Frame(C.Structure):
    _fields_ = [('width', C.c_uint32), ('height', C.c_uint32),
                ('stride', C.c_size_t), ('length', C.c_size_t), ('data', C.POINTER(C.c_uint8))]


def wait(predicate, label, timeout=20):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        result = predicate()
        if result:
            return result
        time.sleep(.1)
    raise AssertionError('timed out: ' + label)


def check_pixels(frame, colors):
    assert frame.data, 'missing decoded pixel buffer'
    assert (frame.width, frame.height, frame.stride, frame.length) == (640, 480, 2560, 1228800)
    samples = []
    for (x, y), expected in zip(((160, 120), (480, 120), (160, 360), (480, 360)), colors):
        pixel = list(frame.data[y * frame.stride + x * 4:y * frame.stride + x * 4 + 4])
        assert pixel[3] == 255 and all(abs(a - b) <= 35 for a, b in zip(pixel[:3], expected)), (x, y, pixel, expected)
        samples.append(pixel)
    return samples


def run(output):
    output = Path(output).resolve()
    children, files, threads = [], [], []
    report = {'scope': 'actual x86_64 Darwin server under Linux compatibility runtime; not Apple TCC/ARM64 execution', 'passed': False}
    with tempfile.TemporaryDirectory(prefix='darwin-server-') as runtime:
        os.chmod(runtime, 0o700)
        env = dict(os.environ, XDG_RUNTIME_DIR=os.environ['XDG_RUNTIME_DIR'], XDG_CONFIG_HOME=runtime + '/config',
                   XDG_CURRENT_DESKTOP='sway', XDG_SESSION_TYPE='wayland', WLR_BACKENDS='headless',
                   WLR_HEADLESS_OUTPUTS='1', WLR_LIBINPUT_NO_DEVICES='1', WLR_RENDERER='pixman')

        def launch(name, command, environment=None):
            log = (output / ('server-capture-' + name + '.log')).open('w')
            files.append(log)
            child = S.Popen(command, env=environment or env, stdout=log, stderr=S.STDOUT, start_new_session=True)
            children.append(child)
            return child

        def stop(child):
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGTERM)
                try:
                    child.wait(timeout=8)
                except S.TimeoutExpired:
                    os.killpg(child.pid, signal.SIGKILL)
                    child.wait(timeout=5)

        def checked(command):
            return S.run(command, env=env, capture_output=True, text=True, check=True, timeout=15)

        def server(name, grant, backend='coregraphics', audio=False):
            command = ['darling', 'shell', '/Volumes/SystemRoot' + str(Path('target/x86_64-apple-darwin/release/foss-rdp-server').resolve()),
                       '--host', '127.0.0.1', '--port', '0', '--capture-backend', backend,
                       '--no-input', '--fps', '15']
            if not audio:
                command.append('--no-audio')
            if grant:
                command.append('--request-capture-permission')
            log = (output / ('server-capture-' + name + '.log')).open('w')
            files.append(log)
            child = S.Popen(command, env=env, stdout=S.PIPE, stderr=S.STDOUT, text=True, start_new_session=True)
            children.append(child)
            ready = queue.Queue()

            def reader():
                for line in child.stdout:
                    log.write(line)
                    log.flush()
                    match = re.search(r'listening on 127\.0\.0\.1:(\d+)', line)
                    if match:
                        ready.put(int(match[1]))
            thread = threading.Thread(target=reader, daemon=True)
            threads.append(thread)
            thread.start()
            def listening():
                if child.poll() is not None:
                    raise AssertionError('native server exited before listening: ' + name)
                try:
                    return ready.get_nowait()
                except queue.Empty:
                    return None
            return child, wait(listening, 'native server listening: ' + name, timeout=45)

        api = C.CDLL(str(Path('target/release/libfoss_rdp_ffi.so').resolve()))
        api.frdp_session_connect.argtypes = [C.c_char_p, C.c_uint16, C.c_uint32, C.POINTER(Info), C.POINTER(C.c_void_p)]
        api.frdp_session_connect.restype = C.c_void_p
        api.frdp_session_poll_frame.argtypes = [C.c_void_p, C.c_uint32, C.POINTER(C.POINTER(Frame)), C.POINTER(C.c_void_p)]
        api.frdp_session_poll_frame.restype = C.c_int32
        api.frdp_frame_free.argtypes = [C.POINTER(Frame)]
        api.frdp_string_free.argtypes = [C.c_void_p]
        api.frdp_session_disconnect.argtypes = [C.c_void_p]

        def connect(port, display=0):
            info, error = Info(), C.c_void_p()
            session = api.frdp_session_connect(b'127.0.0.1', port, display, C.byref(info), C.byref(error))
            message = C.string_at(error).decode(errors='replace') if error.value else ''
            if error.value:
                api.frdp_string_free(error)
            return session, info, message

        try:
            config = Path(env['XDG_CONFIG_HOME'])
            (config / 'xdg-desktop-portal').mkdir(parents=True)
            (config / 'xdg-desktop-portal/sway-portals.conf').write_text('[preferred]\ndefault=wlr\norg.freedesktop.impl.portal.ScreenCast=wlr\n')
            (config / 'xdg-desktop-portal-wlr').mkdir()
            (config / 'xdg-desktop-portal-wlr/config').write_text('[screencast]\nchooser_type=none\nmax_fps=15\n')
            sway = Path(runtime) / 'sway.conf'
            sway.write_text('xwayland disable\noutput HEADLESS-1 mode 640x480\noutput * bg #222222 solid_color\n')
            pipewire = launch('pipewire', ['pipewire'])
            wait(lambda: Path(env['XDG_RUNTIME_DIR'], 'pipewire-0').exists(), 'PipeWire socket')
            launch('wireplumber', ['wireplumber'])
            launch('sway', ['sway', '-c', str(sway)])
            socket = wait(lambda: next((p for p in Path(env['XDG_RUNTIME_DIR']).glob('wayland-*') if p.is_socket()), None), 'Wayland socket')
            env['WAYLAND_DISPLAY'] = socket.name
            checked(['dbus-update-activation-environment', 'XDG_RUNTIME_DIR', 'XDG_CONFIG_HOME', 'XDG_CURRENT_DESKTOP', 'WAYLAND_DISPLAY'])
            launch('portal-wlr', ['/usr/libexec/xdg-desktop-portal-wlr', '--replace'])
            launch('portal', ['/usr/libexec/xdg-desktop-portal', '--replace'])

            def portal_ready():
                try:
                    result = S.run(['gdbus', 'introspect', '--session', '--dest', 'org.freedesktop.portal.Desktop',
                                    '--object-path', '/org/freedesktop/portal/desktop'], env=env, capture_output=True, text=True, timeout=3)
                    return result.returncode == 0 and 'interface org.freedesktop.portal.ScreenCast' in result.stdout
                except S.TimeoutExpired:
                    return False
            wait(portal_ready, 'actual ScreenCast portal')
            background = launch('pattern', [str(output / 'wayland-capture-pattern')])
            wait(lambda: 'WAYLAND_CAPTURE_PATTERN_ANIMATING' in (output / 'server-capture-pattern.log').read_text(), 'real fullscreen source')
            assert background.poll() is None
            control = launch('host-control', [str(output / 'capture-host-probe')])
            assert control.wait(timeout=20) == 0, 'real host capture control failed'
            denied, port = server('denied', False)
            session, _, error = connect(port)
            if session:
                api.frdp_session_disconnect(session)
                raise AssertionError('unapproved native server unexpectedly streamed')
            assert 'permission' in error.lower() or 'screen recording' in error.lower(), error
            report['unapproved_capture'] = error
            stop(denied)
            granted, port = server('granted', True)
            cycles = []
            palette = ((255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 0))
            for cycle in range(3):
                if cycle:
                    stop(background)
                    name = 'pattern-' + str(cycle)
                    background = launch(name, [str(output / 'wayland-capture-pattern'), str(cycle)])
                    wait(lambda: 'WAYLAND_CAPTURE_PATTERN_PRESENTED' in (output / ('server-capture-' + name + '.log')).read_text(), 'new source phase presented')
                expected = palette[cycle:] + palette[:cycle]
                session, info, error = connect(port)
                assert session, error
                try:
                    assert (info.width, info.height, info.fps) == (640, 480, 15)
                    decoded = 0
                    for _ in range(20):
                        frame, error_ptr = C.POINTER(Frame)(), C.c_void_p()
                        code = api.frdp_session_poll_frame(session, 1000, C.byref(frame), C.byref(error_ptr))
                        try:
                            assert code in (0, 1), C.string_at(error_ptr) if error_ptr.value else code
                            if code == 0:
                                assert frame
                                samples = check_pixels(frame.contents, expected)
                                decoded += 1
                        finally:
                            if frame:
                                api.frdp_frame_free(frame)
                            if error_ptr.value:
                                api.frdp_string_free(error_ptr)
                        if decoded == 3:
                            break
                    assert decoded == 3, decoded
                    cycles.append({'cycle': cycle + 1, 'decoded_frames': decoded, 'quadrant_rgba': samples})
                finally:
                    api.frdp_session_disconnect(session)
                wait(lambda: (output / 'server-capture-granted.log').read_text().count('stream worker released active_stream_workers=0') >= cycle + 1, 'native capture worker cleanup')
            session, _, error = connect(port, 0xffffffff)
            if session:
                api.frdp_session_disconnect(session)
                raise AssertionError('invalid display index unexpectedly streamed')
            assert '4294967295' in error and 'unavailable' in error.lower(), error
            report['invalid_display'] = error
            wait(lambda: (output / 'server-capture-granted.log').read_text().count('stream worker released active_stream_workers=0') == 4, 'failed capture worker cleanup')
            # Exercise the real packaged ScreenCaptureKit failure path. Its
            # CGDisplayStream backend is disabled in this pinned compatibility
            # runtime; do not count this as positive SCK execution qualification.
            sck, sck_port = server('screenkit', True, 'screenkit')
            session, _, error = connect(sck_port)
            if session:
                api.frdp_session_disconnect(session)
                raise AssertionError('pinned disabled ScreenCaptureKit unexpectedly streamed')
            assert 'screencapturekit' in error.lower(), error
            report['screenkit_runtime_failure'] = error
            stop(sck)

            # Actual native system-audio negotiation. No replacement audio
            # source is installed: the pinned runtime's unsupported result is
            # evidence of a backend gap, not a successful audio stream.
            audio_server, audio_port = server('system-audio', True, audio=True)
            with net.create_connection(('127.0.0.1', audio_port), timeout=20) as peer:
                def send(message):
                    data = json.dumps(message).encode()
                    peer.sendall(struct.pack('!I', len(data)) + data)
                def exact(length):
                    chunks = bytearray()
                    while len(chunks) < length:
                        chunk = peer.recv(length - len(chunks))
                        assert chunk, 'native audio control connection closed'
                        chunks.extend(chunk)
                    return bytes(chunks)
                def receive():
                    length, = struct.unpack('!I', exact(4))
                    assert 0 < length <= 16 * 1024 * 1024
                    return json.loads(exact(length))
                send({'type': 'hello', 'version': 1, 'client_name': 'native-system-audio-boundary'})
                hello = receive()
                assert hello['type'] == 'hello', hello
                advertised = hello.get('audio')
                report['system_audio_runtime'] = {'advertised': advertised, 'positive_capture': False}
                if advertised:
                    send({'type': 'start_stream', 'display': 0})
                    assert receive()['type'] == 'stream_started'
                    send({'type': 'start_audio', 'format': advertised})
                    for _ in range(100):
                        message = receive()
                        if message['type'] == 'video_frame':
                            continue
                        assert message['type'] == 'audio_error', message
                        assert 'screencapturekit' in message['message'].lower(), message
                        report['system_audio_runtime']['unsupported_error'] = message['message']
                        break
                    else:
                        raise AssertionError('missing native audio result')
                send({'type': 'bye'})
            stop(audio_server)

            # Kill the genuine PipeWire source while an actual Darwin stream is
            # live. This tests source loss, NOT Apple's permission-revocation UI.
            session, _, error = connect(port)
            assert session, error
            try:
                stop(pipewire)
                lost = None
                for _ in range(15):
                    frame, error_ptr = C.POINTER(Frame)(), C.c_void_p()
                    code = api.frdp_session_poll_frame(session, 1000, C.byref(frame), C.byref(error_ptr))
                    try:
                        if code not in (0, 1):
                            lost = C.string_at(error_ptr).decode(errors='replace') if error_ptr.value else str(code)
                            break
                    finally:
                        if frame:
                            api.frdp_frame_free(frame)
                        if error_ptr.value:
                            api.frdp_string_free(error_ptr)
                assert lost and any(word in lost.lower() for word in ('stream', 'display', 'capture')), lost
                report['live_source_loss'] = lost
            finally:
                api.frdp_session_disconnect(session)
            wait(lambda: (output / 'server-capture-granted.log').read_text().count('stream worker released active_stream_workers=0') == 5, 'source loss worker cleanup')
            session, _, error = connect(port)
            if session:
                api.frdp_session_disconnect(session)
                raise AssertionError('dead source replayed cached desktop pixels')
            assert any(word in error.lower() for word in ('display', 'capture')), error
            report['dead_source_reopen_rejected'] = error
            wait(lambda: (output / 'server-capture-granted.log').read_text().count('stream worker released active_stream_workers=0') == 6, 'dead source startup cleanup')
            assert granted.poll() is None, 'server exited during repeated connections'
            report.update(passed=True, cycles=cycles, server_restart=False,
                          host_real_snapshots=3, released_stream_workers=6)
        finally:
            for child in reversed(children):
                stop(child)
            for thread in threads:
                thread.join(timeout=5)
            for file in files:
                file.close()
            (output / 'darwin-server-capture.json').write_text(json.dumps(report, indent=2) + '\n')
            if report['passed']:
                print('::notice::Actual Darwin server capture/encode -> Linux FFI decode passed ' + json.dumps(report), flush=True)
            for path in ([] if report['passed'] else sorted(output.glob('server-capture-*.log'))):
                print('::notice::' + path.name + ': ' + path.read_text(errors='replace')[-5000:].replace('%', '%25').replace('\n', '%0A').replace('\r', '%0D'), flush=True)


if __name__ == '__main__':
    try:
        run(sys.argv[1])
    except BaseException:
        print('::error::Darwin server capture gate: ' + traceback.format_exc().replace('%', '%25').replace('\n', '%0A').replace('\r', '%0D'), flush=True)
        raise
