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


def line_with_timeout(pipe, timeout=15):
    lines = queue.Queue()
    threading.Thread(target=lambda: lines.put(pipe.readline()), daemon=True).start()
    return lines.get(timeout=timeout).strip()


def run():
    output = Path('client-timing-results')
    output.mkdir(exist_ok=True)
    processes = []
    streams = []
    reader_thread = None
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
                                   '--capture-backend', 'x11', '--no-input'], env=source_env,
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
        with (output / 'probe-build.log').open('w') as build_log:
            built = subprocess.run(['flutter', 'build', 'linux', '--release', '--target=tool/client_timing_probe.dart',
                            '--dart-define=FOSS_RDP_PROBE_PORT=' + port], cwd='flutter', check=False,
                           timeout=300, stdout=build_log, stderr=subprocess.STDOUT)
        if built.returncode:
            raise RuntimeError('Flutter probe build failed: ' + (output / 'probe-build.log').read_text(errors='replace')[-2500:])
        bundle = Path('flutter/build/linux/x64/release/bundle')
        shutil.copy2('target/release/libfoss_rdp_ffi.so', bundle / 'lib/libfoss_rdp_ffi.so')
        result = subprocess.run([str((bundle / 'foss_rdp_client').resolve())],
                                env=dict(os.environ, DISPLAY=displays[1], GDK_BACKEND='x11', LIBGL_ALWAYS_SOFTWARE='1'),
                                capture_output=True, text=True, timeout=40)
        (output / 'viewer.log').write_text(result.stdout + result.stderr)
        if result.returncode:
            raise RuntimeError('native Flutter probe failed: ' + (result.stdout + result.stderr)[-2500:])
        match = re.search(r'FRDP_CLIENT_TIMING_JSON (\{[^\n]+\})', result.stdout)
        if not match:
            raise RuntimeError('native Flutter probe returned no stage report')
        report = json.loads(match[1])
        (output / 'client-timing.json').write_text(json.dumps(report, indent=2) + '\n')
        print('::notice::Client timing accepted ' + json.dumps({
            'decoded': report['native']['decoded_frames'],
            'polled': report['native']['polled_frames'],
            'image_callbacks': report['dart_flutter']['image_callbacks'],
            'raster_samples': report['dart_flutter']['viewer_active_flutter_raster']['samples'],
            'synthetic_rgb': report['synthetic_ui_image_rgb'],
        }, separators=(',', ':')))
    finally:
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
        run()
    except Exception as error:
        detail = str(error)[-3000:].replace('%', '%25').replace('\r', '%0D').replace('\n', '%0A')
        print('::error::Client timing gate: ' + detail, flush=True)
        raise
