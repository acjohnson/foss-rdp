#!/usr/bin/env python3
"""Run a short sequential coded-size comparison under a 3840x2400 Xvfb."""
import argparse
import importlib.util
import json
from pathlib import Path
import re
import subprocess
import threading
import time


def load(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + '.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def run(server, output, x264_helper=None):
    measure = load('measure-stream')
    pipeline = load('pipeline-report')
    output.mkdir(parents=True, exist_ok=True)
    results = []
    sizes = [(None, (3456, 2160)), ('1920x1200', (1920, 1200))]
    for cap, expected in sizes[-1:] if x264_helper else sizes:
        name = cap or 'codec-limit'
        log_path = output / f'{name}.log'
        command = [str(server.resolve()), '--host', '127.0.0.1', '--port', '0',
                   '--capture-backend', 'x11', '--no-input', '--no-audio', '--fps', '60',
                   '--bitrate', '7000000']
        if x264_helper:
            command += ['--encoder', 'x264', '--x264-helper', str(x264_helper.resolve())]
        else:
            command += ['--encoder-threads', '2', '--encoder-slices', '2',
                        '--encoder-frame-skip', 'disabled']
        if cap:
            command += ['--max-video-size', cap]
        stop = threading.Event()
        paints = []
        errors = []

        def paint():
            colors = ['#202530', '#33445a', '#4f7351', '#7b5344']
            while not stop.is_set():
                try:
                    subprocess.run(['xsetroot', '-solid', colors[len(paints) % len(colors)]],
                                   check=True, timeout=2)
                except (OSError, subprocess.SubprocessError) as exc:
                    errors.append(str(exc))
                    return
                paints.append(time.monotonic())
                stop.wait(0.01)

        with log_path.open('w') as log:
            process = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT)
            animator = threading.Thread(target=paint)
            try:
                deadline = time.monotonic() + 10
                port = None
                while time.monotonic() < deadline and process.poll() is None:
                    ready = re.search(r'listening on 127\.0\.0\.1:(\d+)', log_path.read_text())
                    if ready:
                        port = int(ready[1])
                        break
                    time.sleep(0.05)
                if port is None:
                    raise RuntimeError(f'server did not start: {log_path.read_text()[-3000:]}')
                animator.start()
                delivery = measure.measure_connection('127.0.0.1', port, 0, 4, 0.5, 10)
                stages = pipeline.wait_for_summaries(log_path, 1)[0]
                actual = (delivery['stream']['width'], delivery['stream']['height'])
                if actual != expected or stages['source_size'] != [3840, 2400] or delivery['video_frames'] < 2:
                    raise RuntimeError(f'expected live resized stream {expected}, got {delivery}, {stages}')
                if x264_helper:
                    reconnect = measure.measure_connection('127.0.0.1', port, 0, 2, 0.5, 10)
                    if not delivery['first_frame_key'] or not reconnect['first_frame_key']:
                        raise RuntimeError('x264 must start and reconnect with a keyframe')
                    delivery['reconnect'] = reconnect
                if stages['scale_and_convert']['samples'] < 2:
                    raise RuntimeError(f'expected fused I420 preparation: {stages}')
            finally:
                stop.set()
                if animator.ident is not None:
                    animator.join(3)
                if process.poll() is None:
                    process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
        if errors or len(paints) < 2:
            raise RuntimeError(f'X11 workload did not advance: {errors}')
        result = {'profile': name, 'paint_updates': len(paints), 'delivery': delivery, 'stages': stages}
        results.append(result)
        print('::notice title=Oversized stream probe::' + json.dumps({
            'profile': name,
            'coded_size': actual,
            'receiver_fps': delivery['observed_fps'],
            'paint_updates': len(paints),
            **{key: stages[key] for key in ('capture_or_damage_poll', 'pixel_compare', 'scale_and_convert', 'codec_path', 'queue_reservation_wait')},
        }, separators=(',', ':')), flush=True)
    (output / 'report.json').write_text(json.dumps(results, indent=2) + '\n')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--server', type=Path, default=Path('target/release/foss-rdp-server'))
    parser.add_argument('--output', type=Path, default=Path('baseline-results/oversized'))
    parser.add_argument('--x264-helper', type=Path)
    args = parser.parse_args()
    run(args.server, args.output, args.x264_helper)
