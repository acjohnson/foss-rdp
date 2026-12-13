import copy
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('tuning_report', Path(__file__).with_name('encoder-tuning-report.py'))
report = importlib.util.module_from_spec(spec)
spec.loader.exec_module(report)


def fixture():
    rows = []
    for source in ('tiles', 'text'):
        for round_ in range(3):
            for usage, threads in sorted(report.CONFIGS):
                us = 5000 if usage == 'screen' and threads == '1' else 10000
                samples = [dict(index=i, emitted=True, keyframe=i in (0,24), bytes=100, encode_us=us, rgb_mae=3., edge_gradient_mae=4., ink_rgb_mae=2.) for i in range(48)]
                rows.append(dict(fixture=source, round=round_, usage=usage, threads=threads, width=1280, height=720, inputs=48, samples=samples, emitted=48, decoded=48, skipped=0, keyframes=2, bytes=4800, encode_seconds=us*48/1e6, decode_seconds=.01))
    return rows


class TuningReportTests(unittest.TestCase):
    def test_delivered_output_and_comparable_quality_select_candidate(self):
        result = report.compare(fixture())
        self.assertEqual((result['selection']['usage'], result['selection']['threads']), ('screen','1'))
        self.assertTrue(result['selection']['recommendable'])
        self.assertEqual(result['selection']['worst_fixture_median_rate_ratio'], 2)

    def test_missing_duplicate_and_bad_accounting_fail_closed(self):
        for mutate in (lambda r:r.pop(), lambda r:r.append(copy.deepcopy(r[0])), lambda r:r[0].update(decoded=47), lambda r:r[0].update(bytes=0), lambda r:r[0].update(encode_seconds=0), lambda r:r[0]['samples'][0].update(rgb_mae=float('nan'))):
            rows=fixture();mutate(rows)
            with self.assertRaises(ValueError):
                report.compare(rows)

    def test_no_ten_percent_gain_is_not_a_recommendation(self):
        rows=fixture()
        for row in rows:
            row['encode_seconds']=.48
            for sample in row['samples']:
                sample['encode_us']=10000
        self.assertFalse(report.compare(rows)['selection']['recommendable'])

    def test_quality_and_bytes_are_gates_not_tradeoffs_hidden_by_speed(self):
        for metric in ('rgb_mae','edge_gradient_mae','ink_rgb_mae','bytes'):
            rows=fixture()
            for r in rows:
                if r['usage']=='screen' and r['threads']=='1':
                    for sample in r['samples']:
                        sample[metric]=1000
                    if metric=='bytes':r['bytes']=48000
            result=report.compare(rows)
            candidate=next(r for r in result['configurations'] if (r['usage'],r['threads'])==('screen','1'))
            self.assertFalse(candidate['quality_coverage_bytes_pass'])
            self.assertNotEqual((result['selection']['usage'],result['selection']['threads']),('screen','1'))

    def test_faster_calls_with_fewer_outputs_are_rejected(self):
        rows=fixture()
        for r in rows:
            if (r['usage'],r['threads'])==('screen','1'):
                for i in range(1,24):r['samples'][i]=dict(index=i,emitted=False,encode_us=5000)
                r.update(emitted=25,decoded=25,skipped=23,bytes=2500)
        candidate=next(r for r in report.compare(rows)['configurations'] if (r['usage'],r['threads'])==('screen','1'))
        self.assertFalse(candidate['quality_coverage_bytes_pass'])
        self.assertTrue(any('fewer delivered' in reason for reason in candidate['reasons']))

    def test_forced_refresh_may_follow_skipped_input_but_must_exist(self):
        rows=fixture()
        for r in rows:
            r['samples'][24]['keyframe']=False
            r['samples'][25]['keyframe']=True
        report.compare(rows)
        rows[0]['samples'][25]['keyframe']=False
        with self.assertRaises(ValueError):report.compare(rows)

    def test_all_intra_is_measured_not_suppressed(self):
        rows=fixture()
        for r in rows:
            if r['usage']=='screen':
                for sample in r['samples']:sample['keyframe']=True
                r['keyframes']=48
        report.compare(rows)
