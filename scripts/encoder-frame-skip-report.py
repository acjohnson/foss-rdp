#!/usr/bin/env python3
"""Paired no-skip serial/parallel comparison, also checked against current defaults."""
import copy
import importlib.util
import json
import math
from pathlib import Path
import statistics as stats
import sys

spec = importlib.util.spec_from_file_location('tuning', Path(__file__).with_name('encoder-tuning-report.py'))
tuning = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tuning)
CONFIGS = {('auto', 'single', 'enabled'), ('auto', 'single', 'disabled'), ('2', '2', 'enabled'), ('2', '2', 'disabled')}
DEFAULT = ('camera', 'auto/single/enabled')
SERIAL_NO_SKIP = ('camera', 'auto/single/disabled')
CANDIDATE = ('camera', '2/2/disabled')


def compare(rows):
    adapted = copy.deepcopy(rows)
    for r in adapted:
        if r['usage'] != 'camera' or (r['threads'], r['slices'], r['frame_skip']) not in CONFIGS:
            raise ValueError('unexpected frame-skip configuration')
        expected = 1 if r['slices'] == 'single' else 2
        if len(r['vcl_counts']) != r['emitted'] or any(n != expected for n in r['vcl_counts']):
            raise ValueError('slice evidence mismatch')
        if not math.isfinite(r['encode_process_cpu_seconds']) or r['encode_process_cpu_seconds'] <= 0:
            raise ValueError('invalid process CPU evidence')
        if r['frame_skip'] == 'disabled' and (r['emitted'] != 48 or r['decoded'] != 48 or r['skipped'] != 0):
            raise ValueError('disabled frame skipping lost audit inputs')
        r['threads'] = '/'.join((r['threads'], r['slices'], r['frame_skip']))
    configs = {('camera', '/'.join(c)) for c in CONFIGS}
    comparisons = {
        'against_current_default': tuning.compare(adapted, configs, DEFAULT, CANDIDATE),
        'against_no_skip_serial': tuning.compare(adapted, configs, SERIAL_NO_SKIP, CANDIDATE),
    }
    candidates = []
    for comparison in comparisons.values():
        candidate = next(c for c in comparison['configurations'] if (c['usage'], c['threads']) == CANDIDATE)
        candidates.append(candidate)
        for config in comparison['configurations']:
            config['threads'], config['slices'], config['frame_skip'] = config['threads'].split('/')
        # Generic ranking is intentionally not used: this experiment tests a
        # specific no-skip parallel candidate, never substitutes a skipping one.
        del comparison['selection']
    eligible = all(c['quality_coverage_bytes_pass'] for c in candidates)
    ratio = candidates[1]['worst_fixture_median_rate_ratio']
    selection = dict(usage='camera', threads='2', slices='2', frame_skip='disabled', quality_coverage_bytes_pass=eligible, recommendable=eligible and min(c['worst_fixture_median_rate_ratio'] for c in candidates) >= 1.1, no_skip_parallel_over_no_skip_serial_ratio=ratio, no_skip_parallel_over_current_default_ratio=candidates[0]['worst_fixture_median_rate_ratio'], rationale='fixed no-skip parallel candidate; must pass both baseline comparisons and live verification; otherwise diagnostic only')
    return dict(selection=selection, **comparisons, endpoint='validated outputs per encode wall time, not live FPS; no-skip pair uses all 48 identical inputs; default comparison retains common emitted identities')


if __name__ == '__main__':
    root = Path(sys.argv[1])
    rows = json.loads((root/'matrix.json').read_text())
    result = compare(rows)
    for threads, slices, skip in sorted(CONFIGS):
        measurements = {}
        for fixture in ('tiles', 'text'):
            group = [r for r in rows if (r['threads'], r['slices'], r['frame_skip'], r['fixture']) == (threads, slices, skip, fixture)]
            measurements[fixture] = dict(encode_us_per_input=stats.median(r['encode_seconds']*1e6/48 for r in group), outputs_per_encode_second=stats.median(r['decoded']/r['encode_seconds'] for r in group), encode_process_cpu_cores=stats.median(r['encode_process_cpu_seconds']/r['encode_seconds'] for r in group), emitted=[r['emitted'] for r in group], skipped=[r['skipped'] for r in group], median_bytes=stats.median(r['bytes'] for r in group), nominal_sequence_payload_mbps=stats.median(r['bytes']*8/0.4/1e6 for r in group), median_rgb_mae=stats.median(stats.mean(s['rgb_mae'] for s in r['samples'] if s['emitted']) for r in group))
        gates = {}
        for baseline in ('against_current_default', 'against_no_skip_serial'):
            config = next(c for c in result[baseline]['configurations'] if (c['threads'], c['slices'], c['frame_skip']) == (threads, slices, skip))
            gates[baseline] = dict(eligible=config['quality_coverage_bytes_pass'], ratio=config['worst_fixture_median_rate_ratio'], reasons=config['reasons'])
        print('::notice::Encoder frame-skip matrix '+json.dumps(dict(threads=threads, slices=slices, frame_skip=skip, measurements=measurements, gates=gates)))
    (root/'comparison.json').write_text(json.dumps(result, indent=2)+'\n')
    (root/'selection.json').write_text(json.dumps(result['selection'], indent=2)+'\n')
    print('::notice::Encoder frame-skip selection '+json.dumps(result['selection']))
