import importlib.util
from pathlib import Path
import plistlib
import struct
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('ios_app', Path(__file__).parent / 'apple/audit-ios-app.py')
ios = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ios)


def macho(kind=6, platform=2, dependency=None, rpath=None, symbol='_frdp_version'):
    commands = [struct.pack('<6I', 0x32, 24, platform, 17 << 16, 17 << 16, 0)]
    for command, text in ((0xc, dependency), (0x8000001c, rpath)):
        if text:
            size = (12 + len(text.encode()) + 1 + 7) // 8 * 8
            commands.append((struct.pack('<3I', command, size, 12) + text.encode() + b'\0').ljust(size, b'\0'))
    strings = b'\0' + symbol.encode() + b'\0'
    offset = 32 + sum(map(len, commands)) + 24
    commands.append(struct.pack('<6I', 2, 24, offset, 1, offset + 16, len(strings)))
    return (struct.pack('<8I', 0xfeedfacf, 0x100000c, 0, kind, len(commands), sum(map(len, commands)), 1, 0)
            + b''.join(commands) + struct.pack('<IBBHQ', 1, 0xf, 1, 0, 100) + strings)


class IOSAppTests(unittest.TestCase):
    def test_actual_symbol_table_is_read(self):
        result, exports = ios.binary(macho(kind=2), 2)
        self.assertEqual(exports, {'_frdp_version'})
        self.assertEqual(result['filetype'], 'MH_EXECUTE')

    def test_platform_kind_and_dependency_rejection(self):
        for data in (macho(platform=1), macho(platform=7), macho(kind=1),
                     macho(dependency='/tmp/build/lib.dylib'), macho(dependency='@rpath/missing.dylib'),
                     macho(rpath='/usr/local/lib'), macho(dependency='/usr/lib/../tmp/lib.dylib')):
            with self.assertRaises(ValueError):
                ios.binary(data, 6)

    def test_truncated_symbols_rejected(self):
        with self.assertRaises(ValueError):
            ios.binary(macho()[:-1], 6)

    def fixture(self, root):
        app = root / 'Payload/foss_rdp_client.app'
        app.mkdir(parents=True)
        info = {'CFBundleExecutable':'foss_rdp_client', 'CFBundlePackageType':'APPL',
                'MinimumOSVersion':'17.0', 'UIDeviceFamily':[1,2],
                'CFBundleSupportedPlatforms':['iPhoneOS'], 'NSLocalNetworkUsageDescription':'Connect'}
        (app / 'Info.plist').write_bytes(plistlib.dumps(info))
        (app / 'foss_rdp_client').write_bytes(macho(kind=2, dependency='@rpath/Flutter.framework/Flutter', rpath='@executable_path/Frameworks'))
        for name in ('App', 'Flutter'):
            framework = app / 'Frameworks' / (name + '.framework')
            framework.mkdir(parents=True)
            (framework / name).write_bytes(macho())
            (framework / 'Info.plist').write_bytes(plistlib.dumps({'CFBundleExecutable':name,'CFBundlePackageType':'FMWK'}))
        for name in ('Frameworks/App.framework/flutter_assets/AssetManifest.bin', 'LICENSE', 'BUILD-VALIDATION.md',
                     'AppIcon60x60@2x.png', 'AppIcon60x60@3x.png'):
            path = app / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b'resource')
        header = root / 'api.h'
        header.write_text('const char *frdp_version(void);')
        return app, header

    def test_complete_app_and_missing_export_rejection(self):
        with tempfile.TemporaryDirectory() as directory:
            app, header = self.fixture(Path(directory))
            self.assertEqual(ios.audit(app, header)['public_ffi_exports'], 1)
            header.write_text('void frdp_new_api(void);')
            with self.assertRaises(ValueError):
                ios.audit(app, header)

    def test_debug_staticlib_symlink_and_missing_resources_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            app, header = self.fixture(Path(directory))
            for name in ('kernel_blob.bin', 'libffi.a', 'app.dill'):
                path = app / name
                path.write_bytes(b'bad')
                with self.assertRaises(ValueError):
                    ios.audit(app, header)
                path.unlink()
            (app / 'escape').symlink_to('/tmp')
            with self.assertRaises(ValueError):
                ios.audit(app, header)
            (app / 'escape').unlink()
            (app / 'LICENSE').unlink()
            with self.assertRaises(ValueError):
                ios.audit(app, header)


if __name__ == '__main__':
    unittest.main()
