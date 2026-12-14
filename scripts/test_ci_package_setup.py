import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


@unittest.skipIf(os.name == 'nt', 'Bash setup wrapper runs on Linux')
class PackageSetupTests(unittest.TestCase):
    def run_fixture(self, fail):
        with tempfile.TemporaryDirectory() as td:
            path = Path(td)
            # Simulate timeout's result; never invoke apt, sudo, or real timers.
            timeout = path/'timeout'
            timeout.write_text('#!/bin/bash\necho "$*" >> "$CALL_LOG"\n'
                               'if [[ "$*" == *"$FAIL_PHASE"* ]]; then echo "fixture apt failure"; exit 124; fi\n')
            timeout.chmod(0o755)
            result = subprocess.run(['bash', str(ROOT/'scripts/install-ci-packages.sh'), 'fixture-package'],
                                    env=dict(os.environ, PATH=td+os.pathsep+os.environ['PATH'],
                                             CALL_LOG=str(path/'calls'), FAIL_PHASE=fail),
                                    capture_output=True, text=True)
            return result, (path/'calls').read_text().splitlines()

    def test_update_timeout_stops_without_install_or_retry(self):
        result, calls = self.run_fixture('update')
        self.assertEqual(result.returncode, 124)
        self.assertEqual(len(calls), 1)
        self.assertIn('CI package setup failed', result.stdout)
        self.assertIn('fixture apt failure', result.stdout)

    def test_install_timeout_is_failure_not_success(self):
        result, calls = self.run_fixture('install')
        self.assertEqual(result.returncode, 124)
        self.assertEqual(len(calls), 2)

    def test_success_bounds_both_commands_and_lock_network_waits(self):
        result, calls = self.run_fixture('never-matches')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(calls), 2)
        self.assertIn('--kill-after=10s 60s', calls[0])
        self.assertIn('--kill-after=10s 240s', calls[1])
        for call in calls:
            self.assertIn('DPkg::Lock::Timeout=30', call)
            self.assertIn('Acquire::Retries=0', call)
            self.assertIn('Acquire::https::Timeout=15', call)
        self.assertIn('fixture-package', calls[1])
        self.assertIn('--no-install-recommends', calls[1])


class QualificationImageTests(unittest.TestCase):
    def test_native_producer_and_consumer_use_same_pinned_image(self):
        text = (ROOT/'.github/workflows/ci.yml').read_text()
        self.assertNotIn('ubuntu-latest', text)
        self.assertIn('os: [ubuntu-24.04, windows-latest]', text)
        qualification = text.split('  linux-qualification:', 1)[1].split('  macos-linux-release:', 1)[0]
        self.assertIn('runs-on: ubuntu-24.04', qualification)
        self.assertIn('timeout-minutes: 6', qualification)
        self.assertIn('packages+=(libgtk-3-dev)', qualification)
        self.assertIn('= flutter-pipeline', qualification)
