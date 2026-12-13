import copy
import importlib.util
from pathlib import Path
import unittest


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod

report = load('parallelism', 'encoder-parallelism-report.py')
old = load('old_fixture', 'test_encoder_tuning_report.py')


def fixture():
    rows = []
    for r in old.fixture():
        if (r['usage'], r['threads']) != ('camera', 'auto'):
            continue
        for threads, slices in sorted(report.PAIRS):
            row = copy.deepcopy(r)
            row.update(threads=threads, slices=slices, vcl_counts=[1 if slices == 'single' else int(slices)]*48, encode_process_cpu_seconds=.4)
            if slices == '2':
                row['encode_seconds'] /= 2
                for sample in row['samples']:
                    sample['encode_us'] /= 2
            rows.append(row)
    return rows


class ParallelismReportTests(unittest.TestCase):
    def test_candidate_is_real_threads_and_slices_not_internal_label(self):
        result = report.compare(fixture())
        self.assertEqual((result['selection']['threads'], result['selection']['slices']), ('2', '2'))
        self.assertTrue(result['selection']['recommendable'])

    def test_bad_slice_or_process_cpu_evidence_fails(self):
        for mutate in [lambda r:r[0].update(vcl_counts=[1]), lambda r:r[0].update(encode_process_cpu_seconds=0), lambda r:r[0].update(encode_process_cpu_seconds=float('nan')), lambda r:r[0].update(slices='8'), lambda r:r.pop()]:
            rows = fixture(); mutate(rows)
            with self.assertRaises(ValueError):report.compare(rows)

    def test_quality_and_bytes_remain_hard_gates(self):
        for metric in ['bytes', 'rgb_mae', 'edge_gradient_mae', 'ink_rgb_mae']:
            rows = fixture()
            for r in rows:
                if r['slices'] == '2':
                    for sample in r['samples']:sample[metric] = 1000
                    if metric == 'bytes':r['bytes'] = 48000
            candidate = next(c for c in report.compare(rows)['configurations'] if c['slices'] == '2')
            self.assertFalse(candidate['quality_coverage_bytes_pass'])

    def test_skips_are_not_a_parallelism_win(self):
        rows = fixture()
        for r in rows:
            if r['slices'] == '2':
                for i in range(1, 24):r['samples'][i] = dict(index=i, emitted=False, encode_us=5000)
                r.update(emitted=25, decoded=25, skipped=23, bytes=2500, vcl_counts=[2]*25)
        candidate = next(c for c in report.compare(rows)['configurations'] if c['slices'] == '2')
        self.assertFalse(candidate['quality_coverage_bytes_pass'])
