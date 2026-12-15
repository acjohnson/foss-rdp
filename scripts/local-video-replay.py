#!/usr/bin/env python3
"""Build and run the Linux H.264 replay smoke test entirely in Docker."""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import sys
import uuid

ROOT = Path(__file__).resolve().parents[1]
IMAGE = 'foss-rdp-local-replay:local'
PROFILES = ('fast-2t-2s', 'ultrafast')


def display_args(headless):
    if headless:
        return [], ['/opt/replay/headless']
    wayland = os.environ.get('WAYLAND_DISPLAY')
    runtime = os.environ.get('XDG_RUNTIME_DIR')
    if wayland and (runtime or Path(wayland).is_absolute()):
        endpoint = Path(runtime or '/') / wayland
        if endpoint.is_socket():
            return ['-v', f'{endpoint}:/tmp/replay-wayland:ro', '-e',
                    'WAYLAND_DISPLAY=/tmp/replay-wayland'], []
    display = os.environ.get('DISPLAY', '')
    match = re.fullmatch(r':(\d+)(?:\.\d+)?', display)
    if match:
        endpoint = Path(f'/tmp/.X11-unix/X{match[1]}')
        authority = Path(os.environ.get('XAUTHORITY') or Path.home() / '.Xauthority')
        if endpoint.is_socket() and authority.is_file():
            return ['-v', f'{endpoint}:{endpoint}:ro', '-v',
                    f'{authority.resolve()}:/tmp/replay-xauthority:ro', '-e',
                    f'DISPLAY={display}', '-e', 'XAUTHORITY=/tmp/replay-xauthority',
                    '--hostname', socket.gethostname()], []
    raise ValueError('No accessible local Wayland socket or authenticated X11 display. '
                     'Run this from your desktop session, or pass --headless for Xvfb.')


def gpu_args(headless, renderer):
    if headless or renderer == 'software':
        return []
    flags = []
    groups = set()
    for node in sorted(Path('/dev/dri').glob('renderD*')):
        if os.access(node, os.R_OK | os.W_OK):
            flags.extend(['--device', str(node)])
            groups.add(node.stat().st_gid)
    for group in sorted(groups):
        flags.extend(['--group-add', str(group)])
    return flags


def container_run(base, command, *, label, timeout, capture=False):
    name = f'foss-replay-{uuid.uuid4().hex[:12]}'
    print(f'Local replay: {label}', flush=True)
    try:
        return subprocess.run([*base[:2], '--name', name, *base[2:], *command],
                              text=True, stdout=subprocess.PIPE if capture else None,
                              timeout=timeout, check=True)
    except subprocess.TimeoutExpired as error:
        subprocess.run(['docker', 'rm', '-f', name], timeout=15, check=False,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        raise ValueError(f'{label} timed out after {timeout} seconds') from error


def live_replay(args, base, display, devices, output):
    # No ambient network for playback; only the live viewer can access the LAN.
    live_base = ['--network=host' if item == '--network=none' else item for item in base]
    viewer = ['-e', f'FOSS_RDP_RUST_RENDERER={args.renderer}', *display, *devices,
              IMAGE, '/opt/replay/view']
    print('The viewer records video locally from its first keyframe for up to 30 seconds. '
          'Use a non-sensitive page; follow the prompts in the window title.', flush=True)
    path = '/results/desktop.frdp'
    container_run(live_base, [*viewer, '--addr', args.record, '--record', path],
                  label='record interactive desktop', timeout=150)
    rows = []
    for mode, extra in (('decode-only', ['--replay-decode-only']), ('steady', []),
                        ('recorded-arrivals', ['--replay-arrivals'])):
        result = container_run(base, [*viewer, '--replay', path, *extra],
                               label=f'recorded desktop: {mode}', timeout=120, capture=True)
        print(result.stdout, end='', flush=True)
        rows.append(dict(read_timing(result.stdout), pass_name=mode))
    report = output / 'replay-results.json'
    report.write_text(json.dumps(rows, indent=2) + '\n', encoding='utf-8')
    print(f'Results saved in {report}', flush=True)
    if not args.no_watch:
        input('Press Enter to watch the recorded session again (video only), or Ctrl+C to exit: ')
        timing = ['--replay-arrivals'] if args.watch_cadence == 'arrivals' else []
        container_run(base, [*viewer, '--replay', path, *timing], label='watch recording', timeout=120)


def read_timing(stdout):
    timing = [json.loads(line.removeprefix('RUST_REPLAY_TIMING '))
              for line in stdout.splitlines() if line.startswith('RUST_REPLAY_TIMING ')]
    if len(timing) != 1:
        raise ValueError(f'Expected one replay report, got {len(timing)}.')
    return timing[0]


def run(args):
    if sys.platform != 'linux':
        raise ValueError('This launcher requires a Linux viewer host with local Docker.')
    if not shutil.which('docker'):
        raise ValueError('Docker is required. Rust, Cargo, and codec packages are installed inside the image.')
    flags, window_prefix = display_args(args.headless)
    devices = gpu_args(args.headless, args.renderer)
    if not args.headless and args.renderer != 'software' and not devices:
        print('No accessible DRM render node; EGL may use software rendering.', flush=True)
    output = args.output.resolve()
    if ':' in str(output):
        raise ValueError('The Docker output path cannot contain a colon.')
    output.mkdir(parents=True, exist_ok=True)
    if args.record:
        output = Path(tempfile.mkdtemp(prefix='desktop-', dir=output))
    subprocess.run(['docker', 'build', '-t', IMAGE, '-f',
                    str(ROOT / 'tools/local-replay/Dockerfile'), str(ROOT)], check=True)
    base = ['docker', 'run', '--rm', '--pull=never', '--network=none',
            '--cap-drop=ALL', '--security-opt=no-new-privileges',
            '--user', f'{os.getuid()}:{os.getgid()}', '-e', 'HOME=/tmp',
            '-v', f'{output}:/results', '-w', '/results']
    if args.record:
        live_replay(args, base, flags, devices, output)
        return
    container_run(base, ['-e', 'FOSS_RDP_REPLAY_DIR=/results/fixtures', IMAGE,
                         '/opt/replay/encode', 'encoder-report.json', '/opt/replay/x264-helper'],
                  label='generate fixtures', timeout=180)
    rows = []
    for profile in PROFILES:
        fixture = f'/results/fixtures/{args.fixture}-{profile}.frdp'
        for decode_only in (True, False):
            command = ['-e', f'FOSS_RDP_RUST_RENDERER={args.renderer}']
            if not decode_only:
                command += flags + devices
            command += [IMAGE, *([] if decode_only else window_prefix),
                        '/opt/replay/view', '--replay', fixture]
            if decode_only:
                command.append('--replay-decode-only')
            mode = "decode-only" if decode_only else "paced viewer"
            result = container_run(base, command, label=f"{profile} {mode}", timeout=60, capture=True)
            print(result.stdout, end='', flush=True)
            rows.append(dict(read_timing(result.stdout), profile=profile, fixture=args.fixture,
                             display_mode='headless-xvfb' if args.headless else 'desktop',
                             drm_render_nodes_passed=bool(devices) and not decode_only))
    report = output / 'replay-results.json'
    report.write_text(json.dumps(rows, indent=2) + '\n', encoding='utf-8')
    print(f'Encoder report, fixtures and replay results saved in {output}', flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=Path('baseline-results/local-replay'))
    parser.add_argument('--renderer', choices=('gl-yuv', 'gl-rgba', 'software'), default='gl-yuv')
    parser.add_argument('--fixture', choices=('scroll-text', 'moving-color-tiles'), default='scroll-text')
    parser.add_argument('--headless', action='store_true', help='Use container Xvfb, not your desktop (CI smoke test)')
    parser.add_argument('--record', metavar='HOST[:PORT]', help='Record 30 seconds of actual remote desktop video')
    parser.add_argument('--no-watch', action='store_true', help='Skip the final optional playback window')
    parser.add_argument('--watch-cadence', choices=('arrivals', 'steady'), default='arrivals')
    args = parser.parse_args()
    if args.record and args.headless:
        parser.error("--record requires a desktop window for interaction")
    try:
        run(args)
    except (KeyboardInterrupt, EOFError):
        parser.exit(1, "Local replay interrupted.\n")
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.exit(1, f'Local replay failed: {error}\n')


if __name__ == '__main__':
    main()
