#!/usr/bin/env python3
"""Bounded live baseline/candidate sessions, software Rust viewer, 60/90/120."""
import importlib.util
import json
from pathlib import Path

spec = importlib.util.spec_from_file_location('viewer', Path(__file__).with_name('test-rust-viewer-timing.py'))
viewer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(viewer)

if __name__ == '__main__':
    root = Path('encoder-parallelism-results')
    selection = json.loads((root/'selection.json').read_text())
    results = []
    for fps in (60, 90, 120):
        configs = [('baseline', 'camera', 'auto', 'single'), ('candidate', selection['usage'], selection['threads'], selection['slices'])]
        if fps == 90:
            configs.reverse()
        for name, usage, threads, slices in configs:
            reports = viewer.run(fps, usage, threads, root/'live'/f'refresh-{fps}'/name, ['software'], slices, notice=False)
            results.extend(dict(role=name, **r) for r in reports)
    (root/'live-comparison.json').write_text(json.dumps(dict(selection=selection, sessions=results, measurement='sequential animated live windows, not identical frames; no scanout claim'), indent=2)+'\n')
    print('::notice::Encoder parallelism live summary '+json.dumps([dict(role=r['role'], fps=r['target_fps'], usage=r['encoder_usage'], threads=r['encoder_threads'], slices=r['encoder_slices'], decoded_hz=r['decoded_during_loop_hz'], consumed_hz=r['unique_frame_consumption_hz'], viewer_cpu=r['viewer_cpu_core_equivalents'], server_cpu=r['server_cpu_core_equivalents'], encode_us=r['server_pipeline']['encode']['mean_us'], capture_us=r['server_pipeline']['capture_or_damage_poll']['mean_us'], queue_wait_us=r['server_pipeline']['queue_reservation_wait']['mean_us'], capture_attempts=r['server_pipeline']['capture_attempts'], native_damage_skipped=r['server_pipeline']['native_damage_skipped'], unchanged_skipped=r['server_pipeline']['unchanged_skipped'], encode_calls=r['server_pipeline']['encode']['samples'], encoded_frames=r['server_pipeline']['encoded_frames'], codec_skipped=r['server_pipeline']['encode']['samples']-r['server_pipeline']['encoded_frames']) for r in results]))
