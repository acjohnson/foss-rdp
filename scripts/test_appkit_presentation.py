import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('appkit_presentation', Path(__file__).parent / 'apple/probe-appkit-presentation.py')
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)


class AppKitPresentationTests(unittest.TestCase):
    def test_requires_actual_saturated_red_and_blue_not_gray_or_clear(self):
        self.assertEqual(probe.visible_phase([255, 0, 0]), 'red')
        self.assertEqual(probe.visible_phase([0, 0, 255]), 'blue')
        for rgb in ([236, 236, 236], [0, 0, 0], [200, 0, 0], [255, 40, 0], [255, 0, 40], [0, 0], []):
            with self.subTest(rgb=rgb):
                self.assertIsNone(probe.visible_phase(rgb))

    def test_each_independent_positive_control_is_required(self):
        results = {name: {'passed': True} for name in probe.REQUIRED_CONTROLS}
        probe.validate_controls(results)
        for name in probe.REQUIRED_CONTROLS:
            with self.subTest(missing=name):
                partial = dict(results)
                del partial[name]
                with self.assertRaises(AssertionError):
                    probe.validate_controls(partial)
                partial[name] = {'passed': False}
                with self.assertRaises(AssertionError):
                    probe.validate_controls(partial)

    def test_stock_runtime_diagnostic_cannot_replace_visible_mtk_control(self):
        results = {name: {'passed': True} for name in probe.REQUIRED_CONTROLS}
        results['mtk'] = {'passed': False}
        results['mtk-nested'] = {'passed': False}
        probe.validate_controls(results)
        results['mtk-visible']['passed'] = False
        results['mtk']['passed'] = True
        with self.assertRaises(AssertionError):
            probe.validate_controls(results)
