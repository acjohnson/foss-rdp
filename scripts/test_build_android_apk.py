import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('apk', Path(__file__).with_name('build-android-apk.py'))
apk = importlib.util.module_from_spec(spec)
spec.loader.exec_module(apk)

LIMIT = ("Could not GET 'https://repo.maven.apache.org/maven2/org/jetbrains/kotlin/bom.pom'. "
         'Received status code 429 from server: Too Many Requests\n')


class AndroidBuildTests(unittest.TestCase):
    def run_build(self, outcomes):
        calls, waits = [], []
        with tempfile.TemporaryDirectory() as directory:
            def run(log):
                code, text = outcomes[len(calls)]
                calls.append(log.name)
                log.write_text(text)
                return code
            code = apk.build(Path(directory), run, waits.append)
            logs = [path.read_text() for path in sorted(Path(directory).glob('*.log'))]
        return code, calls, waits, logs

    def test_success_is_not_retried(self):
        code, calls, waits, _ = self.run_build([(0, 'built')])
        self.assertEqual((code, len(calls), waits), (0, 1, []))

    def test_rate_limit_backs_off_and_preserves_each_log(self):
        code, calls, waits, logs = self.run_build([(1, LIMIT), (1, LIMIT), (0, 'built')])
        self.assertEqual((code, len(calls), waits), (0, 3, [30, 60]))
        self.assertEqual(logs, [LIMIT, LIMIT, 'built'])

    def test_persistent_rate_limit_fails_after_three_attempts(self):
        code, calls, waits, _ = self.run_build([(7, LIMIT)] * 3)
        self.assertEqual((code, len(calls), waits), (7, 3, [30, 60]))

    def test_real_errors_are_not_retried(self):
        for text in ['Compilation failed', 'Could not resolve plugin',
                     LIMIT.replace('429', '404'), LIMIT.replace('429', '401'),
                     'HTTP 429 from unrelated service',
                     LIMIT.replace('repo.maven.apache.org', 'unrelated.example')]:
            with self.subTest(text=text):
                code, calls, waits, _ = self.run_build([(1, text)])
                self.assertEqual((code, len(calls), waits), (1, 1, []))

    def test_compile_failure_after_rate_limit_stops_retrying(self):
        code, calls, waits, _ = self.run_build([(1, LIMIT), (2, 'compile error')])
        self.assertEqual((code, len(calls), waits), (2, 2, [30]))

    def test_failure_is_not_accepted_because_an_old_apk_exists(self):
        code, _, _, _ = self.run_build([(1, 'build failed')])
        self.assertEqual(code, 1)

    def test_large_log_search_is_bounded_and_accepts_final_diagnostic(self):
        code, calls, waits, _ = self.run_build([(1, 'x' * (2 * 1024 * 1024) + '\n' + LIMIT), (0, 'built')])
        self.assertEqual((code, len(calls), waits), (0, 2, [30]))
