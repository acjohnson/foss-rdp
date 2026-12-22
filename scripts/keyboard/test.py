#!/usr/bin/env python3
"""Short real Rust viewer -> TCP server -> Wayland wev keyboard acceptance.

Only an isolated disposable session may run this: local control approval is
stubbed there. No protocol messages or server injection APIs are used by the
keyboard driver. Source keys are native XTEST events into the real viewer.
"""
import ctypes as C
import json
import os
from pathlib import Path
import re
import select
import socket
import sys
import subprocess as S
import tempfile
import time

SOURCE = os.environ.get('KEYBOARD_SOURCE', 'x11')
assert SOURCE in ('x11', 'wayland')
RENDERER = os.environ.get('FOSS_RDP_RUST_RENDERER', 'software')
assert RENDERER in ('software', 'gl-rgba', 'gl-yuv')
OUT = Path('keyboard-results') / ('rust-' + SOURCE + (('-' + RENDERER) if RENDERER != 'software' else ''))
children = []
files = []


def wait(check, label, seconds=25):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(.05)
    raise AssertionError('timeout: ' + label)


def text(name):
    path = OUT / (name + '.log')
    return path.read_text(errors='replace') if path.exists() else ''


def launch(name, argv, env=None):
    log = (OUT / (name + '.log')).open('w')
    files.append(log)
    child = S.Popen(argv, stdout=log, stderr=S.STDOUT, env=env)
    children.append(child)
    return child


def checked(argv, **kw):
    return S.run(argv, check=True, text=True, capture_output=True, timeout=10, **kw).stdout


def keyboard_resource_log(transcript, resource_id):
    """Keep a single resource verbatim; do not deduplicate repeated events."""
    prefix = re.compile(r'\[\s*' + str(int(resource_id)) + r':\s*wl_keyboard\]')
    active = False
    lines = []
    for line in transcript.splitlines(keepends=True):
        if line.startswith('['):
            active = bool(prefix.match(line))
        if active:
            lines.append(line)
    return ''.join(lines)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / 'versions.txt').write_text(checked(['dpkg-query', '-W', 'budgie-desktop', 'labwc', 'libxkbcommon0']))
    runtime = tempfile.mkdtemp(prefix='keyboard-')
    os.chmod(runtime, 0o700)
    os.environ.update(XDG_RUNTIME_DIR=runtime, XDG_CONFIG_HOME=runtime + '/config',
                      XDG_CURRENT_DESKTOP='Budgie', XDG_SESSION_TYPE='wayland',
                      WLR_BACKENDS='headless', WLR_HEADLESS_OUTPUTS='1',
                      WLR_LIBINPUT_NO_DEVICES='1', WLR_RENDERER='pixman', XKB_DEFAULT_LAYOUT='us', XKB_DEFAULT_OPTIONS='foss:extended')
    config = Path(os.environ['XDG_CONFIG_HOME'])
    # No compositor shortcuts: this tests transport, not Budgie's reserved
    # global shortcuts. Disable only the settings bridge that would overwrite
    # this isolated config after its delayed autostart; session/panel stay real.
    autostart = config / 'autostart'
    autostart.mkdir(parents=True)
    (autostart / 'org.buddiesofbudgie.labwc-bridge.desktop').write_text('[Desktop Entry]\nType=Application\nHidden=true\n')
    lab = config / 'budgie-desktop/labwc'
    lab.mkdir(parents=True)
    (lab / 'rc.xml').write_text('<labwc_config><keyboard><keybind key="W-F24"><action name="None"/></keybind></keyboard></labwc_config>')
    portals = config / 'xdg-desktop-portal'
    portals.mkdir()
    (portals / 'budgie-portals.conf').write_text('[preferred]\ndefault=gtk\norg.freedesktop.impl.portal.ScreenCast=wlr\n')
    wlr = config / 'xdg-desktop-portal-wlr'
    wlr.mkdir()
    (wlr / 'config').write_text('[screencast]\nchooser_type=none\nmax_fps=10\n')
    fake = Path(runtime) / 'bin'
    fake.mkdir()
    (fake / 'zenity').write_text('#!/bin/sh\nexit 0\n')
    (fake / 'zenity').chmod(0o755)
    os.environ['PATH'] = str(fake) + ':' + os.environ['PATH']
    launch('pipewire', ['pipewire'])
    wait(lambda: Path(runtime, 'pipewire-0').exists(), 'PipeWire')
    launch('wireplumber', ['wireplumber'])
    launch('budgie', ['startbudgielabwc'])
    display = wait(lambda: next((p for p in Path(runtime).glob('wayland-*') if p.is_socket()), None), 'Budgie Wayland socket')
    os.environ['WAYLAND_DISPLAY'] = display.name
    checked(['dbus-update-activation-environment', 'WAYLAND_DISPLAY', 'XDG_CURRENT_DESKTOP', 'XDG_RUNTIME_DIR', 'XDG_CONFIG_HOME'])
    # Fail rather than silently calling a compositor-only run "Budgie".
    wait(lambda: S.run(['pgrep', '-x', 'budgie-panel'], capture_output=True).returncode == 0, 'full Budgie panel')
    wait(lambda: S.run(['pgrep', '-f', '/budgie-session-binary|^budgie-session'], capture_output=True).returncode == 0, 'Budgie session manager')
    clipboard_fixtures = os.environ.get('BUDGIE_CLIPBOARD_FIXTURES')
    if clipboard_fixtures:
        S.run(['bash', 'scripts/clipboard-ci/run-fixtures.sh', 'native', clipboard_fixtures],
              check=True, timeout=75)
        return
    # Budgie/WirePlumber can activate a portal before the compositor address
    # reaches D-Bus. Replace those early instances with the complete desktop
    # environment, then require the real ScreenCast interface before clients.
    launch('portal-wlr', ['/usr/libexec/xdg-desktop-portal-wlr', '--replace'])
    launch('portal', ['/usr/libexec/xdg-desktop-portal', '--replace'])
    def screencast_ready():
        try:
            response = S.run(['gdbus', 'introspect', '--session', '--dest',
                'org.freedesktop.portal.Desktop', '--object-path',
                '/org/freedesktop/portal/desktop'], capture_output=True, text=True, timeout=1)
            return response.returncode == 0 and 'interface org.freedesktop.portal.ScreenCast' in response.stdout
        except S.TimeoutExpired:
            return False
    wait(screencast_ready, 'initialized ScreenCast portal interface')
    native_driver('seat-keymap', dict(os.environ))  # keep headless seat keyboard alive
    launch('receiver', ['stdbuf', '-oL', '-eL', 'wev'])
    wait(lambda: 'configure' in text('receiver'), 'Wayland receiver window')
    launch('xvfb', ['Xvfb', ':91', '-screen', '0', '1280x720x24', '-noreset', '-nolisten', 'tcp'])
    viewer_env = dict(os.environ, DISPLAY=':91')
    viewer_env['WAYLAND_DISPLAY'] = '/nonexistent/foss-rdp-force-x11'
    wait(lambda: S.run(['xdpyinfo'], env=viewer_env, capture_output=True).returncode == 0, 'viewer X display')
    checked(['setxkbmap', '-layout', 'us', '-option', '', '-option', 'foss:extended'], env=viewer_env)
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = str(sock.getsockname()[1])
    launch('server', ['target/release/foss-rdp-server', '--host', '127.0.0.1', '--port', port,
                      '--capture-backend', 'wayland', '--no-audio'])
    wait(lambda: 'listening on' in text('server'), 'production server listen')
    source_driver = None
    if SOURCE == 'wayland':
        source_config = config / 'source-labwc'
        source_config.mkdir()
        (source_config / 'rc.xml').write_text('<labwc_config><keyboard><keybind key="W-F24"><action name="None"/></keybind></keyboard></labwc_config>')
        before = set(Path(runtime).glob('wayland-*'))
        launch('source-compositor', ['dbus-run-session', '--', 'labwc', '-C', str(source_config)])
        source_socket = wait(lambda: next((p for p in Path(runtime).glob('wayland-*') if p.is_socket() and p not in before), None), 'source Wayland socket')
        viewer_env = dict(os.environ, WAYLAND_DISPLAY=source_socket.name)
        viewer_env.pop('DISPLAY', None)
        source_driver = native_driver('source-keyboard', viewer_env)
    viewer = launch('viewer', ['target/release/foss-rdp-client', '--host', '127.0.0.1', '--port', port, '--max-fps', '10'], viewer_env)
    def input_ready():
        assert viewer.poll() is None, 'viewer exited before input readiness: ' + text('viewer')[-3500:]
        return 'input backend ready' in text('server')
    wait(input_ready, 'production Wayland input ready', 45)
    wait(lambda: 'session connected generation 1' in text('viewer'), 'actual viewer event loop ready')
    if SOURCE == 'wayland':
        assert 'RUST_WINDOW_BACKEND wayland' in text('viewer'), 'native Wayland window required; no XWayland fallback'
    if SOURCE == 'x11':
        checked(['xdotool', 'search', '--sync', '--name', 'foss-rdp', 'windowfocus'], env=viewer_env)
    checked(['wlrctl', 'toplevel', 'focus', 'app_id:wev'])
    time.sleep(.2)
    exercise(viewer_env, source_driver)
    if SOURCE == 'wayland' and RENDERER != 'software':
        import wayland_gl
        wayland_gl.run(sys.modules[__name__])


def native_driver(name, env):
    log = (OUT / (name + '.log')).open('w')
    files.append(log)
    child = S.Popen(['/opt/keyboard/driver'], stdin=S.PIPE, stdout=S.PIPE, stderr=log, text=True, env=env)
    children.append(child)
    assert select.select([child.stdout], [], [], 10)[0], name + ' did not initialize'
    line = child.stdout.readline().strip()
    assert line == 'READY', f'{name} failed: stdout={line!r}, exit={child.poll()}, stderr={text(name)}'
    return child


def exercise(env, source_driver):
    # wev requests another wl_keyboard on each seat capability update.
    # Creating the server's virtual pointer can therefore give this observer
    # multiple keyboard resources. Assert one concrete resource's full stream;
    # never deduplicate events (which would hide actual transport duplicates).
    resource = re.search(r'\[\s*(\d+):\s*wl_keyboard\] keymap:', text('receiver'))
    assert resource, 'receiver did not advertise its keyboard resource'
    def receiver_log():
        return keyboard_resource_log(text('receiver'), resource.group(1))
    # Independent XKB resolution gives expected physical remote keycodes.
    xkb = C.CDLL('libxkbcommon.so.0')
    xkb.xkb_context_new.restype = C.c_void_p
    xkb.xkb_keymap_new_from_names.argtypes = [C.c_void_p, C.c_void_p, C.c_int]
    xkb.xkb_keymap_new_from_names.restype = C.c_void_p
    xkb.xkb_keymap_key_get_syms_by_level.argtypes = [C.c_void_p, C.c_uint, C.c_uint, C.c_uint, C.POINTER(C.POINTER(C.c_uint))]
    ctx = xkb.xkb_context_new(0)
    keymap = xkb.xkb_keymap_new_from_names(ctx, None, 0)
    assert ctx and keymap
    codes = {}
    for level in range(4):
        for code in range(8, 256):
            syms = C.POINTER(C.c_uint)()
            count = xkb.xkb_keymap_key_get_syms_by_level(keymap, code, 0, level, C.byref(syms))
            for i in range(count):
                codes.setdefault(syms[i], code)
    if source_driver is None:
        x11 = C.CDLL('libX11.so.6')
        xtst = C.CDLL('libXtst.so.6')
        x11.XOpenDisplay.argtypes = [C.c_char_p]
        x11.XOpenDisplay.restype = C.c_void_p
        x11.XSync.argtypes = [C.c_void_p, C.c_int]
        xtst.XTestFakeKeyEvent.argtypes = [C.c_void_p, C.c_uint, C.c_int, C.c_ulong]
        display = x11.XOpenDisplay(env['DISPLAY'].encode())
        assert display
    def edge(code, down):
        if source_driver is None:
            assert xtst.XTestFakeKeyEvent(display, code, down, 0)
            x11.XSync(display, 0)
        else:
            source_driver.stdin.write(f'{code} {down}\n')
            source_driver.stdin.flush()
            assert select.select([source_driver.stdout], [], [], 3)[0], 'native driver stalled'
            assert source_driver.stdout.readline().strip() == 'OK'
    def observed():
        return [(int(code), int(down)) for code, down in re.findall(r'key: (\d+); state: ([01])[^\n]*\n[^\n]*sym:', receiver_log())]
    rows = re.findall(r'Key::(\w+) => (0x[0-9a-f]+)', Path('crates/client/src/input_map.rs').read_text())
    assert len(rows) == 106, f'update full keyboard contract: {len(rows)} mapped keys'
    results = []
    failures = []
    def save():
        (OUT / 'results.json').write_text(json.dumps({'source': SOURCE, 'renderer': RENDERER, 'passed': results, 'failures': failures}, indent=2))
    def case(name, sequence, modifier_mask=None, expected_sym=None, expected_events=None):
        start = len(observed())
        log_start = len(receiver_log())
        for code, down in sequence:
            edge(code, down)
        expected = sequence if expected_events is None else expected_events
        try:
            wait(lambda: len(observed()) >= start + len(expected), name, 2)
            actual = observed()[start:]
            assert actual == expected, f'expected {expected}, observed {actual}'
            if expected_sym is not None:
                symbols = [int(sym) for sym in re.findall(r'sym:\s+\S+\s+\((\d+)\)', receiver_log()[log_start:])]
                assert symbols == [expected_sym] * len(sequence), f'logical keysyms: {symbols}, expected {expected_sym}'
            if modifier_mask is not None:
                # Decode receiver-side effective modifier state, not merely
                # modifier keycodes: the wire mask itself can be wrong.
                mask = 0
                a_masks = []
                for match in re.finditer(r'depressed: ([0-9A-Fa-f]+)|key: (\d+); state: ([01])', receiver_log()[log_start:]):
                    depressed, key, down = match.groups()
                    if depressed is not None:
                        mask = int(depressed, 16)
                    elif int(key) == codes[0x61]:
                        a_masks.append(mask)
                expected_masks = modifier_mask if isinstance(modifier_mask, list) else [modifier_mask, modifier_mask]
                assert a_masks == expected_masks, f'A modifier masks: {a_masks}, expected {expected_masks}'
                wait(lambda: re.findall(r'depressed: ([0-9A-Fa-f]+)', receiver_log()[log_start:])[-1:] == ['00000000'], name + ' modifier release', 1)
            results.append({'key': name, 'result': 'pass', 'events': actual})
        except AssertionError as error:
            failures.append({'key': name, 'error': str(error), 'expected': expected, 'observed': observed()[start:]})
            if len(failures) == 1:
                print('::error::First failing receiver transcript ' + json.dumps(receiver_log()[log_start:log_start + 2800]), flush=True)
        save()
        time.sleep(.03)
    for name, sym in rows:
        code = codes.get(int(sym, 16))
        if code is None:
            failures.append({'key': name, 'error': 'absent from US XKB keymap'})
            continue
        sequence = [(code, 1), (code, 0)]
        if name in ('CapsLock', 'NumLock', 'ScrollLock'):
            sequence *= 2  # restore lock state before the next independent case
        case(name, sequence, expected_sym=None if name.startswith('NumPad') else int(sym, 16))
    for modifier in [0xffe1, 0xffe2, 0xffe3, 0xffe4, 0xffe9, 0xffea, 0xffeb, 0xffec]:
        m, a = codes[modifier], codes[0x61]
        case(f'modifier-{modifier:x}+A', [(m, 1), (a, 1), (a, 0), (m, 0)],
             modifier_mask={0xffe1: 1, 0xffe2: 1, 0xffe3: 4, 0xffe4: 4, 0xffe9: 8, 0xffea: 8, 0xffeb: 64, 0xffec: 64}[modifier])
    a, left, right = codes[0x61], codes[0xffe1], codes[0xffe2]
    ctrl, alt, m = codes[0xffe3], codes[0xffe9], codes[0x6d]
    case('both-shifts+A', [(left, 1), (right, 1), (left, 0), (a, 1), (a, 0), (right, 0)], modifier_mask=1)
    case('Ctrl+Shift+A', [(ctrl, 1), (left, 1), (a, 1), (a, 0), (left, 0), (ctrl, 0)], modifier_mask=5)
    case('release-modifier-before-key', [(ctrl, 1), (a, 1), (ctrl, 0), (a, 0)], modifier_mask=[4, 0])
    case('local-mute-shortcut', [(ctrl, 1), (alt, 1), (m, 1), (m, 0), (alt, 0), (ctrl, 0)],
         expected_events=[(ctrl, 1), (alt, 1), (alt, 0), (ctrl, 0)])
    # A burst shorter than a single 10fps video frame must preserve all taps.
    a = codes[0x61]
    case('20-fast-taps', [(a, down) for _ in range(20) for down in (1, 0)])
    save()
    # Escape was included above as an ordinary remote press/release, with
    # receiver keycode and logical keysym assertions. Quit is a distinct chord.
    edge(ctrl, 1)
    edge(alt, 1)
    edge(left, 1)
    edge(codes[0x71], 1)
    viewer = children[-1]
    viewer.wait(timeout=5)
    assert viewer.returncode == 0
    for code in [codes[0x71], left, alt, ctrl]:
        edge(code, 0)
    results.append({'key': 'Ctrl+Alt+Shift+Q', 'result': 'local-close-pass'})
    save()
    for failure in failures:
        print('KEYBOARD_FAILURE ' + json.dumps(failure), flush=True)
    assert not failures, f'{len(failures)} keyboard cases failed'
    print(f'::notice::Forky/Budgie real Rust viewer keyboard {SOURCE}: {len(results)} cases passed', flush=True)


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        print('::error::Keyboard infrastructure ' + SOURCE + ': ' + repr(error), flush=True)
        if text('server'):
            print('::error::Server infrastructure tail ' + SOURCE + ': ' + json.dumps(text('server')[-4500:]), flush=True)
        (OUT / 'processes.log').write_text(S.run(['ps', '-ef'], capture_output=True, text=True).stdout)
        raise
    finally:
        for child in reversed(children):
            child.terminate()
        for child in reversed(children):
            try:
                child.wait(timeout=3)
            except S.TimeoutExpired:
                child.kill()
        for log in files:
            log.close()
