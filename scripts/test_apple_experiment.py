import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    'darling_packages', Path(__file__).parent / 'apple/select-darling-packages.py')
packages = importlib.util.module_from_spec(spec)
spec.loader.exec_module(packages)


class PackageSelectionTests(unittest.TestCase):
    def test_cli_closure_excludes_conflicting_gui_and_external_libraries(self):
        entries = {
            'cli.deb': ('darling-cli', 'darling-core (= 1), darling-system, libc6 (>= 2.35)'),
            'core.deb': ('darling-core', 'libfuse2, darling-system | darling-gui'),
            'system.deb': ('darling-system', 'darling-core'),
            'gui.deb': ('darling-gui', 'darling-cli'),
        }
        with tempfile.TemporaryDirectory() as directory:
            for name in entries:
                (Path(directory) / name).touch()
            def field(args, **kwargs):
                name, deps = entries[Path(args[2]).name]
                return name if args[3] == 'Package' else deps
            with patch.object(packages.subprocess, 'check_output', side_effect=field):
                selected = packages.select(directory)
            self.assertEqual({Path(p).name for p in selected}, {'cli.deb', 'core.deb', 'system.deb'})

    def test_missing_cli_is_failure_not_skip(self):
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaises(RuntimeError):
                packages.select(directory)

    def test_duplicate_package_is_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            for name in ('a.deb', 'b.deb'):
                (Path(directory) / name).touch()
            with patch.object(packages.subprocess, 'check_output', return_value='darling-cli'):
                with self.assertRaises(RuntimeError):
                    packages.select(directory)


if __name__ == '__main__':
    unittest.main()
