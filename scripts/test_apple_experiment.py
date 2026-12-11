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


spec = importlib.util.spec_from_file_location(
    'macho_rename', Path(__file__).parent / 'apple/rename-macho-id.py')
macho_rename = importlib.util.module_from_spec(spec)
spec.loader.exec_module(macho_rename)


class MachOIdentityTests(unittest.TestCase):
    def dylib(self):
        name = b'/usr/lib/Metal\0\0'
        command = struct.pack('<6I', 0xd, 24 + len(name), 24, 0, 0, 0) + name
        # Include an unrelated load command which must remain unchanged.
        command += struct.pack('<4I', 0x1e, 16, 0, 0)
        header = struct.pack('<8I', 0xfeedfacf, 0x1000007, 3, 6, 2, len(command), 0, 0)
        return header + command + b'PAYLOAD-Metal-UNCHANGED'

    def test_thin_changes_only_id_bytes(self):
        data = self.dylib()
        expected = data.replace(b'/usr/lib/Metal', b'/usr/lib/MtlBk')
        self.assertEqual(macho_rename.rename(data, '/usr/lib/Metal', '/usr/lib/MtlBk'), expected)

    def test_fat_changes_each_slice_without_layout_changes(self):
        item = self.dylib()
        data = struct.pack('>II', 0xcafebabe, 2)
        data += struct.pack('>5I', 0x1000007, 3, 48, len(item), 0)
        data += struct.pack('>5I', 0x100000c, 0, 48 + len(item), len(item), 0)
        data += item + item
        changed = macho_rename.rename(data, '/usr/lib/Metal', '/usr/lib/MtlBk')
        self.assertEqual(changed, data.replace(b'/usr/lib/Metal', b'/usr/lib/MtlBk'))

    def test_wrong_id_length_and_truncation_fail(self):
        for data, old, new in ((self.dylib(), '/usr/lib/Metal', 'short'),
                               (self.dylib(), '/usr/lib/Other', '/usr/lib/MtlBk'),
                               (self.dylib()[:40], '/usr/lib/Metal', '/usr/lib/MtlBk')):
            with self.assertRaises(ValueError):
                macho_rename.rename(data, old, new)


spec = importlib.util.spec_from_file_location(
    'flutter_app_audit', Path(__file__).parent / 'apple/audit-flutter-app.py')
flutter_app_audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(flutter_app_audit)


class FlutterAppBoundaryTests(unittest.TestCase):
    def test_success_is_not_presentation_or_release_proof(self):
        text = '\n'.join(flutter_app_audit.REQUIRED)
        result = flutter_app_audit.audit(text)
        self.assertTrue(result['passed'])
        self.assertFalse(result['visible_presentation_proven'])
        self.assertFalse(result['hardware_or_x11_input_proven'])
        self.assertFalse(result['release_build_proven'])

    def test_every_marker_is_required(self):
        for missing in flutter_app_audit.REQUIRED:
            with self.subTest(missing=missing):
                text = '\n'.join(m for m in flutter_app_audit.REQUIRED if m != missing)
                self.assertFalse(flutter_app_audit.audit(text)['passed'])

    def test_error_widget_or_unhandled_error_cannot_pass(self):
        for indicator in flutter_app_audit.ERRORS:
            with self.subTest(indicator=indicator):
                text = '\n'.join(flutter_app_audit.REQUIRED) + '\n' + indicator
                self.assertFalse(flutter_app_audit.audit(text)['passed'])

    def test_prefixed_flutter_logs_and_nonmatching_suffix(self):
        text = '\n'.join('flutter: ' + m for m in flutter_app_audit.REQUIRED)
        self.assertTrue(flutter_app_audit.audit(text)['passed'])
        self.assertFalse(flutter_app_audit.audit(text.replace(
            'FRDP_DART_MAIN_ENTERED', 'FRDP_DART_MAIN_ENTERED_FAKE'))['passed'])


spec = importlib.util.spec_from_file_location(
    'metallib_extract', Path(__file__).parent / 'apple/extract-metallibs.py')
metallib_extract = importlib.util.module_from_spec(spec)
spec.loader.exec_module(metallib_extract)


class EmbeddedMetalLibraryTests(unittest.TestCase):
    def library(self):
        header = b'MTLB' + bytes(12) + struct.pack('<Q', 100)
        header += struct.pack('<8Q', 88, 4, 92, 0, 92, 0, 92, 8)
        return header + bytes(4) + b'BITCODE!'

    def test_bounded_embedded_records_and_deduplication(self):
        blob = self.library()
        records = list(metallib_extract.libraries(b'prefix' + blob + blob))
        self.assertEqual(len(records), 1)
        self.assertEqual(records[0][0], 6)
        self.assertEqual(records[0][2], blob)

    def test_invalid_sizes_sections_and_truncation_are_not_payloads(self):
        blob = bytearray(self.library())
        for index, value in ((16, 101), (24, 1), (32, 100), (72, 101), (80, 0)):
            changed = bytearray(blob)
            struct.pack_into('<Q', changed, index, value)
            self.assertEqual(list(metallib_extract.libraries(changed)), [])
        for size in (3, 87, 99):
            self.assertEqual(list(metallib_extract.libraries(blob[:size])), [])


spec = importlib.util.spec_from_file_location(
    'release_bundle_audit', Path(__file__).parent / 'apple/audit-release-bundle.py')
release_bundle_audit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release_bundle_audit)


class ReleaseCodeSignatureTests(unittest.TestCase):
    def directory(self, data=b'actual executable code', metadata=b'plist'):
        import hashlib
        special = hashlib.sha256(metadata).digest()
        digest = hashlib.sha256(data).digest()
        hash_offset = 44 + 8 + len(special)
        size = hash_offset + len(digest)
        header = struct.pack('>9I', 0xfade0c02, size, 0x20001, 2, hash_offset,
                             44, 1, 1, len(data))
        header += struct.pack('4B', 32, 2, 0, 12) + bytes(4)
        return header + b'fixture\0' + special + digest

    def test_actual_code_page_and_metadata_hashes(self):
        data = b'actual executable code'
        directory = self.directory(data)
        self.assertEqual(release_bundle_audit.code_directory(data, directory, {1:b'plist'}), 1)
        for changed, metadata in ((b'tampered executable!!', b'plist'), (data, b'tampered plist')):
            with self.assertRaises(ValueError):
                release_bundle_audit.code_directory(changed, directory, {1:metadata})

    def test_rejects_unsigned_truncated_and_invalid_bounds(self):
        directory = self.directory()
        for offset, value in ((12,0), (16,0xffffffff), (28,2), (32,0xffffffff)):
            changed = bytearray(directory)
            struct.pack_into('>I', changed, offset, value)
            with self.assertRaises(ValueError):
                release_bundle_audit.code_directory(b'actual executable code', changed)
        with self.assertRaises(ValueError):
            release_bundle_audit.code_directory(b'actual executable code', directory[:-1])

    def test_rejects_elf_fat_and_wrong_cpu_instead_of_renaming(self):
        for data in (b'\x7fELF'+bytes(100), b'\xca\xfe\xba\xbe'+bytes(100),
                     struct.pack('<8I', 0xfeedfacf, 0x1000007, 3, 2, 0, 0, 0, 0)):
            with self.assertRaises(ValueError):
                release_bundle_audit.macho(data)


if __name__ == '__main__':
    unittest.main()
