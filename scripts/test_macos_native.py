import importlib.util
import os
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('macos_native', Path(__file__).parent / 'apple/audit-macos-native.py')
native = importlib.util.module_from_spec(spec)
spec.loader.exec_module(native)


@unittest.skipUnless(os.name == "posix", "Linux-hosted archive audits require POSIX executable modes and symlinks")
class NativeArchiveTests(unittest.TestCase):
    def test_metal_device_has_one_definition_not_two_common_symbols(self):
        root = Path(__file__).parents[1] / 'vendor/minifb/src/native/macosx'
        import re
        definition = r'^id<MTLDevice> g_metal_device;'
        self.assertEqual(sum(len(re.findall(definition, path.read_text(), re.M)) for path in root.glob('*.m')), 1)
        self.assertIn('extern id<MTLDevice> g_metal_device;', (root/'OSXWindowFrameView.h').read_text())

    def test_macos_fragment_shader_ignores_unused_pixel_high_byte(self):
        source = (Path(__file__).parents[1] / 'vendor/minifb/src/native/macosx/MacMiniFB.m').read_text()
        # minifb's public buffer is 0x00RRGGBB, not RGBA. Forwarding its zero
        # high byte makes the genuine GPU surface transparent in a compositor.
        self.assertIn('return float4(float(colorSample.r), float(colorSample.g), float(colorSample.b), 1.0);', source)
        self.assertNotIn('return float4(colorSample);', source)

    def test_native_viewer_sets_visible_layer_without_forcing_redraws(self):
        source = (Path(__file__).parents[1] / 'vendor/minifb/src/native/macosx/MacMiniFB.m').read_text()
        self.assertIn('view.layer.opacity = 1.0;', source)
        self.assertNotIn('[win display];', source)
        self.assertNotIn('[CATransaction flush];', source)

    def fixture(self, directory, minimum=13 << 16):
        data = struct.pack('<8I', 0xfeedfacf, 0x100000c, 0, 2, 1, 24, 0, 0)
        data += struct.pack('<6I', 0x32, 24, 1, minimum, minimum, 0)
        for name in ('foss-rdp-client', 'foss-rdp-server'):
            path = directory / name
            path.write_bytes(data)
            path.chmod(0o755)
        for name in ('README.md', 'LICENSE', 'BUILD-VALIDATION.md'):
            (directory / name).write_text('explicit validation boundaries')
        return directory

    def result(self, **changes):
        result = dict(filetype=2, dependencies=['/usr/lib/libSystem.B.dylib'], rpaths=[], verified_code_hash_slots=10)
        result.update(changes)
        return result

    def test_inventory_and_native_validation_scope(self):
        with tempfile.TemporaryDirectory() as temp:
            root = self.fixture(Path(temp))
            # Signature parsing is independently tested in test_apple_experiment.
            with patch.object(native.bundle, 'macho', return_value=self.result()) as audit:
                result = native.audit(root)
            self.assertEqual(audit.call_count, 2)
            self.assertIn('no ARM execution claim', result['scope'])
            (root / 'libffi.a').write_bytes(b'not an executable')
            with patch.object(native.bundle, 'macho', return_value=self.result()), self.assertRaises(ValueError):
                native.audit(root)

    def test_dylib_sdk_path_rpath_and_bad_deployment_are_rejected(self):
        for changes in ({'filetype':6}, {'dependencies':['/tmp/sdk/lib/libSystem.dylib']},
                        {'rpaths':['/usr/local/lib']}, {'dependencies':['/usr/lib/../tmp/evil.dylib']}):
            with tempfile.TemporaryDirectory() as temp:
                root = self.fixture(Path(temp))
                with patch.object(native.bundle, 'macho', return_value=self.result(**changes)), self.assertRaises(ValueError):
                    native.audit(root)
        with tempfile.TemporaryDirectory() as temp:
            root = self.fixture(Path(temp), minimum=14 << 16)
            with patch.object(native.bundle, 'macho', return_value=self.result()), self.assertRaises(ValueError):
                native.audit(root)

    def test_missing_signature_or_wrong_architecture_cannot_pass(self):
        with tempfile.TemporaryDirectory() as temp:
            root = self.fixture(Path(temp))
            with self.assertRaises(ValueError):
                native.audit(root)
            (root/'foss-rdp-client').write_bytes(b'\x7fELF' + bytes(100))
            with self.assertRaises(ValueError):
                native.audit(root)

    def test_non_executable_or_symlink_cannot_pass(self):
        with tempfile.TemporaryDirectory() as temp:
            root = self.fixture(Path(temp))
            (root/'foss-rdp-client').chmod(0o644)
            with self.assertRaises(ValueError):
                native.audit(root)
            (root/'foss-rdp-client').unlink()
            (root/'foss-rdp-client').symlink_to(root/'foss-rdp-server')
            with self.assertRaises(ValueError):
                native.audit(root)
