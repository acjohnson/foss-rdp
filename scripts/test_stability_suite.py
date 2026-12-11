import importlib.util
import os
from pathlib import Path
import unittest
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location('suite', Path(__file__).with_name('stability-suite.py'))
suite = importlib.util.module_from_spec(spec)
spec.loader.exec_module(suite)


class SuiteTests(unittest.TestCase):
    def test_balanced_worker_counts_pass(self):
        log = Mock()
        log.read_text.return_value = 'stream worker acquired\nstream worker released\n'
        self.assertEqual(suite.wait_workers_released(log), {'acquired': 1, 'released': 1})

    def test_detached_worker_is_a_failure(self):
        log = Mock()
        log.read_text.return_value = 'stream worker acquired\n'
        with patch.object(suite.time, 'monotonic', side_effect=[0, 0.1, 2]), patch.object(suite.time, 'sleep'):
            with self.assertRaisesRegex(RuntimeError, 'not reclaimed'):
                suite.wait_workers_released(log, timeout=1)

    def test_no_worker_evidence_is_not_a_pass(self):
        log = Mock()
        log.read_text.return_value = ''
        with patch.object(suite.time, 'monotonic', side_effect=[0, 0.1, 2]), patch.object(suite.time, 'sleep'):
            with self.assertRaises(RuntimeError):
                suite.wait_workers_released(log, timeout=1)

    @unittest.skipUnless(Path('/proc/self/status').exists(), 'Linux resource sampling')
    def test_resource_sampler_reports_current_process(self):
        sample = suite.resources(os.getpid())
        self.assertGreater(sample['rss_kib'], 0)
        self.assertGreaterEqual(sample['threads'], 1)
        self.assertGreaterEqual(sample['fds'], 3)
