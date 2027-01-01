"""Pair production Windows binaries with distinct window-station clipboards."""
import ctypes as C
import importlib.util
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import uuid


spec = importlib.util.spec_from_file_location('native_clipboard', Path(__file__).with_name('test-windows.py'))
clip = importlib.util.module_from_spec(spec)
spec.loader.exec_module(clip)


def write_marker(directory, name):
    temporary = directory / (name + '.tmp')
    temporary.write_text('done')
    temporary.replace(directory / name)


def check_marker(directory, name, timeout=25):
    clip.wait(name, lambda: (directory / name).is_file(), timeout)


def pasted(label, predicate, timeout=25):
    """Wait for the clipboard to show the peer's copy, or say what it does show.

    A bare timeout cannot distinguish "nothing was delivered" from "plain text
    arrived without its HTML twin", and those point at different ends.
    """
    try:
        clip.wait(label, predicate, timeout)
    except TimeoutError:
        raise AssertionError(f'{label}: clipboard holds {clip.describe_text()}') from None


def station():
    get_station = clip.api(clip.U, 'GetProcessWindowStation', clip.HANDLE)
    get_name = clip.api(clip.U, 'GetUserObjectInformationW', clip.BOOL,
                        clip.HANDLE, C.c_int, C.c_void_p, clip.W.DWORD, C.c_void_p)
    buffer = C.create_unicode_buffer(256)
    clip.checked(get_name(get_station(), 2, buffer, C.sizeof(buffer), None))
    return buffer.value


def viewer_peer(directory, kind, executable, port, expected_station):
    assert station().lower() == expected_station.lower(), station()
    clip.copy({clip.PLAIN: clip.plain('isolated viewer baseline')})
    write_marker(directory, 'viewer-baseline')
    check_marker(directory, 'server-baseline-verified')
    endpoint = f'127.0.0.1:{port}'
    args = [executable, endpoint] if kind == 'cli' else [executable, '--connect', endpoint]
    with clip.process(args, directory / 'viewer.log') as proc:
        check_marker(directory, 'stream-ready')
        assert proc.poll() is None, 'viewer exited after stream start'
        check_marker(directory, 'server-html-ready')
        pasted('viewer pasted server HTML and Unicode', lambda: clip.has_text(*clip.IN_TEXT))
        clip.copy_text(*clip.OUT_TEXT)
        check_marker(directory, 'viewer-html-verified')
        check_marker(directory, 'server-png-ready')
        pasted('viewer pasted server PNG and DIBV5', lambda: clip.has_image(clip.IN_IMAGE))
        clip.copy({clip.PNG: clip.encode_png(clip.OUT_IMAGE)})
        check_marker(directory, 'viewer-png-verified')


def verify_pair(directory, server, kind, viewer):
    import win32con
    import win32event
    import win32process

    # Put only the viewer on the noninteractive station. Desktop duplication
    # stays on the hosted runner's interactive station, where DXGI works.
    host_station = station()
    isolated = 'FossClipboard-' + uuid.uuid4().hex
    workstation = clip.api(clip.U, 'CreateWindowStationW', clip.HANDLE,
                           clip.W.LPCWSTR, clip.UINT, clip.W.DWORD, C.c_void_p)
    desktop = clip.api(clip.U, 'CreateDesktopW', clip.HANDLE, clip.W.LPCWSTR,
                       clip.W.LPCWSTR, C.c_void_p, clip.W.DWORD, clip.W.DWORD, C.c_void_p)
    change = clip.api(clip.U, 'SetProcessWindowStation', clip.BOOL, clip.HANDLE)
    current = clip.api(clip.U, 'GetProcessWindowStation', clip.HANDLE)()
    close_station = clip.api(clip.U, 'CloseWindowStation', clip.BOOL, clip.HANDLE)
    close_desktop = clip.api(clip.U, 'CloseDesktop', clip.BOOL, clip.HANDLE)
    handle = clip.checked(workstation(isolated, 0, 0x10000000, None))  # GENERIC_ALL
    desk = None
    try:
        clip.checked(change(handle))
        try:
            desk = clip.checked(desktop('Default', None, None, 0, 0x10000000, None))
        finally:
            clip.checked(change(current))
        assert station() == host_station
        clip.copy({clip.PLAIN: clip.plain('interactive server baseline')})
        with clip.process([server, '--listen', '127.0.0.1:0', '--no-input', '--no-audio', '--fps', '5'],
                          directory / 'server.log'):
            port = clip.wait('production server listening', lambda: re.search(
                r'listening on 127\.0\.0\.1:(\d+)', (directory / 'server.log').read_text(errors='replace')))[1]
            cmd = subprocess.list2cmdline([sys.executable, str(Path(__file__).resolve()), '--peer',
                                           str(directory), kind, viewer, port, isolated])
            startup = win32process.STARTUPINFO()
            startup.lpDesktop = isolated + r'\Default'
            proc, thread, _, _ = win32process.CreateProcess(
                sys.executable, cmd, None, None, False, win32con.CREATE_NO_WINDOW,
                None, None, startup)
            thread.Close()
            try:
                check_marker(directory, 'viewer-baseline')
                value = clip.paste([clip.PLAIN])
                assert value and value[0].startswith(clip.plain('interactive server baseline')), (
                    'viewer and server clipboards were not isolated')
                write_marker(directory, 'server-baseline-verified')
                clip.wait('viewer connected to production DXGI stream', lambda: 'stream started:' in
                          (directory / 'server.log').read_text(errors='replace'), 35)
                write_marker(directory, 'stream-ready')
                time.sleep(1)
                clip.copy_text(*clip.IN_TEXT)
                write_marker(directory, 'server-html-ready')
                pasted('server pasted viewer HTML and Unicode', lambda: clip.has_text(*clip.OUT_TEXT))
                write_marker(directory, 'viewer-html-verified')
                clip.copy({clip.PNG: clip.encode_png(clip.IN_IMAGE)})
                write_marker(directory, 'server-png-ready')
                pasted('server pasted viewer PNG and DIBV5', lambda: clip.has_image(clip.OUT_IMAGE))
                write_marker(directory, 'viewer-png-verified')
                assert win32event.WaitForSingleObject(proc, 8000) == win32event.WAIT_OBJECT_0
                assert win32process.GetExitCodeProcess(proc) == 0, 'viewer peer failed'
            finally:
                if win32process.GetExitCodeProcess(proc) == win32con.STILL_ACTIVE:
                    # The clipboard peer has bounded waits and owns viewer cleanup.
                    win32event.WaitForSingleObject(proc, 30000)
                proc.Close()
    finally:
        if desk:
            close_desktop(desk)
        close_station(handle)
        clip.copy({})


def main():
    _, *args = sys.argv
    if args[0] == '--peer':
        directory = Path(args[1])
        try:
            viewer_peer(directory, *args[2:])
        except Exception:
            import traceback
            (directory / 'peer.log').write_text(traceback.format_exc())
            raise
        return
    server, kind, viewer = args
    with tempfile.TemporaryDirectory(prefix='foss-windows-clipboard-') as work:
        directory = Path(work)
        try:
            verify_pair(directory, str(Path(server).resolve()), kind, str(Path(viewer).resolve()))
            print(f'{kind}: production Windows server/viewer passed on separate clipboards', flush=True)
        except Exception as exc:
            detail = '\n'.join(f'{p.name}: {p.read_text(errors="replace")[-900:]}'
                               for p in directory.glob('*.log'))
            message = (str(exc) + '\n' + detail).replace('%', '%25').replace('\r', '%0D').replace('\n', '%0A')
            print(f'::error title=Windows production pairing {kind}::{message}', flush=True)
            raise


if __name__ == '__main__':
    main()
