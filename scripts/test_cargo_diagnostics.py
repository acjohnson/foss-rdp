"""Regression tests for the Cargo wrapper, including Windows code pages."""

import json
import os
from pathlib import Path
import subprocess
import sys
import unittest


WRAPPER = Path(__file__).with_name("cargo-diagnostics.py")


def run_fake_cargo(stdout: bytes, stderr: bytes, status: int) -> subprocess.CompletedProcess:
    # Write raw bytes so the child is independent of Python's console encoding.
    fake = (
        "import sys; "
        f"sys.stdout.buffer.write({stdout!r}); "
        f"sys.stderr.buffer.write({stderr!r}); "
        f"sys.exit({status})"
    )
    env = os.environ.copy()
    # Reproduce a legacy Windows-style default code page, and also ensure the
    # wrapper can print non-ASCII diagnostics when its output is redirected.
    env.update(PYTHONIOENCODING="cp1252", PYTHONUTF8="0")
    return subprocess.run(
        [sys.executable, str(WRAPPER), sys.executable, "-c", fake],
        env=env,
        capture_output=True,
        check=False,
    )


class CargoDiagnosticsTest(unittest.TestCase):
    def test_utf8_json_error_is_rendered_with_legacy_console_encoding(self):
        message = {
            "reason": "compiler-message",
            "message": {
                "level": "error",
                "rendered": "error: failed to compile 🚀",
                "spans": [{"is_primary": True, "file_name": "src/main.rs", "line_start": 7}],
            },
        }
        payload = (json.dumps(message, ensure_ascii=False) + "\n").encode("utf-8")
        result = run_fake_cargo(payload, b"", 1)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("::error file=src/main.rs,line=7::error: failed to compile 🚀", result.stdout.decode("utf-8"))

    def test_invalid_utf8_does_not_mask_failure(self):
        result = run_fake_cargo(b"not json \x90\n", b"error: invalid byte \xff\n", 7)
        output = result.stdout.decode("utf-8")
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertIn("error: invalid byte \ufffd", output)
        self.assertIn("Cargo command failed", output)

    def test_success_is_not_reported_as_failure(self):
        result = run_fake_cargo("build ✓\n".encode("utf-8"), b"", 0)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(b"Cargo completed successfully.", result.stdout)


if __name__ == "__main__":
    unittest.main()
