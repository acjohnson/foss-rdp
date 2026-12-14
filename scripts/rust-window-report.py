#!/usr/bin/env python3
"""Validate finite replay accounting; summarize observations, never assert a speedup."""
import math
import statistics as stats

MODES = ('software', 'gl-rgba', 'gl-yuv')
RATES = ('120', '240', 'unpaced')
PACINGS = ('target', 'unpaced')
COUNT = 480


def summarize(rows):
    expected = {(r, rate, mode, p) for r in range(2) for rate in RATES for mode in MODES for p in PACINGS}
    seen, hashes = set(), set()
    for row in rows:
        key = row['round'], row['offered_rate'], row['backend'], row['pacing']
        if key not in expected or key in seen:raise ValueError('unexpected or duplicate replay case')
        seen.add(key); hashes.add(row['corpus_sha256'])
        native = row['native']
        if native['decoded_frames'] != COUNT or native['decode_errors'] != 0 or row['sender']['frames'] != COUNT:
            raise ValueError('ordered decode/input coverage lost')
        if row['sender']['offered_rate'] != (0 if row['offered_rate'] == 'unpaced' else int(row['offered_rate'])):
            raise ValueError('offered rate mislabeled')
        if row['successful_fresh_window_updates'] != row['unique_frames']:raise ValueError('polled frame never reached successful window update')
        if row['last_consumed_pts_us'] != (COUNT-1)*8333 or native['polled_frames'] != row['unique_frames'] or row['unique_frames'] < 2 or native['decoded_frames_superseded'] < 0 or native['decoded_frames_superseded']+row['unique_frames'] != COUNT:
            raise ValueError('latest-wins/final-frame accounting mismatch')
        for cadence, samples in [(native['successful_decode_cadence'], COUNT), (row['consumption_cadence'], row['unique_frames'])]:
            if cadence['samples'] != samples or not math.isfinite(cadence['interval_hz']) or cadence['interval_hz'] <= 0 or not math.isclose(cadence['interval_hz'], (samples-1)/cadence['span_seconds'], rel_tol=1e-8):
                raise ValueError('invalid first/last cadence')
        if row['pacing'] == 'frame-aware' and row['consumption_cadence']['interval_hz'] > row.get('viewer_max_fps',120)*1.03:
            raise ValueError('frame-aware consumption exceeded requested cap')
        for name in ('mailbox_poll', 'rgba_pack', 'window_update_including_pacing', 'gl_present_submission', 'loop_including_input'):
            d = row['stages'][name]
            if d['samples'] < 0 or (d['samples'] and (not math.isfinite(d['mean_us']) or d['mean_us'] < 0)):
                raise ValueError('invalid stage measurement')
        if row['pacing'] in ('target-cached', 'frame-aware') and row['stages']['stale_repacks'] != 0:
            raise ValueError('cached path repacked unchanged pixels')
        if row['backend'] == 'software' and row['pacing'] in ('target-cached', 'frame-aware') and row['stages']['rgba_pack']['samples'] != row['unique_frames']:
            raise ValueError('fresh software pixels not packed exactly once')
        if row['stages']['window_update_including_pacing']['samples'] < row['unique_frames']:
            raise ValueError('missing window stage observations')
        if row['gl_cleanup'] != ('not_applicable' if row['backend'] == 'software' else 'closed_on_owner_before_window'):
            raise ValueError('renderer cleanup lost')
        for key in ('viewer_cpu_seconds', 'cpu_sample_seconds'):
            if not math.isfinite(row[key]) or row[key] <= 0:raise ValueError('missing CPU attribution')
    if seen != expected or len(hashes) != 1:raise ValueError('incomplete matrix or nonidentical corpus')
    summaries = []
    for mode in MODES:
        for pacing in PACINGS:
            rates = {}
            for rate in RATES:
                group = [r for r in rows if (r['backend'], r['pacing'], r['offered_rate']) == (mode,pacing,rate)]
                rates[rate] = dict(decoded_cadence_hz=stats.median(r['native']['successful_decode_cadence']['interval_hz'] for r in group), consumed_cadence_hz=stats.median(r['consumption_cadence']['interval_hz'] for r in group), consumed=[r['unique_frames'] for r in group], superseded=[r['native']['decoded_frames_superseded'] for r in group], viewer_cpu_cores=stats.median(r['viewer_cpu_seconds']/r['cpu_sample_seconds'] for r in group), stages_mean_us={name:stats.median(r['stages'][name]['mean_us'] or 0 for r in group) for name in ('mailbox_poll','rgba_pack','window_update_including_pacing','gl_present_submission','loop_including_input')}, queue_residence_mean_us=stats.median(r['native']['decoded_queue_residence']['mean_us'] for r in group), stale_repacks=[r['stages']['stale_repacks'] for r in group], sender_span_seconds=stats.median(r['sender']['send_span_seconds'] for r in group))
            summaries.append(dict(backend=mode,pacing=pacing,rates=rates))
    return dict(configurations=summaries, corpus_sha256=hashes.pop(), endpoint='same access units and monotonic PTS; all ordered frames decoded; latest decoded frames may be superseded before window-loop consumption; first/last cadence excludes startup/drain; window stages include minifb pacing; not scanout')
