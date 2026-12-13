"""Regression control for real compatibility-runtime SHM mapping repair."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


class CaptureMemfdTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform.startswith('linux') and shutil.which('cc'), 'Linux runtime C control')
    def test_readonly_mapping_and_invalid_ranges(self):
        root = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as directory:
            binary = str(Path(directory) / 'capture-memfd-test')
            subprocess.run(['cc', '-D_GNU_SOURCE', '-Wall', '-Wextra', '-Werror',
                            str(root / 'scripts/apple/capture-readable-memfd.c'),
                            str(root / 'scripts/apple/capture-memfd-test.c'), '-o', binary], check=True)
            subprocess.run([binary], check=True)
