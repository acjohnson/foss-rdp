import copy
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('refresh', Path(__file__).with_name('high-refresh-report.py'))
refresh = importlib.util.module_from_spec(spec)
spec.loader.exec_module(refresh)


def fixture():
    reports = {}
    for target in (60, 90, 120):
        native = dict(decoded_frames=150, decoded_frames_superseded=10, decode_errors=0)
        dart = dict(image_callbacks=120, images_submitted_to_framework=110,
                    poll_ticks_while_image_pending=20)
        for name in refresh.STAGES:
            (native if name in refresh.STAGES[:2] else dart)[name] = dict(samples=100, p95_upper_us=20000)
        reports[target] = dict(target_fps=target, encoder_preset="balanced", elapsed_ms=15000, native=native, dart_flutter=dart,
                               source=dict(target_fps=target, elapsed_seconds=15, updates=150),
                               synthetic_ui_image_distinct_tiles=32,
                               viewer_process_cpu_seconds=12, server_process_cpu_seconds=18,
                               headless=dict(decoded_frames=120, elapsed_seconds=4, decoded_hz=30))
    for report in reports.values():
        pipeline = dict(encoded_frames=120, **{name: dict(samples=120, mean_us=10, p95_upper_us=100)
                        for name in ('capture_or_damage_poll', 'pixel_compare', 'encode', 'queue_reservation_wait')})
        report['server_pipeline'] = dict(viewer=copy.deepcopy(pipeline), headless=copy.deepcopy(pipeline))
    return reports


class HighRefreshTests(unittest.TestCase):
    def test_actual_throughput_not_target_is_reported(self):
        rows = refresh.summarize(fixture())
        self.assertEqual(rows[-1]['target_fps'], 120)
        self.assertEqual(rows[-1]['decoded_hz'], 10)
        self.assertEqual(rows[-1]['headless_decode_hz'], 30)
        self.assertEqual(rows[-1]['image_callback_hz'], 8)
        self.assertEqual(rows[-1]['source_update_hz'], 10)
        self.assertEqual(rows[-1]['server_cpu_core_equivalents'], 1.2)

    def test_missing_or_mislabeled_target_rejected(self):
        value = fixture()
        del value[90]
        with self.assertRaises(ValueError):
            refresh.summarize(value)
        value = fixture()
        value[90]['target_fps'] = 120
        with self.assertRaises(ValueError):
            refresh.summarize(value)

    def test_missing_source_visual_or_stage_coverage_rejected(self):
        for key, val in [('elapsed_ms', 100), ('synthetic_ui_image_distinct_tiles', 1)]:
            value = fixture()
            value[120][key] = val
            with self.assertRaises(ValueError):
                refresh.summarize(value)
        for name in refresh.STAGES:
            value = copy.deepcopy(fixture())
            (value[120]['native'] if name in refresh.STAGES[:2] else value[120]['dart_flutter'])[name]['samples'] = 0
            with self.assertRaises(ValueError):
                refresh.summarize(value)

    def test_frozen_source_and_decode_failure_rejected(self):
        value = fixture()
        value[120]['source']['updates'] = 1
        with self.assertRaises(ValueError):
            refresh.summarize(value)
        value = fixture()
        value[120]['native']['decode_errors'] = 1
        with self.assertRaises(ValueError):
            refresh.summarize(value)

    def test_missing_server_stage_is_not_accepted_as_zero_cost(self):
        value = fixture()
        value[120]['server_pipeline']['headless']['encode']['p95_upper_us'] = None
        with self.assertRaises(ValueError):
            refresh.summarize(value)

    def test_preset_cannot_be_silently_mislabeled(self):
        with self.assertRaises(ValueError):
            refresh.summarize(fixture(), 'fast')
        value = fixture()
        for report in value.values():
            report['encoder_preset'] = 'fast'
        self.assertTrue(all(row['encoder_preset'] == 'fast' for row in refresh.summarize(value, 'fast')))
