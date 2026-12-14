import copy
import importlib.util
from pathlib import Path
import unittest
spec=importlib.util.spec_from_file_location('window_report',Path(__file__).with_name('rust-window-report.py'))
report=importlib.util.module_from_spec(spec);spec.loader.exec_module(report)


def fixture():
    rows=[]
    for round_ in range(2):
        for rate in report.RATES:
            for mode in report.MODES:
                for pacing in report.PACINGS:
                    d=dict(samples=500,mean_us=100.,max_us=100,p50_upper_us=100,p95_upper_us=100)
                    rows.append(dict(round=round_,offered_rate=rate,backend=mode,pacing=pacing,corpus_sha256='a'*64,unique_frames=400,successful_fresh_window_updates=400,last_consumed_pts_us=479*8333,viewer_cpu_seconds=1.,cpu_sample_seconds=4.,sender=dict(frames=480,offered_rate=0 if rate=='unpaced' else int(rate),send_span_seconds=4.),native=dict(decoded_frames=480,decode_errors=0,polled_frames=400,decoded_frames_superseded=80,successful_decode_cadence=dict(samples=480,span_seconds=4.79,interval_hz=100.),decoded_queue_residence=copy.deepcopy(d)),consumption_cadence=dict(samples=400,span_seconds=3.99,interval_hz=100.),stages=dict(**{k:copy.deepcopy(d) for k in ('mailbox_poll','rgba_pack','window_update_including_pacing','gl_present_submission','loop_including_input')},stale_repacks=5),gl_cleanup='not_applicable' if mode=='software' else 'closed_on_owner_before_window'))
    return rows


class WindowReportTests(unittest.TestCase):
    def test_full_matrix_has_distinct_rates_pacing_and_renderers(self):
        result=report.summarize(fixture())
        self.assertEqual(len(result['configurations']),6)
        for c in result['configurations']:
            self.assertEqual(set(c['rates']),set(report.RATES))
            self.assertEqual(c['rates']['120']['consumed'],[400,400])

    def test_no_gain_is_valid_observation_not_fake_failure_or_recommendation(self):
        result=report.summarize(fixture())
        self.assertNotIn('recommendable',result)

    def test_missing_duplicate_and_changed_corpus_fail(self):
        for mutate in (lambda r:r.pop(),lambda r:r.append(copy.deepcopy(r[0])),lambda r:r[0].update(corpus_sha256='b'*64)):
            rows=fixture();mutate(rows)
            with self.assertRaises(ValueError):report.summarize(rows)

    def test_cannot_hide_skipped_decode_or_stale_final_frame(self):
        for mutate in (lambda r:r[0]['native'].update(decoded_frames=479),lambda r:r[0]['native'].update(decoded_frames_superseded=0),lambda r:r[0].update(last_consumed_pts_us=0),lambda r:r[0]['native'].update(decode_errors=1),lambda r:r[0].update(gl_cleanup='leaked')):
            rows=fixture();mutate(rows)
            with self.assertRaises(ValueError):report.summarize(rows)

    def test_bad_cadence_stage_and_offered_rate_fail(self):
        for mutate in (lambda r:r[0]['consumption_cadence'].update(interval_hz=float('nan')),lambda r:r[0]['consumption_cadence'].update(interval_hz=200),lambda r:r[0]['sender'].update(offered_rate=60),lambda r:r[0]['stages']['window_update_including_pacing'].update(samples=0),lambda r:r[0].update(viewer_cpu_seconds=0)):
            rows=fixture();mutate(rows)
            with self.assertRaises(ValueError):report.summarize(rows)

    def test_cache_controls_validate_duplicate_work_and_fresh_pack_coverage(self):
        original = report.PACINGS
        try:
            report.PACINGS = ('target', 'target-cached', 'frame-aware')
            rows = fixture()
            for row in rows:
                if row['pacing'] != 'target':
                    row['stages']['stale_repacks'] = 0
                    if row['backend'] == 'software':
                        row['stages']['rgba_pack']['samples'] = row['unique_frames']
            report.summarize(rows)
            cached = next(r for r in rows if r['pacing'] == 'target-cached')
            cached['stages']['stale_repacks'] = 1
            with self.assertRaises(ValueError): report.summarize(rows)
            cached['stages']['stale_repacks'] = 0
            cached['stages']['rgba_pack']['samples'] -= 1
            with self.assertRaises(ValueError): report.summarize(rows)
            cached['stages']['rgba_pack']['samples'] += 1
            frame_aware = next(r for r in rows if r['pacing'] == 'frame-aware')
            frame_aware['viewer_max_fps'] = 60
            with self.assertRaises(ValueError): report.summarize(rows)
        finally:
            report.PACINGS = original
