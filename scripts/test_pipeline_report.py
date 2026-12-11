import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('pipeline', Path(__file__).with_name('pipeline-report.py'))
pipeline = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pipeline)


class PipelineReportTests(unittest.TestCase):
    def stream(self, **overrides):
        return dict(capture_attempts=150, native_damage_skipped=144,
                    unchanged_skipped=0, keyframes=6, encoded_frames=6, **overrides)

    def test_extracts_structured_summaries_not_other_logs(self):
        self.assertEqual(pipeline.summaries('INFO M4_PIPELINE_JSON {"encoded_frames":6}\nother\n'), [{'encoded_frames': 6}])

    def test_static_suppression_and_changes_pass(self):
        changing = self.stream()
        changing['encoded_frames'] = 25
        pipeline.verify_damage([self.stream()], changing)

    def test_missing_refresh_or_missing_damage_is_not_a_pass(self):
        for key, value in [('keyframes', 0), ('native_damage_skipped', 0)]:
            static = self.stream()
            static[key] = value
            with self.assertRaises(RuntimeError):
                pipeline.verify_damage([static], self.stream())

    def test_frozen_changing_stream_fails(self):
        with self.assertRaises(RuntimeError):
            pipeline.verify_damage([self.stream()], self.stream())
