import importlib.util
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('lifecycle', Path(__file__).with_name('test-texture-lifecycle.py'))
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)


class LifecycleTests(unittest.TestCase):
    def test_bounded_matrix_builds_only_first_probe(self):
        rows = list(probe.commands(3))
        self.assertEqual(len(rows), 12)
        self.assertEqual([p for c, p, cmd in rows[:4]], ['open-close', 'refresh-120', 'restart', 'retained'])
        self.assertEqual(rows[0][2][-2:], ['--target-fps', '60'])
        self.assertNotIn('--skip-build', rows[0][2])
        self.assertIn('--skip-build', rows[4][2])
        for cycles in (0, 21):
            with self.assertRaises(ValueError): list(probe.commands(cycles))

    def test_first_failure_is_preserved_and_never_retried(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            def fail(command, **kwargs):
                source = root/'client-timing-results'
                source.mkdir()
                (source/'viewer.log').write_text('last lifecycle phase')
                return subprocess.CompletedProcess(command, 1)
            with patch.object(probe, 'ROOT', root), patch.object(probe.subprocess, 'run', side_effect=fail) as run:
                with self.assertRaises(RuntimeError): probe.run(3, root/'output')
                self.assertEqual(run.call_count, 1)
            rows = json.loads((root/'output/execution.json').read_text())
            self.assertEqual(rows[0]['returncode'], 1)
            self.assertEqual((root/'output/00-open-close/evidence/viewer.log').read_text(), 'last lifecycle phase')

    def test_success_retains_all_attempts_and_rejects_output_reuse(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            with patch.object(probe, 'ROOT', root), patch.object(probe.subprocess, 'run', return_value=subprocess.CompletedProcess([], 0)) as run:
                probe.run(1, root/'output')
                self.assertEqual(run.call_count, 4)
                self.assertEqual(len(json.loads((root/'output/execution.json').read_text())), 4)
                with self.assertRaises(FileExistsError): probe.run(1, root/'output')

    def test_timeout_is_failure_with_execution_ledger(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            with patch.object(probe, 'ROOT', root), patch.object(probe.subprocess, 'run', side_effect=subprocess.TimeoutExpired([], 420)):
                with self.assertRaises(RuntimeError): probe.run(1, root/'output')
            self.assertTrue(json.loads((root/'output/execution.json').read_text())[0]['timeout'])
