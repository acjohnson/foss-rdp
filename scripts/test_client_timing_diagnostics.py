import importlib.util
from pathlib import Path
import subprocess
import unittest

spec = importlib.util.spec_from_file_location('timing_probe', Path(__file__).with_name('test-client-timing.py'))
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)


class ProbeDiagnosticsTests(unittest.TestCase):
    def test_signal_exit_is_visible(self):
        result = subprocess.CompletedProcess([], -11, 'timing report', 'native error')
        message = probe.probe_failure(result, 'viewer.log')
        self.assertIn('returncode=-11', message)
        self.assertIn('viewer.log', message)
        self.assertIn('native error', message)

    def test_large_report_does_not_hide_explicit_failure(self):
        result = subprocess.CompletedProcess([], 1, 'FRDP_CLIENT_TIMING_FAILURE teardown failed\n' + 'x' * 4000, '')
        self.assertIn('teardown failed', probe.probe_failure(result, 'viewer.log'))

    def test_diagnostics_import_without_unix_resource(self):
        # Simulate Windows, where importing resource is unsupported, even when
        # running this regression test on a Linux development machine.
        import sys
        from unittest.mock import patch
        with patch.dict(sys.modules, {'resource': None}):
            portable = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(portable)
            result = subprocess.CompletedProcess([], 1, 'failure', '')
            self.assertIn('returncode=1', portable.probe_failure(result, 'viewer.log'))
