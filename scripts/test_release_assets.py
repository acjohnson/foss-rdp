import importlib.util
from pathlib import Path
import tempfile
import unittest

spec = importlib.util.spec_from_file_location('release_assets', Path(__file__).with_name('collect-release-assets.py'))
assets = importlib.util.module_from_spec(spec)
spec.loader.exec_module(assets)


class ReleaseAssetsTests(unittest.TestCase):
    def fixture(self, root):
        for index, name in enumerate(sorted(assets.FIXED | {'foss-rdp-0.0.1-linux-x86_64.tar.gz', 'foss-rdp-0.0.1-linux-aarch64.tar.gz', 'foss-rdp-0.0.1-windows-x86_64.zip', 'foss-rdp-0.0.1-macos-arm64.tar.gz'})):
            path = root / ('artifact-' + str(index)) / name
            path.parent.mkdir()
            path.write_bytes(b'archive')
        return root

    def test_complete_set_excludes_sdk_audit_evidence(self):
        with tempfile.TemporaryDirectory() as directory:
            root = self.fixture(Path(directory))
            for name in assets.EVIDENCE:
                evidence = root / name / 'sdk-license.txt'
                evidence.parent.mkdir()
                evidence.write_text('not a release')
            self.assertEqual(len(assets.collect(root)), 9)

    def test_missing_ios_cannot_publish(self):
        with tempfile.TemporaryDirectory() as directory:
            root = self.fixture(Path(directory))
            next(root.rglob('*.ipa')).unlink()
            with self.assertRaises(ValueError):
                assets.collect(root)

    def test_missing_native_macos_cannot_publish(self):
        with tempfile.TemporaryDirectory() as directory:
            root = self.fixture(Path(directory))
            next(root.rglob('*-macos-arm64.tar.gz')).unlink()
            with self.assertRaises(ValueError):
                assets.collect(root)

    def test_missing_native_arm64_linux_cannot_publish(self):
        with tempfile.TemporaryDirectory() as directory:
            root = self.fixture(Path(directory))
            next(root.rglob('*-linux-aarch64.tar.gz')).unlink()
            with self.assertRaises(ValueError):
                assets.collect(root)

    def test_macos_version_or_architecture_mismatch_rejected(self):
        for replacement in ('foss-rdp-0.0.2-macos-arm64.tar.gz', 'foss-rdp-0.0.1-macos-x86_64.tar.gz'):
            with tempfile.TemporaryDirectory() as directory:
                root = self.fixture(Path(directory))
                archive = next(root.rglob('*-macos-arm64.tar.gz'))
                archive.rename(archive.with_name(replacement))
                with self.assertRaises(ValueError):
                    assets.collect(root)

    def test_obsolete_zip_static_archive_and_duplicate_fail_closed(self):
        for name in ('foss-rdp-flutter-ios-unsigned.zip', 'libfoss_rdp_ffi.a', 'foss-rdp-flutter-ios-unsigned.ipa'):
            with tempfile.TemporaryDirectory() as directory:
                root = self.fixture(Path(directory))
                (root / name).write_bytes(b'not accepted')
                with self.assertRaises(ValueError):
                    assets.collect(root)

    def test_empty_archive_and_mixed_versions_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = self.fixture(Path(directory))
            ipa = next(root.rglob('*.ipa'))
            ipa.write_bytes(b'')
            with self.assertRaises(ValueError):
                assets.collect(root)
            ipa.write_bytes(b'archive')
            windows = next(root.rglob('foss-rdp-0.0.1-windows*'))
            windows.rename(windows.with_name('foss-rdp-0.0.2-windows-x86_64.zip'))
            with self.assertRaises(ValueError):
                assets.collect(root)
