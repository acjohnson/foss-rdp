import copy
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('report', Path(__file__).with_name('client-load-report.py'))
report = importlib.util.module_from_spec(spec)
spec.loader.exec_module(report)


def fixture():
    distribution = dict(samples=100, mean_us=100, p95_upper_us=250)
    native = dict(decoded_frames=100, polled_frames=90, decoded_frames_superseded=10,
                  decode=distribution, decoded_queue_residence=distribution)
    dart = dict(image_callbacks=90, **{key: distribution for key in (
        'rgba_copy', 'rgba_to_ui_image_callback', 'image_ready_to_framework_frame_end', 'viewer_active_flutter_build', 'viewer_active_flutter_raster')})
    return {name: copy.deepcopy(dict(native=native, dart_flutter=dart, elapsed_ms=15000,
                                               synthetic_ui_image_distinct_tiles=32))
            for name in ('idle', 'changing', 'cpu-contention', 'tiled-changing')}


class LoadReportTests(unittest.TestCase):
    def test_reports_stage_bounds_without_summing(self):
        rows = report.summarize(fixture())
        self.assertEqual(len(rows), 4)
        self.assertEqual(rows[0]['superseded'], 10)
        self.assertEqual(rows[0]['stages']['decode']['p95_upper_us'], 250)

    def test_missing_scenario_rejected(self):
        value = fixture()
        del value['idle']
        with self.assertRaises(ValueError):
            report.summarize(value)

    def test_sparse_changing_workload_rejected(self):
        value = fixture()
        value['changing']['native']['decoded_frames'] = 3
        with self.assertRaises(ValueError):
            report.summarize(value)

    def test_short_run_rejected(self):
        value = fixture()
        value['idle']['elapsed_ms'] = 100
        with self.assertRaises(ValueError):
            report.summarize(value)

    def test_uniform_tiled_image_rejected(self):
        value = fixture()
        value['tiled-changing']['synthetic_ui_image_distinct_tiles'] = 1
        with self.assertRaises(ValueError):
            report.summarize(value)

    def test_missing_tiled_evidence_rejected(self):
        value = fixture()
        del value['tiled-changing']['synthetic_ui_image_distinct_tiles']
        with self.assertRaises(ValueError):
            report.summarize(value)
