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


class RealOfflineAptTests(unittest.TestCase):
    def test_local_archives_require_explicit_cache_with_no_download(self):
        # Real APT/dpkg against a disposable root, not mocks or the host package
        # database. Empty sources and isolated config disable host hooks/network.
        import os
        import shutil
        import subprocess
        if not all(shutil.which(tool) for tool in ('apt-get', 'dpkg-deb')):
            self.skipTest('requires Linux APT/dpkg tools')
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            control = root/'pkg/DEBIAN'
            control.mkdir(parents=True)
            (control/'control').write_text(
                'Package: foss-rdp-offline-fixture\nVersion: 1:1.0\nArchitecture: all\n'
                'Maintainer: Fixture <fixture@example.invalid>\nDescription: Offline archive fixture\n')
            deb = root/'foss-rdp-offline-fixture_1%3a1.0_all.deb'
            subprocess.run(['dpkg-deb', '--build', str(root/'pkg'), str(deb)], check=True, capture_output=True)
            for name in ('root/var/lib/dpkg', 'state', 'logs', 'etc/parts', 'etc/sources', 'empty-cache'):
                (root/name).mkdir(parents=True, exist_ok=True)
            status = root/'root/var/lib/dpkg/status'
            status.write_text('')
            (root/'etc/sources.list').write_text('')
            config = root/'apt.conf'
            config.write_text('\n'.join([
                f'Dir::State "{root}/state";',
                f'Dir::State::status "{status}";',
                f'Dir::Log "{root}/logs";',
                f'Dir::Etc::parts "{root}/etc/parts";',
                f'Dir::Etc::main "{root}/etc/empty";',
                f'Dir::Etc::sourcelist "{root}/etc/sources.list";',
                f'Dir::Etc::sourceparts "{root}/etc/sources";',
                'Debug::NoLocking "true";',
                f'DPkg::Options {{ "--root={root}/root"; "--force-not-root"; "--log={root}/logs/dpkg.log"; }};',
                'Dpkg::Use-Pty "0";',
            ]))
            env = dict(os.environ, APT_CONFIG=str(config))
            # Original bug: no-download prohibits staging the local archive
            # into an empty, unrelated APT cache.
            bad = subprocess.run(artifact.apt_install_args(root/'empty-cache', [str(deb)]),
                                 env=env, capture_output=True, text=True, timeout=30)
            self.assertNotEqual(bad.returncode, 0)
            self.assertNotIn('install ok installed', status.read_text())
            good = subprocess.run(artifact.apt_install_args(root, [str(deb)]),
                                  env=env, capture_output=True, text=True, timeout=30)
            self.assertEqual(good.returncode, 0, good.stdout + good.stderr)
            self.assertIn('Status: install ok installed', status.read_text())
            self.assertIn('Version: 1:1.0', status.read_text())
