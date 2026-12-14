#!/usr/bin/env python3
"""Two isolated X servers: synthetic capture -> actual native Flutter ViewerPage."""
import json
import os
from pathlib import Path
import queue
import re
import shutil
import subprocess
import threading
import sys
import argparse
import importlib.util


def line_with_timeout(pipe, timeout=15):
    lines = queue.Queue()
    threading.Thread(target=lambda: lines.put(pipe.readline()), daemon=True).start()
    return lines.get(timeout=timeout).strip()


def process_cpu_seconds(pid):
    fields = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf('SC_CLK_TCK')


def probe_failure(result, log_path):
    """Keep explicit Dart failures even when a large JSON report follows them."""
    marker = 'FRDP_CLIENT_TIMING_FAILURE'
    failure = result.stdout.find(marker)
    detail = (result.stdout[failure:] if failure >= 0 else result.stdout[-1800:])
    return (f'native Flutter probe failed: returncode={result.returncode}; '
            f'full output: {log_path}\n' + detail + '\n' + result.stderr[-1000:])


def run(load=False, target_fps=None, skip_build=False, encoder_preset="balanced", texture=False):
    # Linux-only execution dependency; diagnostic formatting is portable.
    import resource

    output = Path('client-timing-results')
    if texture:
        output /= 'texture'
    if target_fps:
        output /= f'refresh-{target_fps}' + ('-fast' if encoder_preset == 'fast' else '')
    output.mkdir(parents=True, exist_ok=True)
    processes = []
    streams = []
    reader_thread = None
    animation = None
    stop_animation = threading.Event()
    try:
        displays = []
        for name in ('source', 'viewer'):
            log = (output / f'{name}-xvfb.log').open('w')
            streams.append(log)
            process = subprocess.Popen(['Xvfb', '-displayfd', '1', '-screen', '0', '1280x720x24', '-noreset', '-nolisten', 'tcp'],
                                       stdout=subprocess.PIPE, stderr=log, text=True)
            processes.append(process)
            display = line_with_timeout(process.stdout)
            if not display.isdigit():
                raise RuntimeError('Xvfb did not report a display number')
            displays.append(':' + display)
        source_env = dict(os.environ, DISPLAY=displays[0])
        subprocess.run(['xsetroot', '-solid', '#2266aa'], env=source_env, check=True, timeout=10)
        server = subprocess.Popen(['target/release/foss-rdp-server', '--host', '127.0.0.1', '--port', '0',
                                   '--capture-backend', 'x11', '--no-input',
                                   '--fps', str(target_fps or 30), '--encoder-preset', encoder_preset], env=source_env,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        processes.append(server)
        ready = queue.Queue()
        log = (output / 'server.log').open('w')
        streams.append(log)

        def server_log():
            for line in server.stdout:
                log.write(line)
                log.flush()
                match = re.search(r'listening on 127\.0\.0\.1:(\d+)', line)
                if match:
                    ready.put(match[1])
        reader_thread = threading.Thread(target=server_log, daemon=True)
        reader_thread.start()
        port = ready.get(timeout=15)
        # This probe is built only AFTER the production bundle has been uploaded.
        # Never publish the diagnostic entrypoint as the real client.
        if not skip_build:
            with (output / 'probe-build.log').open('w') as build_log:
                built = subprocess.run(['flutter', 'build', 'linux', '--release', '--target=tool/client_timing_probe.dart',
                                ], cwd='flutter', check=False,
                               timeout=300, stdout=build_log, stderr=subprocess.STDOUT)
            if built.returncode:
                raise RuntimeError('Flutter probe build failed: ' + (output / 'probe-build.log').read_text(errors='replace')[-2500:])
        bundle = Path('flutter/build/linux/x64/release/bundle')
        shutil.copy2('target/release/libfoss_rdp_ffi.so', bundle / 'lib/libfoss_rdp_ffi.so')
        summaries = {}
        scenarios = ('idle', 'changing', 'cpu-contention', 'tiled-changing') if load else ('idle',)
        if target_fps:
            scenarios = ('tiled-changing',)
        for scenario in scenarios:
            stop_animation.clear()
            stress = []
            animation_errors = []
            tiled = None
            if scenario == 'tiled-changing':
                tiled_log = (output / 'tiled-workload.log').open('w')
                streams.append(tiled_log)
                command = ([sys.executable, 'scripts/high-refresh-workload.py',
                            '--fps', str(target_fps), '--report', str(output / 'source.json')]
                           if target_fps else [sys.executable, 'scripts/stability-workload.py',
                                               '--client-timing-marker'])
                tiled = subprocess.Popen(command, env=source_env,
                                         stdout=subprocess.PIPE, stderr=tiled_log, text=True)
                processes.append(tiled)
                if line_with_timeout(tiled.stdout) != 'workload ready':
                    raise RuntimeError('tiled workload did not become ready')
            if scenario in ('changing', 'cpu-contention'):
                def animate_inner():
                    color = 0
                    while not stop_animation.is_set():
                        subprocess.run(['xsetroot', '-solid', ('#2266aa', '#aa4422')[color % 2]],
                                       env=source_env, check=True, timeout=5)
                        color += 1
                        stop_animation.wait(1 / 30)
                def animate():
                    try:
                        animate_inner()
                    except Exception as error:
                        animation_errors.append(error)
                animation = threading.Thread(target=animate, daemon=True)
                animation.start()
            if scenario == 'cpu-contention':
                # Fixed count, not host CPU count: predictable bounded contention.
                for _ in range(2):
                    stress.append(subprocess.Popen([sys.executable, '-c',
                        'while True: sum(i*i for i in range(10000))']))
            try:
                server_cpu_before = process_cpu_seconds(server.pid) if target_fps else 0
                cpu_before = resource.getrusage(resource.RUSAGE_CHILDREN)
                result = subprocess.run([str((bundle / 'foss_rdp_client').resolve())],
                                        env=dict(os.environ, DISPLAY=displays[1], GDK_BACKEND='x11', LIBGL_ALWAYS_SOFTWARE='1',
                                                 FOSS_RDP_PROBE_TEXTURE='1' if texture else '0',
                                                 FOSS_RDP_PROBE_PORT=port, FOSS_RDP_PROBE_SECONDS='15' if load or target_fps else '0',
                                                 FOSS_RDP_PROBE_CHANGING='1' if scenario in ('changing', 'cpu-contention') else '0',
                                                 FOSS_RDP_PROBE_TILED='1' if tiled else '0'),
                                        capture_output=True, text=True, timeout=60)
                (output / f'{scenario}-viewer.log').write_text(result.stdout + result.stderr)
                if result.returncode:
                    print('=== Failed Flutter probe stdout ===', flush=True)
                    print(result.stdout, flush=True)
                    print('=== Failed Flutter probe stderr ===', flush=True)
                    print(result.stderr, flush=True)
                    raise RuntimeError(probe_failure(result, output / f'{scenario}-viewer.log'))
                match = re.search(r'FRDP_CLIENT_TIMING_JSON (\{[^\n]+\})', result.stdout)
                if not match:
                    raise RuntimeError('native Flutter probe returned no stage report')
                if tiled is not None and tiled.poll() is not None:
                    raise RuntimeError('tiled source exited before acceptance')
                if animation_errors:
                    raise RuntimeError('source animation failed: ' + str(animation_errors[0]))
                report = json.loads(match[1])
                if target_fps:
                    cpu_after = resource.getrusage(resource.RUSAGE_CHILDREN)
                    report['server_process_cpu_seconds'] = process_cpu_seconds(server.pid) - server_cpu_before
                    report['encoder_preset'] = encoder_preset
                    report['target_fps'] = target_fps
                    report['source'] = json.loads((output / 'source.json').read_text())
                    report['viewer_process_cpu_seconds'] = (
                        cpu_after.ru_utime + cpu_after.ru_stime -
                        cpu_before.ru_utime - cpu_before.ru_stime)
                if target_fps:
                    spec = importlib.util.spec_from_file_location(
                        'pipeline', Path(__file__).with_name('pipeline-report.py'))
                    pipeline = importlib.util.module_from_spec(spec)
                    spec.loader.exec_module(pipeline)
                    # Require viewer teardown before starting the next stream,
                    # so log order is an unambiguous association, not guesswork.
                    viewer_pipeline = pipeline.wait_for_summaries(output / 'server.log', 1)[0]
                    # Sequential same-source comparison: production CLI decoder
                    # without Flutter image creation/raster. Not an isolated codec
                    # benchmark; capture/encode/network and source still apply.
                    headless = subprocess.run([
                        'target/release/foss-rdp-client', f'127.0.0.1:{port}',
                        '--frames', '120'], capture_output=True, text=True, timeout=40)
                    (output / 'headless.log').write_text(headless.stdout + headless.stderr)
                    decoded = re.search(r'decoded 120/120 frames, .* in ([0-9.]+)s \(([0-9.]+) fps\)', headless.stdout)
                    if headless.returncode or not decoded:
                        raise RuntimeError('headless comparison failed: ' + headless.stdout[-1000:] + headless.stderr[-1000:])
                    report['headless'] = dict(decoded_frames=120, elapsed_seconds=float(decoded[1]),
                                              decoded_hz=float(decoded[2]))
                    headless_pipeline = pipeline.wait_for_summaries(output / 'server.log', 2)[1]
                    report['server_pipeline'] = dict(viewer=viewer_pipeline, headless=headless_pipeline)
                (output / f'{scenario}-client-timing.json').write_text(json.dumps(report, indent=2) + '\n')
                print('::notice::Client timing accepted ' + json.dumps({
                    'decoded': report['native']['decoded_frames'],
                    'polled': report['native']['polled_frames'],
                    'image_callbacks': report['dart_flutter']['image_callbacks'],
                    'raster_samples': report['dart_flutter']['viewer_active_flutter_raster']['samples'],
                    'synthetic_rgb': report['synthetic_ui_image_rgb'],
                }, separators=(',', ':')))
                summaries[scenario] = report
            finally:
                stop_animation.set()
                if tiled is not None:
                    tiled.terminate()
                    tiled.wait(timeout=10)
                    processes.remove(tiled)
                    tiled.stdout.close()
                if animation is not None:
                    animation.join(timeout=10)
                    animation = None
                for process in stress:
                    process.terminate()
                    process.wait(timeout=10)
        (output / 'load-summary.json').write_text(json.dumps(summaries, indent=2) + '\n')
    finally:
        stop_animation.set()
        if animation is not None:
            animation.join(timeout=10)
        for process in reversed(processes):
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
        if reader_thread is not None:
            reader_thread.join(timeout=5)
        for process in processes:
            if process.stdout is not None:
                process.stdout.close()
        for stream in streams:
            stream.close()


if __name__ == '__main__':
    try:
        parser = argparse.ArgumentParser()
        parser.add_argument('--texture', action='store_true')
        parser.add_argument('--load', action='store_true')
        parser.add_argument('--target-fps', type=int, choices=(60, 90, 120))
        parser.add_argument('--skip-build', action='store_true',
                            help='reuse the already built diagnostic viewer only')
        parser.add_argument('--encoder-preset', choices=('balanced', 'fast'), default='balanced')
        args = parser.parse_args()
        run(args.load, args.target_fps, args.skip_build, args.encoder_preset, args.texture)
    except Exception as error:
        detail = str(error)[-3000:].replace('%', '%25').replace('\r', '%0D').replace('\n', '%0A')
        print('::error::Client timing gate: ' + detail, flush=True)
        raise
