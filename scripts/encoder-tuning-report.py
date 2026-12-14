#!/usr/bin/env python3
"""Validate finite software-codec matrix; never rank by input-call rate alone."""
import json
import math
from pathlib import Path
import statistics as stats
import sys

CONFIGS = {(u, t) for u in ('camera', 'screen') for t in ('auto', '1', '2')}


def compare(rows, configs=CONFIGS, baseline=('camera', 'auto'), fallback=('screen', 'auto'), inputs=48):
    table = {}
    for r in rows:
        key = (r['fixture'], r['round'], r['usage'], r['threads'])
        if key in table or r['fixture'] not in ('text', 'tiles') or r['round'] not in range(3) or (r['usage'], r['threads']) not in configs:
            raise ValueError('unexpected/duplicate matrix row')
        if r['width'] != 1280 or r['height'] != 720 or r['inputs'] != inputs or len(r['samples']) != inputs:
            raise ValueError('fixture geometry/coverage changed')
        if [s['index'] for s in r['samples']] != list(range(inputs)):
            raise ValueError('input identities missing')
        emitted = [s for s in r['samples'] if s['emitted']]
        if len(emitted) != r['emitted'] or r['decoded'] != r['emitted'] or r['skipped'] + r['decoded'] != inputs or r['decoded'] < 6:
            raise ValueError('skipped/decoded accounting mismatch')
        if sum(s['bytes'] for s in emitted) != r['bytes']:
            raise ValueError('byte accounting mismatch')
        if not any(s['index'] >= inputs//2 and s.get('keyframe') for s in emitted) or sum(s['keyframe'] for s in emitted) != r['keyframes'] or r['keyframes'] < 2:
            raise ValueError('refresh/interframe coverage lost')
        for value in (r['encode_seconds'], r['decode_seconds']):
            if not math.isfinite(value) or value <= 0:
                raise ValueError('invalid timing')
        if not math.isclose(sum(s['encode_us'] for s in r['samples'])/1e6, r['encode_seconds'], rel_tol=1e-6):
            raise ValueError('encode-time accounting mismatch')
        for sample in emitted:
            for metric in ('rgb_mae', 'edge_gradient_mae', 'ink_rgb_mae'):
                if not math.isfinite(sample[metric]) or sample[metric] < 0:
                    raise ValueError('invalid quality evidence')
        table[key] = r
    if len(table) != len(configs)*6:
        raise ValueError('incomplete usage/thread/fixture/round matrix')
    summaries = []
    for usage, threads in sorted(configs):
        ratios, reasons, fixtures = [], [], {}
        for fixture in ('tiles', 'text'):
            speeds = []
            details = []
            for round_ in range(3):
                base = table[(fixture, round_, *baseline)]
                trial = table[fixture, round_, usage, threads]
                a = {s['index']: s for s in base['samples'] if s['emitted']}
                b = {s['index']: s for s in trial['samples'] if s['emitted']}
                common = sorted(a.keys() & b.keys())
                if len(common) < max(6, math.ceil(len(a)*.8)):
                    reasons.append(f'{fixture}/{round_}: insufficient common outputs')
                if len(b) < len(a):
                    reasons.append(f'{fixture}/{round_}: fewer delivered frames')
                if trial['bytes'] > base['bytes']*1.1:
                    reasons.append(f'{fixture}/{round_}: >10% total byte increase')
                quality = {}
                if common:
                    metrics = ['rgb_mae', 'edge_gradient_mae'] + (['ink_rgb_mae'] if fixture == 'text' else [])
                    for metric in metrics:
                        old, new = (stats.mean(d[i][metric] for i in common) for d in (a, b))
                        quality[metric] = dict(baseline=old, candidate=new)
                        if new > old*1.1 + 1:
                            reasons.append(f'{fixture}/{round_}: {metric} regression')
                speed = (trial['decoded']/trial['encode_seconds'])/(base['decoded']/base['encode_seconds'])
                speeds.append(speed)
                details.append(dict(round=round_, emitted=trial['decoded'], skipped=trial['skipped'], bytes=trial['bytes'], common_outputs=len(common), quality_on_common_inputs=quality))
            ratio = stats.median(speeds)
            ratios.append(ratio)
            fixtures[fixture] = dict(median_validated_output_rate_ratio=ratio, rounds=details)
        summaries.append(dict(usage=usage, threads=threads, quality_coverage_bytes_pass=not reasons, reasons=reasons, worst_fixture_median_rate_ratio=min(ratios), fixtures=fixtures))
    eligible = [s for s in summaries if (s['usage'],s['threads']) != baseline and s['quality_coverage_bytes_pass']]
    # Diagnostic live verification is retained even when no candidate meets the
    # quality/bandwidth constraints. Never label that fallback a recommendation.
    winner = max(eligible, key=lambda s: s['worst_fixture_median_rate_ratio']) if eligible else next(s for s in summaries if (s['usage'],s['threads']) == fallback)
    selection = dict(usage=winner['usage'], threads=winner['threads'], quality_coverage_bytes_pass=winner['quality_coverage_bytes_pass'], recommendable=winner['quality_coverage_bytes_pass'] and winner['worst_fixture_median_rate_ratio'] >= 1.1, worst_fixture_median_rate_ratio=winner['worst_fixture_median_rate_ratio'], rationale='quality/coverage/bytes-qualified best nondefault, or explicitly diagnostic screen/auto fallback; live evidence still required')
    return dict(selection=selection, configurations=summaries, endpoint='decoded/validated outputs per encode wall time; not live FPS; thread requests not effective-worker counts')


if __name__ == '__main__':
    root = Path(sys.argv[1])
    rows = json.loads((root/'matrix.json').read_text())
    result = compare(rows)
    for config in result['configurations']:
        measurements = {}
        for fixture in ('tiles', 'text'):
            group = [r for r in rows if (r['usage'], r['threads'], r['fixture']) == (config['usage'], config['threads'], fixture)]
            measurements[fixture] = dict(encode_us_per_input=stats.median(r['encode_seconds']*1e6/r['inputs'] for r in group), decoded_per_encode_second=stats.median(r['decoded']/r['encode_seconds'] for r in group), emitted=[r['emitted'] for r in group], skipped=[r['skipped'] for r in group], keyframes=[r['keyframes'] for r in group], median_bytes=stats.median(r['bytes'] for r in group), median_rgb_mae=stats.median(stats.mean(s['rgb_mae'] for s in r['samples'] if s['emitted']) for r in group))
        print('::notice::Encoder tuning matrix '+json.dumps(dict(usage=config['usage'], threads=config['threads'], eligible=config['quality_coverage_bytes_pass'], ratio=config['worst_fixture_median_rate_ratio'], reasons=config['reasons'], measurements=measurements)))
    (root/'selection.json').write_text(json.dumps(result['selection'],indent=2)+'\n')
    (root/'comparison.json').write_text(json.dumps(result,indent=2)+'\n')
    print('::notice::Encoder tuning selection '+json.dumps(result['selection']))
