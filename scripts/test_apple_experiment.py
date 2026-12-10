import importlib.util
from pathlib import Path
import tempfile
import struct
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


spec = importlib.util.spec_from_file_location(
    'static_audit', Path(__file__).parent / 'apple/audit-staticlib.py')
static_audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(static_audit)


class ArchiveAuditTests(unittest.TestCase):
    def archive(self, platform=2, cpu=0x100000c):
        obj = struct.pack('<8I', 0xfeedfacf, cpu, 0, 1, 1, 24, 0, 0)
        obj += struct.pack('<6I', 0x32, 24, platform, 0, 0, 0)
        header = b'example.o/      ' + b'0           ' + b'0     ' + b'0     ' + b'100644  '
        header += str(len(obj)).encode().ljust(10) + b'`\n'
        return b'!<arch>\n' + header + obj

    def test_accepts_arm64_ios_objects(self):
        result = static_audit.audit(self.archive(), 2)
        self.assertEqual(result['arm64_macho_objects'], 1)
        self.assertEqual(result['platforms'], [2])

    def test_rejects_wrong_architecture_or_platform(self):
        for data in (self.archive(cpu=0x1000007), self.archive(platform=1), b'!<arch>\n'):
            with self.assertRaises(ValueError):
                static_audit.audit(data, 2)

    def test_rejects_negative_member_length(self):
        data = bytearray(self.archive())
        data[56:66] = b'-60'.ljust(10)
        with self.assertRaises(ValueError):
            static_audit.audit(bytes(data), 2)

    def test_rejects_truncated_archive(self):
        for size in (1, 9, 60, len(self.archive()) - 1):
            with self.assertRaises(ValueError):
                static_audit.audit(self.archive()[:size], 2)


spec = importlib.util.spec_from_file_location(
    'swift_repair', Path(__file__).parent / 'apple/repair-swift-lfs.py')
swift_repair = importlib.util.module_from_spec(spec)
spec.loader.exec_module(swift_repair)


class SwiftPointerTests(unittest.TestCase):
    def test_pointer_parsing_does_not_accept_arbitrary_content(self):
        digest = 'a' * 64
        value = f'version https://git-lfs.github.com/spec/v1\noid sha256:{digest}\nsize 42\n'.encode()
        self.assertEqual(swift_repair.pointer(value), (digest, 42))
        self.assertIsNone(swift_repair.pointer(b'not a pointer'))
        self.assertIsNone(swift_repair.pointer(value + b'extra'))


if __name__ == '__main__':
    unittest.main()
