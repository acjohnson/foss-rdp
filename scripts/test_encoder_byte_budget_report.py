import copy
import importlib.util
import json
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('budget', Path(__file__).with_name('encoder-byte-budget-report.py'))
report = importlib.util.module_from_spec(spec)
spec.loader.exec_module(report)


def fixture(n=240):
    rows = []
    for f in ('tiles', 'text'):
        for round_ in range(3):
            for threads, slices, skip, bitrate in sorted(report.CONFIGS):
                us = 5000 if threads == '2' else 10000
                # 8Mbps parallel exceeds bytes, 7Mbps passes, 6Mbps passes but
                # must not win by noise when a higher budget already qualifies.
                size = 120 if threads == '2' and bitrate == 8_000_000 else 100
                samples = [dict(index=i, emitted=True, keyframe=i in (0,n//2), bytes=size, encode_us=us, rgb_mae=3., edge_gradient_mae=4., ink_rgb_mae=2.) for i in range(n)]
                rows.append(dict(fixture=f, round=round_, usage='camera', threads=threads, slices=slices, frame_skip=skip, bitrate_bps=bitrate, target_fps=120, preset='balanced', rate_control='quality', width=1280, height=720, inputs=n, samples=samples, emitted=n, decoded=n, skipped=0, keyframes=2, vcl_counts=[1 if slices == 'single' else 2]*n, bytes=size*n, encode_seconds=us*n/1e6, decode_seconds=.1, encode_process_cpu_seconds=1.))
    return rows


class ByteBudgetTests(unittest.TestCase):
    def test_highest_passing_budget_not_fastest_noisy_lower_budget(self):
        rows = fixture()
        for r in rows:
            if r['bitrate_bps'] == 6_000_000:
                r['encode_seconds'] /= 2
                for sample in r['samples']:sample['encode_us'] /= 2
        selection = report.compare(rows)['selection']
        self.assertEqual(selection['bitrate_bps'], 7_000_000)
        self.assertTrue(selection['recommendable'])

    def test_long_horizon_cannot_hide_short_burst_budget_failure(self):
        long, short = fixture(), fixture(48)
        for r in long:
            r['bytes'] = 24000
            for sample in r['samples']:sample['bytes'] = 100
        self.assertEqual(report.compare(long)['selection']['bitrate_bps'], 8_000_000)
        result = report.compare_horizons(long, short)
        self.assertEqual(result['selection']['bitrate_bps'], 7_000_000)
        self.assertTrue(result['selection']['recommendable'])
        for r in short:
            if r['threads'] == '2':
                r['bytes'] = 9600
                for sample in r['samples']:sample['bytes'] = 200
        self.assertFalse(report.compare_horizons(long, short)['selection']['recommendable'])

    def test_profile_notices_fit_github_annotation_limit(self):
        long, short = fixture(), fixture(48)
        for rows in (long, short):
            for r in rows:
                if r['threads'] == '2':
                    for sample in r['samples']:
                        for metric in ('rgb_mae', 'edge_gradient_mae', 'ink_rgb_mae'):sample[metric] = 100
        profiles = report.notice_profiles(report.compare_horizons(long, short))
        self.assertEqual(len(profiles), 5)
        for profile in profiles:
            self.assertLess(len(json.dumps(profile, separators=(',', ':'))), 3800)
        bad = next(p for p in profiles if p['threads'] == '2')
        self.assertTrue(bad['horizons']['long']['gates']['against_current_default']['unique_reasons'])

    def test_no_candidate_passes_is_explicit_diagnostic(self):
        rows = fixture()
        for r in rows:
            if r['threads'] == '2':
                r['bytes'] = 48000
                for sample in r['samples']:sample['bytes'] = 200
        selection = report.compare(rows)['selection']
        self.assertFalse(selection['recommendable'])
        self.assertFalse(selection['quality_coverage_bytes_pass'])
        self.assertEqual(selection['bitrate_bps'], 7_000_000)

    def test_quality_cannot_be_traded_for_bytes_or_speed(self):
        for metric in ('rgb_mae', 'edge_gradient_mae', 'ink_rgb_mae'):
            rows = fixture()
            for r in rows:
                if r['threads'] == '2':
                    for sample in r['samples']:sample[metric] = 100
            self.assertFalse(report.compare(rows)['selection']['recommendable'])

    def test_disabled_mode_cannot_skip_or_invent_slice_cpu_evidence(self):
        for mutate in (lambda r:r.pop(), lambda r:r[0].update(vcl_counts=[8]*240), lambda r:r[0].update(encode_process_cpu_seconds=0), lambda r:r[0].update(target_fps=90), lambda r:r[0].update(preset='fast'), lambda r:r[0].update(rate_control='bitrate'), lambda r:r[0].update(bitrate_bps=5_000_000)):
            rows = fixture(); mutate(rows)
            with self.assertRaises(ValueError):report.compare(rows)
        rows = fixture()
        r = next(r for r in rows if r['frame_skip'] == 'disabled')
        r.update(emitted=239, decoded=239, skipped=1)
        r['vcl_counts'].pop()
        with self.assertRaisesRegex(ValueError, 'lost inputs'):report.compare(rows)

    def test_no_speed_gain_cannot_be_a_recommendation(self):
        rows = fixture()
        for r in rows:
            r['encode_seconds'] = 2.4
            for sample in r['samples']:sample['encode_us'] = 10000
        self.assertFalse(report.compare(rows)['selection']['recommendable'])

    def test_longer_fixture_cannot_reuse_a_48_input_midpoint_refresh(self):
        rows = fixture()
        r = rows[0]
        r['samples'][120]['keyframe'] = False
        r['samples'][24]['keyframe'] = True
        with self.assertRaises(ValueError):report.compare(rows)
