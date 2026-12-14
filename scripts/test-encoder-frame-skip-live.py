#!/usr/bin/env python3
"""Four serial/parallel skip-mode controls at 60/90/120, no scanout claim."""
import importlib.util
import json
from pathlib import Path

spec = importlib.util.spec_from_file_location('viewer', Path(__file__).with_name('test-rust-viewer-timing.py'))
viewer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(viewer)


def compact(r):
    p = r['server_pipeline']
    return dict(role=r['role'], fps=r['target_fps'], threads=r['encoder_threads'], slices=r['encoder_slices'], frame_skip=r['encoder_frame_skip'], decoded_hz=r['decoded_during_loop_hz'], consumed_hz=r['unique_frame_consumption_hz'], viewer_cpu=r['viewer_cpu_core_equivalents'], server_cpu=r['server_cpu_core_equivalents'], encode_us=p['encode']['mean_us'], capture_us=p['capture_or_damage_poll']['mean_us'], queue_wait_us=p['queue_reservation_wait']['mean_us'], capture_attempts=p['capture_attempts'], native_damage_skipped=p['native_damage_skipped'], unchanged_skipped=p['unchanged_skipped'], encode_calls=p['encode']['samples'], encoded_frames=p['encoded_frames'], codec_skipped=p['codec_skipped'], encoded_bytes=p['encoded_bytes'], payload_mbps_over_viewer_loop=p['encoded_bytes']*8/r['elapsed_seconds']/1e6)


if __name__ == '__main__':
    root = Path('encoder-frame-skip-results')
    results = []
    for index, fps in enumerate((60, 90, 120)):
        configs = [('default', 'auto', 'single', 'enabled'), ('serial-no-skip', 'auto', 'single', 'disabled'), ('parallel-skipping', '2', '2', 'enabled'), ('parallel-no-skip', '2', '2', 'disabled')]
        configs = configs[index:] + configs[:index]
        group = []
        for role, threads, slices, frame_skip in configs:
            reports = viewer.run(fps, 'camera', threads, root/'live'/f'refresh-{fps}'/role, ['software'], slices, frame_skip, notice=False)
            for r in reports:
                p = r['server_pipeline']
                if p['codec_skipped'] != p['encode']['samples'] - p['encoded_frames']:
                    raise AssertionError('live codec skip accounting mismatch')
                if frame_skip == 'disabled' and p['codec_skipped']:
                    raise AssertionError('live no-skip mode lost encode outputs')
                group.append(dict(role=role, **r))
        results.extend(group)
        print('::notice::Encoder frame-skip live '+json.dumps([compact(r) for r in group]))
    (root/'live-comparison.json').write_text(json.dumps(dict(sessions=results, measurement='sequential animated live sources; payload bytes over viewer loop is an approximate codec payload rate, not wire bitrate or physical presentation'), indent=2)+'\n')
