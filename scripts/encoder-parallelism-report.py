#!/usr/bin/env python3
"""Reuse the usage audit's quality/byte/output gates for a bounded slice matrix."""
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
# Labels are internal identities only, never reported as requested thread counts.
PAIRS = {('auto', 'single'), ('1', 'single'), ('2', '2'), ('2', '4'), ('4', '4')}


def compare(rows):
    adapted = copy.deepcopy(rows)
    for r in adapted:
        if r['usage'] != 'camera' or (r['threads'], r['slices']) not in PAIRS:
            raise ValueError('unexpected parallelism configuration')
        expected = 1 if r['slices'] == 'single' else int(r['slices'])
        if len(r['vcl_counts']) != r['emitted'] or any(n != expected for n in r['vcl_counts']):
            raise ValueError('requested slices not observed in VCL NALs')
        if not math.isfinite(r['encode_process_cpu_seconds']) or r['encode_process_cpu_seconds'] <= 0:
            raise ValueError('missing process CPU including workers')
        r['threads'] += '/' + r['slices']
    configs = {('camera', t+'/'+s) for t, s in PAIRS}
    result = tuning.compare(adapted, configs, ('camera', 'auto/single'), ('camera', '2/2'))
    for summary in result['configurations'] + [result['selection']]:
        summary['threads'], summary['slices'] = summary['threads'].split('/')
    candidates = [c for c in result['configurations'] if c['slices'] != 'single' and c['quality_coverage_bytes_pass']]
    winner = max(candidates, key=lambda c:c['worst_fixture_median_rate_ratio']) if candidates else next(c for c in result['configurations'] if (c['threads'], c['slices']) == ('2', '2'))
    result['selection'] = {key:winner[key] for key in ('usage', 'threads', 'slices', 'quality_coverage_bytes_pass', 'worst_fixture_median_rate_ratio')}
    result['selection']['recommendable'] = winner['quality_coverage_bytes_pass'] and winner['worst_fixture_median_rate_ratio'] >= 1.1
    result['selection']['rationale'] = 'best multi-slice candidate meeting common-input quality/bytes/coverage, otherwise diagnostic 2 threads/2 slices; live evidence required'
    result['endpoint'] = 'validated decoded outputs per encode wall time, verified VCL counts and process CPU including encoder workers; not live FPS or effective worker count'
    return result


if __name__ == '__main__':
    root = Path(sys.argv[1])
    rows = json.loads((root/'matrix.json').read_text())
    result = compare(rows)
    for config in result['configurations']:
        measurements = {}
        for fixture in ('tiles', 'text'):
            group = [r for r in rows if (r['threads'], r['slices'], r['fixture']) == (config['threads'], config['slices'], fixture)]
            measurements[fixture] = dict(encode_us_per_input=stats.median(r['encode_seconds']*1e6/48 for r in group), decoded_per_encode_second=stats.median(r['decoded']/r['encode_seconds'] for r in group), process_cpu_cores_during_encode=stats.median(r['encode_process_cpu_seconds']/r['encode_seconds'] for r in group), emitted=[r['emitted'] for r in group], skipped=[r['skipped'] for r in group], median_bytes=stats.median(r['bytes'] for r in group), median_keyframes=stats.median(r['keyframes'] for r in group))
        print('::notice::Encoder parallelism matrix '+json.dumps(dict(threads=config['threads'], slices=config['slices'], eligible=config['quality_coverage_bytes_pass'], ratio=config['worst_fixture_median_rate_ratio'], reasons=config['reasons'], measurements=measurements)))
    (root/'comparison.json').write_text(json.dumps(result, indent=2)+'\n')
    (root/'selection.json').write_text(json.dumps(result['selection'], indent=2)+'\n')
    print('::notice::Encoder parallelism selection '+json.dumps(result['selection']))
