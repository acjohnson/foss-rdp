#!/usr/bin/env python3
"""Qualify bounded no-skip parallel bitrate requests against both serial references."""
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
INPUTS = 240
CONFIGS = {('auto', 'single', 'enabled', 8_000_000), ('auto', 'single', 'disabled', 8_000_000)} | {('2', '2', 'disabled', b) for b in (8_000_000, 7_000_000, 6_000_000)}


def label(config):
    return '/'.join(map(str, config))


def identity(row):
    return row['threads'], row['slices'], row['frame_skip'], row['bitrate_bps']


def compare(rows, inputs=INPUTS):
    adapted = copy.deepcopy(rows)
    for r in adapted:
        if r['usage'] != 'camera' or identity(r) not in CONFIGS or (r['target_fps'], r['preset'], r['rate_control']) != (120, 'balanced', 'quality'):
            raise ValueError('unexpected byte-budget configuration')
        expected = 1 if r['slices'] == 'single' else 2
        if len(r['vcl_counts']) != r['emitted'] or any(n != expected for n in r['vcl_counts']):
            raise ValueError('slice evidence mismatch')
        if not math.isfinite(r['encode_process_cpu_seconds']) or r['encode_process_cpu_seconds'] <= 0:
            raise ValueError('invalid process CPU evidence')
        if r['frame_skip'] == 'disabled' and (r['emitted'], r['decoded'], r['skipped']) != (inputs, inputs, 0):
            raise ValueError('no-skip byte-budget row lost inputs')
        r['threads'] = label(identity(r))
    configs = {('camera', label(c)) for c in CONFIGS}
    fallback = ('camera', label(('2', '2', 'disabled', 7_000_000)))
    comparisons = {}
    for name, skip in [('against_current_default', 'enabled'), ('against_no_skip_serial', 'disabled')]:
        comparisons[name] = tuning.compare(adapted, configs, ('camera', label(('auto', 'single', skip, 8_000_000))), fallback, inputs=inputs)
        del comparisons[name]['selection']
    summaries = []
    for config in sorted(CONFIGS):
        gates = {}
        for name, result in comparisons.items():
            summary = next(c for c in result['configurations'] if c['threads'] == label(config))
            gates[name] = dict(eligible=summary['quality_coverage_bytes_pass'], ratio=summary['worst_fixture_median_rate_ratio'], reasons=summary['reasons'])
        measurements = {}
        for fixture in ('tiles', 'text'):
            group = [r for r in rows if identity(r) == config and r['fixture'] == fixture]
            measurements[fixture] = dict(outputs_per_encode_second=stats.median(r['decoded']/r['encode_seconds'] for r in group), encode_us_per_input=stats.median(r['encode_seconds']*1e6/inputs for r in group), process_cpu_cores=stats.median(r['encode_process_cpu_seconds']/r['encode_seconds'] for r in group), emitted=[r['emitted'] for r in group], skipped=[r['skipped'] for r in group], median_bytes=stats.median(r['bytes'] for r in group), nominal_payload_mbps=stats.median(r['bytes']*8/(inputs/120)/1e6 for r in group), median_rgb_mae=stats.median(stats.mean(s['rgb_mae'] for s in r['samples'] if s['emitted']) for r in group))
        eligible = all(g['eligible'] for g in gates.values())
        gain = min(g['ratio'] for g in gates.values())
        summaries.append(dict(threads=config[0], slices=config[1], frame_skip=config[2], bitrate_bps=config[3], quality_coverage_bytes_pass=eligible, worst_reference_fixture_ratio=gain, recommendable=config[0] == '2' and eligible and gain >= 1.1, gates=gates, measurements=measurements))
    return dict(selection=select(summaries), configurations=summaries, **comparisons, endpoint=f'{inputs} identical source inputs; validated outputs per encode wall time, not live FPS')


def select(summaries):
    qualified = [c for c in summaries if c['recommendable']]
    # Highest request that passes all gates, never the fastest noisy sample.
    winner = max(qualified, key=lambda c:c['bitrate_bps']) if qualified else next(c for c in summaries if c['threads'] == '2' and c['bitrate_bps'] == 7_000_000)
    selection = {k:winner[k] for k in ('threads', 'slices', 'frame_skip', 'bitrate_bps', 'quality_coverage_bytes_pass', 'worst_reference_fixture_ratio', 'recommendable')}
    selection.update(usage='camera', rationale='highest requested bitrate passing both reference gates and >=1.10x worse-fixture gains at both horizons; otherwise diagnostic 7Mbps; live and longer-run qualification still required')
    return selection


def compare_horizons(long_rows, short_rows):
    long, short = compare(long_rows, 240), compare(short_rows, 48)
    summaries = []
    for a in long['configurations']:
        b = next(c for c in short['configurations'] if identity(c) == identity(a))
        eligible = a['quality_coverage_bytes_pass'] and b['quality_coverage_bytes_pass']
        ratio = min(a['worst_reference_fixture_ratio'], b['worst_reference_fixture_ratio'])
        summaries.append(dict(threads=a['threads'], slices=a['slices'], frame_skip=a['frame_skip'], bitrate_bps=a['bitrate_bps'], quality_coverage_bytes_pass=eligible, worst_reference_fixture_ratio=ratio, recommendable=a['threads'] == '2' and eligible and ratio >= 1.1))
    return dict(selection=select(summaries), configurations=summaries, short=short, long=long, endpoint='both 48/240 input horizons, both fixtures and serial references must pass; Quality-mode bitrate is not a hard cap; no default switch')


def notice_profiles(result):
    profiles = []
    for config in result['configurations']:
        item = {k:config[k] for k in ('threads', 'slices', 'frame_skip', 'bitrate_bps', 'quality_coverage_bytes_pass', 'worst_reference_fixture_ratio')}
        item['horizons'] = {}
        for horizon in ('short', 'long'):
            c = next(c for c in result[horizon]['configurations'] if identity(c) == identity(config))
            gates = {}
            for name, gate in c['gates'].items():
                # De-duplicate round labels for concise notices only; raw full
                # comparisons retain every round and common-input quality mean.
                reasons = sorted({r.split('/')[0]+': '+r.split(': ', 1)[1] for r in gate['reasons']})
                gates[name] = dict(eligible=gate['eligible'], ratio=gate['ratio'], unique_reasons=reasons)
            item['horizons'][horizon] = dict(measurements=c['measurements'], gates=gates)
        profiles.append(item)
    return profiles


if __name__ == '__main__':
    root = Path(sys.argv[1])
    result = compare_horizons(json.loads((root/'matrix.json').read_text()), json.loads((root/'matrix-short.json').read_text()))
    (root/'comparison.json').write_text(json.dumps(result, indent=2)+'\n')
    (root/'selection.json').write_text(json.dumps(result['selection'], indent=2)+'\n')
    for profile in notice_profiles(result):
        print('::notice::Encoder byte-budget profile '+json.dumps(profile, separators=(',', ':')))
    print('::notice::Encoder byte-budget selection '+json.dumps(result['selection']))
