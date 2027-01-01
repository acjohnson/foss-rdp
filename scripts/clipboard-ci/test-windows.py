"""Native clipboard peer for unpacked Windows release executables.

Windows shares one clipboard across the window station. Test each production
role against a TCP-only peer so the two endpoints cannot observe the same
clipboard and mistakenly pass without transferring anything.
"""
import argparse
import contextlib
import ctypes as C
from ctypes import wintypes as W
import json
import re
import socket
import struct
import subprocess
import time
from pathlib import Path
import zlib


U = C.WinDLL('user32', use_last_error=True)
K = C.WinDLL('kernel32', use_last_error=True)


def api(lib, name, result, *args):
    func = getattr(lib, name)
    func.restype, func.argtypes = result, args
    return func


HWND, HANDLE, UINT, BOOL = W.HWND, W.HANDLE, W.UINT, W.BOOL
create = api(U, 'CreateWindowExW', HWND, W.DWORD, W.LPCWSTR, W.LPCWSTR, W.DWORD,
             C.c_int, C.c_int, C.c_int, C.c_int, HWND, HANDLE, HANDLE, C.c_void_p)
destroy = api(U, 'DestroyWindow', BOOL, HWND)
open_clip = api(U, 'OpenClipboard', BOOL, HWND)
close_clip = api(U, 'CloseClipboard', BOOL)
empty = api(U, 'EmptyClipboard', BOOL)
register = api(U, 'RegisterClipboardFormatW', UINT, W.LPCWSTR)
get = api(U, 'GetClipboardData', HANDLE, UINT)
put = api(U, 'SetClipboardData', HANDLE, UINT, HANDLE)
alloc = api(K, 'GlobalAlloc', HANDLE, UINT, C.c_size_t)
free = api(K, 'GlobalFree', HANDLE, HANDLE)
lock = api(K, 'GlobalLock', C.c_void_p, HANDLE)
unlock = api(K, 'GlobalUnlock', BOOL, HANDLE)
size = api(K, 'GlobalSize', C.c_size_t, HANDLE)
PLAIN, DIB = 13, 17
HTML, PNG = register('HTML Format'), register('PNG')
# CloseClipboard reports this when the clipboard is no longer open to the
# calling thread -- Windows drops that state when the owning window goes away,
# which is what a peer process exiting looks like from here.
ERROR_CLIPBOARD_NOT_OPEN = 1418


def checked(value):
    if not value:
        raise C.WinError(C.get_last_error())
    return value


def wait(label, predicate, timeout=15):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        if result := predicate():
            return result
        time.sleep(.05)
    raise TimeoutError(label)


@contextlib.contextmanager
def clipboard(owner=None):
    wait('OpenClipboard', lambda: open_clip(owner), 2)
    try:
        yield
    finally:
        # A clipboard that went away under a reader is not this test's verdict:
        # whatever was read is already in hand, and raising here replaces the
        # real result with a Windows quirk.
        if not close_clip():
            error = C.get_last_error()
            if error != ERROR_CLIPBOARD_NOT_OPEN:
                raise C.WinError(error)


def copy(formats):
    owner = checked(create(0, 'STATIC', 'Clipboard CI peer', 0, 0, 0, 0, 0,
                           HWND(-3), None, None, None))
    try:
        with clipboard(owner):
            checked(empty())
            for fmt, data in formats.items():
                handle = checked(alloc(2, len(data)))
                try:
                    ptr = checked(lock(handle))
                    C.memmove(ptr, data, len(data))
                    unlock(handle)
                    checked(put(fmt, handle))
                    handle = None  # Windows now owns the allocation.
                finally:
                    if handle:
                        free(handle)
    finally:
        checked(destroy(owner))


def paste(formats):
    with clipboard():
        values = []
        for fmt in formats:
            handle = get(fmt)
            if not handle:
                return None
            ptr = checked(lock(handle))
            try:
                values.append(C.string_at(ptr, min(size(handle), 65536)))
            finally:
                unlock(handle)
        return values


def html_format(fragment):
    part = fragment.encode('utf-8')
    prefix = b'<html><body><!--StartFragment-->'
    suffix = b'<!--EndFragment--></body></html>'
    header = ('Version:1.0\r\nStartHTML:{:010d}\r\nEndHTML:{:010d}\r\n'
              'StartFragment:{:010d}\r\nEndFragment:{:010d}\r\n')
    start = len(header.format(0, 0, 0, 0))
    first = start + len(prefix)
    last = first + len(part)
    return header.format(start, last + len(suffix), first, last).encode() + prefix + part + suffix + b'\0'


def plain(text):
    return (text + '\0').encode('utf-16-le')


def copy_text(text, html):
    copy({PLAIN: plain(text), HTML: html_format(html)})


def has_text(text, html):
    # A peer holding the clipboard open past the open window is contention on a
    # shared station, not a verdict: report "not yet" and let the poller retry.
    try:
        values = paste([PLAIN, HTML])
    except TimeoutError:
        return False
    if not values or not values[0].startswith(plain(text)):
        return False
    payload = values[1]
    match = re.search(rb'StartFragment:(\d+)\r?\nEndFragment:(\d+)', payload)
    return match and payload[int(match[1]):int(match[2])] == html.encode()


OUT_TEXT = ('Native copy 📝 日本語', '<b>Native copy 📝 日本語</b>')
IN_TEXT = ('TCP paste 📝 café', '<i>TCP paste 📝 café</i>')
OUT_IMAGE = (3, 1, bytes([11, 23, 35, 255, 191, 32, 88, 127, 19, 120, 27, 0]))
IN_IMAGE = (1, 2, bytes([79, 180, 27, 51, 221, 12, 33, 0]))


def describe_text():
    """What text is on the clipboard right now, for a failure message.

    A bare "timed out" cannot distinguish "the peer never wrote anything" from
    "it wrote plain text without the HTML twin", and both need different fixes.
    """
    try:
        values = paste([PLAIN, HTML])
    except Exception as exc:
        return f'text unreadable ({exc})'
    if values is None:
        return 'no plain-text/HTML pair on the clipboard'
    text = values[0].decode('utf-16-le', 'replace').split('\0')[0][:60]
    html = re.search(rb'StartFragment:(\d+)\r?\nEndFragment:(\d+)', values[1])
    fragment = values[1][int(html[1]):int(html[2])].decode('utf-8', 'replace')[:60] if html else 'absent'
    return f'plain {text!r}, html fragment {fragment!r}'


def encode_png(image):
    width, height, rgba = image

    def chunk(kind, data):
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', zlib.crc32(kind + data))

    stride = width * 4
    scanlines = b''.join(b'\0' + rgba[i:i+stride] for i in range(0, len(rgba), stride))
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 6, 0, 0, 0))
            + chunk(b'IDAT', zlib.compress(scanlines)) + chunk(b'IEND', b''))


def has_image(image):
    try:
        values = paste([PNG, DIB])
    except TimeoutError:
        return False
    if not values or not values[0].startswith(encode_png(image)):
        return False
    width, height, rgba = image
    dib = values[1]
    # Check the Windows bitmap fallback independently of the registered PNG.
    if len(dib) < 124 or struct.unpack_from('<IiiHHI', dib) != (124, width, -height, 1, 32, 3):
        return False
    if struct.unpack_from('<IIII', dib, 40) != (0xff0000, 0xff00, 0xff, 0xff000000):
        return False
    bgra = b''.join(bytes([b, g, r, a]) for r, g, b, a in struct.iter_unpack('BBBB', rgba))
    return dib[124:124+len(bgra)] == bgra


class Wire:
    def __init__(self, sock):
        self.sock = sock
        sock.settimeout(15)
        self.stream = sock.makefile('rb')

    def send(self, kind, **values):
        packet = json.dumps(dict(type=kind, **values)).encode()
        self.sock.sendall(struct.pack('>I', len(packet)) + packet)

    def expect(self, kind):
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            header = self.stream.read(4)
            assert len(header) == 4, f'connection closed waiting for {kind}'
            length, = struct.unpack('>I', header)
            assert 0 < length <= 16 * 1024 * 1024
            message = json.loads(self.stream.read(length))
            if message['type'] == 'ping':
                self.send('pong', seq=message['seq'])
            elif message['type'] == 'error':
                raise AssertionError(message)
            elif message['type'] == kind:
                return message
        raise TimeoutError(kind)

    def send_image(self, image):
        data = encode_png(image)
        self.send('clipboard_image', transfer={'begin': {'id': 1, 'representations': [
            {'format': 'image/png', 'bytes': len(data)}]}})
        self.send('clipboard_image', transfer={'chunk': {'id': 1, 'format': 'image/png',
                                                          'offset': 0, 'bytes': list(data)}})
        self.send('clipboard_image', transfer={'finish': {'id': 1}})

    def expect_image(self, image):
        offer = self.expect('clipboard_image')['transfer']['begin']
        data = encode_png(image)
        assert offer['representations'] == [{'format': 'image/png', 'bytes': len(data)}], offer
        chunk = self.expect('clipboard_image')['transfer']['chunk']
        assert (chunk['id'], chunk['format'], chunk['offset']) == (offer['id'], 'image/png', 0)
        assert bytes(chunk['bytes']) == data
        assert self.expect('clipboard_image')['transfer']['finish']['id'] == offer['id']


def exercise(wire):
    time.sleep(1)  # Let the viewer sample the pre-connection baseline.
    copy_text(*OUT_TEXT)
    result = wire.expect('clipboard_update')
    assert (result['text'], result.get('html')) == OUT_TEXT, result
    wire.send('clipboard_update', text=IN_TEXT[0], html=IN_TEXT[1])
    wait('native HTML and Unicode fallback from TCP', lambda: has_text(*IN_TEXT))
    copy({PNG: encode_png(OUT_IMAGE)})
    wire.expect_image(OUT_IMAGE)
    wire.send_image(IN_IMAGE)
    wait('native PNG and DIBV5 fallback from TCP', lambda: has_image(IN_IMAGE))
    print('Verified bidirectional HTML, Unicode text, and PNG pixels plus DIBV5 fallback', flush=True)


@contextlib.contextmanager
def process(command, log):
    with log.open('wb') as output:
        proc = subprocess.Popen(command, stdout=output, stderr=subprocess.STDOUT)
        try:
            yield proc
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait(timeout=5)


def test_server(executable, log):
    with process([executable, '--listen', '127.0.0.1:0', '--no-input', '--no-audio', '--fps', '5'], log):
        port = wait('server listen port', lambda: re.search(r'listening on 127\.0\.0\.1:(\d+)',
                                                          log.read_text(errors='replace')))[1]
        with socket.create_connection(('127.0.0.1', int(port)), timeout=10) as sock:
            wire = Wire(sock)
            wire.send('hello', version=1, client_name='Windows clipboard fixture')
            assert wire.expect('hello').get('clipboard') == 'clipboard-text-v1'
            wire.send('start_stream', display=0)
            wire.expect('stream_started')
            wire.send('clipboard_consent', enabled=True, png=True)
            assert wire.expect('clipboard_consent') == dict(type='clipboard_consent', enabled=True, png=True)
            exercise(wire)
            wire.send('bye')


def connect_flutter(pid, port):
    # A real interaction with the shipped connection form, not a test Dart entry point.
    from pywinauto import Application, keyboard
    window = Application(backend='win32').connect(process=pid, timeout=15).top_window()
    window.wait('visible enabled', timeout=15)
    window.set_focus()
    keyboard.send_keys('{TAB}^a127.0.0.1{TAB}^a' + str(port) + '{ENTER}', pause=.12)


def test_viewer(executable, kind, log):
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        listener.listen(1)
        listener.settimeout(25)
        port = listener.getsockname()[1]
        args = [executable, f'127.0.0.1:{port}'] if kind == 'cli' else [executable]
        with process(args, log) as proc:
            if kind == 'flutter':
                connect_flutter(proc.pid, port)
            sock, _ = listener.accept()
            with sock:
                wire = Wire(sock)
                assert wire.expect('hello')['version'] == 1
                wire.send('hello', version=1, server_name='Clipboard CI', auth_required=False,
                          clipboard='clipboard-text-v1')
                wire.expect('start_stream')
                wire.send('stream_started', session_id='clipboard-ci', width=640, height=480, fps=10, codec='h264')
                assert wire.expect('clipboard_consent') == dict(type='clipboard_consent', enabled=True, png=True)
                wire.send('clipboard_consent', enabled=True, png=True)
                exercise(wire)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('role', choices=['server', 'cli', 'flutter'])
    parser.add_argument('executable', type=Path)
    parser.add_argument('log', type=Path)
    args = parser.parse_args()
    checked(HTML)
    checked(PNG)
    copy({PLAIN: plain('Windows pre-connection baseline')})
    try:
        if args.role == 'server':
            test_server(args.executable.resolve(), args.log)
        else:
            test_viewer(args.executable.resolve(), args.role, args.log)
    except Exception as exc:
        detail = str(exc) + '\n' + (args.log.read_text(errors='replace')[-2500:] if args.log.exists() else '')
        print('::error title=Windows clipboard ' + args.role + '::' + detail.replace('%', '%25')
              .replace('\r', '%0D').replace('\n', '%0A'), flush=True)
        raise
    finally:
        copy({})


if __name__ == '__main__':
    main()
