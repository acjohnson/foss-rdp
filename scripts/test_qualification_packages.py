import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('package_artifact', ROOT/'scripts/qualification-packages.py')
artifact = importlib.util.module_from_spec(spec)
spec.loader.exec_module(artifact)


class PackageArtifactTests(unittest.TestCase):
    def fixture(self, root, profile='base'):
        path = Path(root)/profile
        path.mkdir()
        (path/'fixture.deb').write_bytes(b'fixture')
        manifest = dict(baseline={'image': 'test', 'version': '1'}, requested=artifact.PROFILES[profile],
                        files={'fixture.deb': artifact.digest(path/'fixture.deb')})
        (path/'manifest.json').write_text(json.dumps(manifest))
        return path, manifest

    def test_exact_baseline_and_package_contract_required(self):
        with tempfile.TemporaryDirectory() as td:
            path, manifest = self.fixture(td)
            artifact.verify(path, manifest['baseline'])
            with self.assertRaises(ValueError): artifact.verify(path, {'image': 'different'})
            with self.assertRaises(ValueError): artifact.verify(path, manifest['baseline'], 'audio-pulse')

    def test_changed_missing_and_extra_packages_fail_closed(self):
        for change in ('changed', 'missing', 'extra'):
            with tempfile.TemporaryDirectory() as td:
                path, manifest = self.fixture(td)
                if change == 'changed': (path/'fixture.deb').write_bytes(b'corrupt')
                elif change == 'missing': (path/'fixture.deb').unlink()
                else: (path/'extra.deb').write_bytes(b'extra')
                with self.assertRaises(ValueError): artifact.verify(path, manifest['baseline'])

    def test_install_cannot_download_or_use_network_and_checks_installed_state(self):
        with tempfile.TemporaryDirectory() as td:
            path, manifest = self.fixture(td)
            with patch.object(artifact, 'baseline', return_value=manifest['baseline']), patch.object(artifact.S, 'run') as run, patch.object(artifact, 'check_installed') as check:
                artifact.install(path, 'base')
                command = run.call_args.args[0]
                self.assertIn('unshare', command)
                self.assertIn('--net', command)
                self.assertIn('--no-download', command)
                self.assertNotIn('update', command)
                self.assertEqual(command[-1], str(path/'fixture.deb'))
                self.assertTrue(run.call_args.kwargs['check'])
                check.assert_called_once_with('base')

    def test_profiles_preserve_separate_audio_transactions(self):
        self.assertEqual(list(artifact.PROFILES), ['base', 'audio-pulse', 'audio-pipewire'])
        self.assertNotIn('pulseaudio', artifact.PACKAGES)
        self.assertIn('pulseaudio', artifact.PROFILES['audio-pulse'])
        self.assertIn('pipewire-pulse', artifact.PROFILES['audio-pipewire'])

    def test_workflow_has_no_live_package_install_in_qualification(self):
        text = (ROOT/'.github/workflows/ci.yml').read_text()
        qualification = text.split('  linux-qualification:', 1)[1].split('  macos-linux-release:', 1)[0]
        self.assertNotIn('apt-get', qualification)
        self.assertIn('needs: [flutter-desktop, qualification-packages]', qualification)
        self.assertIn('runs-on: ubuntu-24.04', qualification)
        self.assertIn('name: qualification-dependency-packages', qualification)
        for command in ('install', 'install --profile audio-pulse', 'install --profile audio-pipewire'):
            self.assertIn('python3 scripts/qualification-packages.py '+command, qualification)
        preparation = text.split('  qualification-packages:', 1)[1].split('  linux-qualification:', 1)[0]
        self.assertIn('actions/cache@v4', preparation)
        self.assertIn("steps.selection.outputs.any == 'true'", preparation)
        self.assertIn("steps.packages.outputs.cache-hit != 'true'", preparation)
        self.assertNotIn('ubuntu-latest', text)
