import importlib.util
from pathlib import Path
import plistlib
import struct
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('ios_aot', Path(__file__).parent / 'apple/audit-ios-aot.py')
ios = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ios)


def binary(platform=2, cpu=0x100000c, kind=6, minimum=17 << 16):
    return (struct.pack('<8I', 0xfeedfacf, cpu, 0, kind, 1, 24, 0, 0)
            + struct.pack('<6I', 0x32, 24, platform, minimum, minimum, 0))


class IOSAotTests(unittest.TestCase):
    def test_accepts_device_dylib_only(self):
        self.assertEqual(ios.audit_binary(binary())['platform'], 'ios-device')
        for kwargs in ({'platform': 1}, {'platform': 7}, {'cpu': 0x1000007},
                       {'kind': 1}, {'minimum': 18 << 16}):
            with self.assertRaises(ValueError):
                ios.audit_binary(binary(**kwargs))

    def test_rejects_truncation_and_command_bounds(self):
        data = binary()
        for size in (0, 4, 31, 32, 40, 55):
            with self.assertRaises(ValueError):
                ios.audit_binary(data[:size])
        for length in (0, 7, 12, 100):
            bad = bytearray(data)
            struct.pack_into('<I', bad, 36, length)
            with self.assertRaises(ValueError):
                ios.audit_binary(bad)

    def test_rejects_multiple_conflicting_platform_commands(self):
        bad = bytearray(binary())
        struct.pack_into('<2I', bad, 16, 2, 48)
        bad.extend(binary(platform=1)[32:])
        with self.assertRaises(ValueError):
            ios.audit_binary(bad)

    def fixture(self, root):
        engine = root / 'engine/Flutter.xcframework'
        device = engine / 'ios-arm64/Flutter.framework'
        device.mkdir(parents=True)
        (device / 'Flutter').write_bytes(binary())
        (engine / 'Info.plist').write_bytes(plistlib.dumps({'AvailableLibraries': [{
            'SupportedPlatform': 'ios', 'SupportedArchitectures': ['arm64'],
            'LibraryIdentifier': 'ios-arm64', 'LibraryPath': 'Flutter.framework'}]}))
        (root / 'App.framework').mkdir()
        (root / 'App.framework/App').write_bytes(binary())
        (root / 'flutter_assets').mkdir()
        (root / 'flutter_assets/AssetManifest.bin').write_bytes(b'assets')
        (root / 'app.dill').write_bytes(b'kernel')
        (root / 'engine-revision.txt').write_text('a' * 40)
        return device

    def test_complete_intermediate_scope_and_debug_asset_rejection(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.fixture(root)
            self.assertIn('NOT a linked app', ios.audit(root)['scope'])
            (root / 'flutter_assets/kernel_blob.bin').write_bytes(b'debug')
            with self.assertRaises(ValueError):
                ios.audit(root)

    def test_extension_safe_copy_does_not_make_foreground_selection_ambiguous(self):
        import shutil
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.fixture(root)
            shutil.copytree(root / 'engine/Flutter.xcframework',
                            root / 'engine/extension_safe/Flutter.xcframework')
            self.assertEqual(ios.audit(root)['engine']['platform'], 'ios-device')

    def test_wrong_platform_engine_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            device = self.fixture(root)
            (device / 'Flutter').write_bytes(binary(platform=7))
            with self.assertRaises(ValueError):
                ios.audit(root)

    def test_missing_device_engine_is_not_success(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            device = self.fixture(root)
            manifest = device.parent.parent / 'Info.plist'
            manifest.write_bytes(plistlib.dumps({'AvailableLibraries': []}))
            with self.assertRaises(ValueError):
                ios.audit(root)


if __name__ == '__main__':
    unittest.main()
