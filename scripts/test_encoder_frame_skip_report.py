import copy
import importlib.util
from pathlib import Path
import unittest


def load(name, file):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(file))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod

report = load('skip_report', 'encoder-frame-skip-report.py')
old = load('old_fixtures', 'test_encoder_tuning_report.py')


def fixture():
    rows = []
    for source in old.fixture():
        if (source['usage'], source['threads']) != ('camera', 'auto'):continue
        for threads, slices, skip in sorted(report.CONFIGS):
            r = copy.deepcopy(source)
            r.update(threads=threads, slices=slices, frame_skip=skip, vcl_counts=[1 if slices == 'single' else 2]*48, encode_process_cpu_seconds=.4)
            if slices == '2':
                r['encode_seconds'] /= 2
                for sample in r['samples']:sample['encode_us'] /= 2
            rows.append(r)
    return rows


class FrameSkipReportTests(unittest.TestCase):
    def test_full_output_no_skip_parallel_compared_to_both_baselines(self):
        result = report.compare(fixture())
        self.assertTrue(result['selection']['recommendable'])
        self.assertEqual(result['selection']['frame_skip'], 'disabled')
        self.assertEqual(result['selection']['no_skip_parallel_over_no_skip_serial_ratio'], 2)
        for name in ('against_current_default', 'against_no_skip_serial'):
            self.assertEqual(len(result[name]['configurations']), 4)

    def test_disabled_mode_must_have_every_output(self):
        rows = fixture()
        row = next(r for r in rows if r['frame_skip'] == 'disabled')
        row.update(emitted=47, decoded=47, skipped=1)
        row['vcl_counts'].pop()
        with self.assertRaisesRegex(ValueError, 'lost audit inputs'):report.compare(rows)

    def test_quality_or_bytes_cannot_be_hidden_by_parallel_speed(self):
        for metric in ('bytes', 'rgb_mae', 'edge_gradient_mae', 'ink_rgb_mae'):
            rows = fixture()
            for r in rows:
                if (r['slices'], r['frame_skip']) == ('2', 'disabled'):
                    for sample in r['samples']:sample[metric] = 1000
                    if metric == 'bytes':r['bytes'] = 48000
            self.assertFalse(report.compare(rows)['selection']['recommendable'])

    def test_no_gain_is_not_recommendable(self):
        rows = fixture()
        for r in rows:
            r['encode_seconds'] = .48
            for sample in r['samples']:sample['encode_us'] = 10000
        self.assertFalse(report.compare(rows)['selection']['recommendable'])

    def test_beating_slow_no_skip_serial_is_not_enough_to_beat_defaults(self):
        rows = fixture()
        for r in rows:
            seconds = .96 if r['slices'] == 'single' and r['frame_skip'] == 'disabled' else (.6 if r['slices'] == '2' and r['frame_skip'] == 'disabled' else .48)
            r['encode_seconds'] = seconds
            for sample in r['samples']:sample['encode_us'] = seconds*1e6/48
        selection = report.compare(rows)['selection']
        self.assertGreater(selection['no_skip_parallel_over_no_skip_serial_ratio'], 1.1)
        self.assertLess(selection['no_skip_parallel_over_current_default_ratio'], 1)
        self.assertFalse(selection['recommendable'])

    def test_malformed_matrix_or_missing_worker_slice_evidence_fails(self):
        for mutate in (lambda r:r.pop(), lambda r:r.append(copy.deepcopy(r[0])), lambda r:r[0].update(vcl_counts=[8]*48), lambda r:r[0].update(encode_process_cpu_seconds=float('nan')), lambda r:r[0].update(frame_skip='off')):
            rows = fixture(); mutate(rows)
            with self.assertRaises(ValueError):report.compare(rows)
