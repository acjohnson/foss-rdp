#!/usr/bin/env python3
"""Actual Rust software/GL windows, software decoding, sequential live sessions.

No identical-frame A/B or physical scanout claim. The finite GL fixture remains
available separately for identical access-unit comparisons.
"""
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess as S
import sys
import time

spec = importlib.util.spec_from_file_location('reconnect', Path(__file__).with_name('test-client-reconnect.py'))
helpers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helpers)


def cpu(pid):
    fields = Path(f'/proc/{pid}/stat').read_text().rsplit(')', 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf('SC_CLK_TCK')


def run(target_fps=120, usage='camera', threads='auto', output=None, modes=None, slices="single", frame_skip="enabled", notice=True, bitrate=8_000_000, pacing="target"):
    root = Path(output) if output is not None else Path('rust-viewer-results')
    root.mkdir(exist_ok=True, parents=True)
    children, files, results = [], [], []
    def launch(args, path, env=None, **kwargs):
        log = path.open('w')
        files.append(log)
        child = S.Popen(args, env=env, stdout=log, stderr=S.STDOUT, **kwargs)
        children.append(child)
        return child
    def tool(env, *args):
        return S.run(['xdotool', *args], env=env, check=True, capture_output=True, text=True, timeout=5).stdout.strip()
    def stop(child):
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=5)
            except S.TimeoutExpired:
                child.kill()
                child.wait(timeout=5)
    try:
        displays = []
        for name in ('source', 'viewer'):
            read, write = os.pipe()
            process = launch(['Xvfb', '-displayfd', str(write), '-screen', '0', '1280x720x24', '-noreset', '-nolisten', 'tcp'], root / (name + '.log'), pass_fds=(write,))
            os.close(write)
            import queue
            import threading
            ready = queue.Queue()
            def read_display(fd=read):
                with os.fdopen(fd) as stream:
                    ready.put(stream.readline().strip())
            threading.Thread(target=read_display, daemon=True).start()
            display = ready.get(timeout=10)
            assert display.isdigit() and process.poll() is None
            displays.append(':' + display)
        source_env = dict(os.environ, DISPLAY=displays[0])
        viewer_env = dict(os.environ, DISPLAY=displays[1], WAYLAND_DISPLAY='', LIBGL_ALWAYS_SOFTWARE='1')
        for mode in (modes or ('software', 'gl-rgba', 'gl-yuv')):
            out = root / mode
            out.mkdir(exist_ok=True)
            workload = launch([sys.executable, 'scripts/high-refresh-workload.py', '--fps', str(target_fps), '--orientation-markers', '--report', str(out / 'source.json')], out / 'workload.log', source_env)
            helpers.wait(lambda: 'workload ready' in (out / 'workload.log').read_text())
            server = launch(['target/release/foss-rdp-server', '--host', '127.0.0.1', '--port', '0', '--capture-backend', 'x11', '--no-input', '--no-audio', '--fps', str(target_fps), '--encoder-usage', usage, '--encoder-threads', threads, '--encoder-slices', slices, '--encoder-frame-skip', frame_skip, '--bitrate', str(bitrate)], out / 'server.log', source_env)
            match = helpers.wait(lambda: re.search(r'listening on 127\.0\.0\.1:(\d+)', (out / 'server.log').read_text()))
            viewer = launch(['target/release/foss-rdp-client', '--host', '127.0.0.1', '--port', match[1], '--view-only'], out / 'viewer.log', dict(viewer_env, FOSS_RDP_RUST_RENDERER=mode, FOSS_RDP_RUST_PACING=pacing))
            window = helpers.wait(lambda: S.run(['xdotool', 'search', '--name', 'foss-rdp.*127.0.0.1:' + match[1]], env=viewer_env, capture_output=True, text=True, timeout=5).stdout.strip().splitlines())[-1]
            tool(viewer_env, 'windowmove', window, '0', '0')
            tool(viewer_env, 'windowfocus', window)
            before, server_before, started = cpu(viewer.pid), cpu(server.pid), time.monotonic()
            time.sleep(15)
            assert viewer.poll() is None, (out / 'viewer.log').read_text()[-3000:]
            elapsed = time.monotonic() - started
            viewer_cpu, server_cpu = cpu(viewer.pid)-before, cpu(server.pid)-server_before
            pixels = S.run(['import', '-window', 'root', '-depth', '8', 'rgba:-'], env=viewer_env, capture_output=True, timeout=5, check=True).stdout
            assert len(pixels) == 1280*720*4
            expected = [(100, 100, [34, 102, 170]), (1180, 100, [170, 68, 34]), (100, 620, [34, 170, 102]), (1180, 620, [170, 34, 170])]
            observed = []
            for x, y, color in expected:
                rgb = list(pixels[(y*1280+x)*4:][:3])
                assert all(abs(a-b) <= 12 for a, b in zip(rgb, color)), (mode, x, y, rgb, color)
                observed.append(rgb)
            S.run(['import', '-window', 'root', str((out / 'composited.png').resolve())], env=viewer_env, timeout=5, check=True)
            # External window resize exercises EGL's live viewport and minifb's
            # event pump without changing remote pointer normalization.
            tool(viewer_env, 'windowsize', '--sync', window, '960', '540')
            time.sleep(1)
            resized = S.run(['import', '-window', 'root', '-depth', '8', 'rgba:-'], env=viewer_env, capture_output=True, timeout=5, check=True).stdout
            for x, y, color in expected:
                offset = ((y*3//4)*1280+x*3//4)*4
                rgb = list(resized[offset:offset+3])
                assert all(abs(a-b) <= 12 for a, b in zip(rgb, color)), ('resize', mode, rgb, color)
            tool(viewer_env, 'windowsize', '--sync', window, '1280', '720')
            tool(viewer_env, 'keydown', '--window', window, 'ctrl+alt+shift+q')
            try:
                viewer.wait(timeout=8)
            finally:
                tool(viewer_env, 'keyup', 'ctrl+alt+shift+q')
            assert viewer.returncode == 0, (out / 'viewer.log').read_text()[-3000:]
            timing = re.search(r'RUST_VIEWER_TIMING (\{[^\n]+\})', (out / 'viewer.log').read_text())
            assert timing, 'missing explicit viewer cleanup/timing report'
            report = json.loads(timing[1])
            assert report['backend'] == mode and report['unique_frames'] >= 30
            assert report['native']['decode_errors'] == 0
            report.update(viewer_cpu_core_equivalents=viewer_cpu/elapsed, server_cpu_core_equivalents=server_cpu/elapsed, cpu_sample_seconds=elapsed, composited_marker_rgb=observed, source=json.loads((out / 'source.json').read_text()))
            report['unique_frame_consumption_hz'] = report['unique_frames']/report['elapsed_seconds']
            pipeline_spec=importlib.util.spec_from_file_location('pipeline',Path(__file__).with_name('pipeline-report.py'))
            pipeline=importlib.util.module_from_spec(pipeline_spec)
            pipeline_spec.loader.exec_module(pipeline)
            report.update(target_fps=target_fps, encoder_usage=usage, encoder_threads=threads, encoder_slices=slices, encoder_frame_skip=frame_skip, encoder_bitrate_bps=bitrate, server_pipeline=pipeline.wait_for_summaries(out/'server.log',1)[0])
            report['decoded_during_loop_hz']=report['decoded_during_loop']/report['elapsed_seconds']
            results.append(report)
            (out / 'report.json').write_text(json.dumps(report, indent=2)+'\n')
            print(('::notice::' if notice else '') + 'Rust live viewer ' + json.dumps(report, separators=(',', ':')), flush=True)
            stop(server)
            stop(workload)
        (root / 'comparison.json').write_text(json.dumps(results, indent=2)+'\n')
        return results
    finally:
        for child in reversed(children):
            stop(child)
        for log in files:
            log.close()


if __name__ == '__main__':
    try:
        run()
    except Exception as error:
        print('::error::Rust live viewer gate: ' + str(error).replace('\n', '%0A'), flush=True)
        raise
