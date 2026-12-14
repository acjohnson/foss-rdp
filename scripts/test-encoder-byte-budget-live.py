#!/usr/bin/env python3
"""Four bounded controls at 60/90/120; selection never changes defaults."""
import importlib.util
import json
from pathlib import Path


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod

viewer = load('viewer', 'test-rust-viewer-timing.py')
skip_live = load('skip_live', 'test-encoder-frame-skip-live.py')

if __name__ == '__main__':
    root = Path('encoder-byte-budget-results')
    selection = json.loads((root/'selection.json').read_text())
    results = []
    for index, fps in enumerate((60, 90, 120)):
        configs = [('default', 'auto', 'single', 'enabled', 8_000_000), ('serial-no-skip', 'auto', 'single', 'disabled', 8_000_000), ('parallel-8Mbps', '2', '2', 'disabled', 8_000_000), ('budget-candidate', '2', '2', 'disabled', selection['bitrate_bps'])]
        configs = configs[index:] + configs[:index]
        group = []
        for role, threads, slices, skip, bitrate in configs:
            reports = viewer.run(fps, 'camera', threads, root/'live'/f'refresh-{fps}'/role, ['software'], slices, skip, notice=False, bitrate=bitrate)
            for r in reports:
                p = r['server_pipeline']
                if p['codec_skipped'] != p['encode']['samples'] - p['encoded_frames']:
                    raise AssertionError('codec skip accounting mismatch')
                if skip == 'disabled' and p['codec_skipped']:
                    raise AssertionError('disabled codec skipping lost live outputs')
                group.append(dict(role=role, **r))
        results.extend(group)
        print('::notice::Encoder byte-budget live '+json.dumps([dict(bitrate_bps=r['encoder_bitrate_bps'], **skip_live.compact(r)) for r in group]))
    (root/'live-comparison.json').write_text(json.dumps(dict(selection=selection, sessions=results, measurement='sequential animated live sources, approximate codec payload over viewer loop; not matched frames, wire bitrate or scanout'), indent=2)+'\n')
