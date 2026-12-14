import re
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class FlutterBuildVersionTests(unittest.TestCase):
    def test_stamp_uses_pubspec_version_and_actual_checkout(self):
        commit = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()
        version = re.search(r'^version: (\S+)', (ROOT / 'flutter/pubspec.yaml').read_text(), re.M)[1]
        define = subprocess.check_output([sys.executable, str(ROOT / 'scripts/flutter-build-version.py')],
                                         cwd=ROOT / 'flutter', text=True).strip()
        self.assertEqual(define, f'--dart-define=FOSS_RDP_BUILD_VERSION={version} ({commit[:12]})')

    def test_release_build_entrypoints_use_the_stamp(self):
        for filename in ('.github/workflows/ci.yml', 'scripts/build-android-apk.py',
                         'scripts/apple/prepare-ios-aot.sh', 'scripts/apple/prepare-release-assets.sh'):
            with self.subTest(filename=filename):
                self.assertIn('flutter-build-version.py', (ROOT / filename).read_text())
