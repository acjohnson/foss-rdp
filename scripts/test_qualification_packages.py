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
        manifest = dict(baseline={'image': 'test', 'version': '1', 'architecture': 'amd64', 'distribution': {'ID': 'ubuntu', 'VERSION_ID': '24.04'}, 'packages': 'original'}, requested=artifact.PROFILES[profile],
                        installed={name: '1.0' for name in artifact.PROFILES[profile]},
                        files={'fixture.deb': artifact.digest(path/'fixture.deb')})
        (path/'manifest.json').write_text(json.dumps(manifest))
        return path, manifest

    def test_abi_baseline_and_package_contract_required(self):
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
            with patch.object(artifact, 'baseline', return_value=manifest['baseline']), patch.object(artifact.S, 'run') as run, patch.object(artifact, 'check_installed', return_value=manifest['installed']) as check:
                artifact.install(path, 'base')
                command = run.call_args.args[0]
                self.assertIn('unshare', command)
                self.assertIn('--net', command)
                self.assertIn('--no-download', command)
                self.assertNotIn('update', command)
                self.assertEqual(command[-1], str(path/'fixture.deb'))
                self.assertTrue(run.call_args.kwargs['check'])
                check.assert_called_once_with('base')

    def test_consumer_removes_private_apt_directory_before_action_post_hooks(self):
        with tempfile.TemporaryDirectory() as td:
            path, manifest = self.fixture(td)
            def execute(command, **kwargs):
                if 'apt-get' in command:
                    (path/'partial').mkdir()
                elif command[:2] == ['sudo', 'rmdir']:
                    Path(command[2]).rmdir()
            with patch.object(artifact, 'baseline', return_value=manifest['baseline']), patch.object(artifact.S, 'run', side_effect=execute), patch.object(artifact, 'check_installed', return_value=manifest['installed']):
                artifact.install(path, 'base')
            self.assertFalse((path/'partial').exists())

    def test_profiles_preserve_separate_audio_transactions(self):
        self.assertEqual(list(artifact.QUALIFICATION_PROFILES), ['base', 'audio-pulse', 'audio-pipewire'])
        self.assertNotIn('pulseaudio', artifact.PACKAGES)
        self.assertIn('pulseaudio', artifact.PROFILES['audio-pulse'])
        self.assertIn('pipewire-pulse', artifact.PROFILES['audio-pipewire'])

    def test_job_local_workflows_use_distinct_cached_contracts(self):
        expected = {
            'ci': 'linux-desktop', 'ios-linux-release': 'apple-ios',
            'macos-native-linux': 'apple-macos-native',
            'macos-linux-release': 'apple-macos-flutter', 'stability-soak': 'stability-soak',
        }
        for workflow, profile in expected.items():
            text = (ROOT/f'.github/workflows/{workflow}.yml').read_text()
            with self.subTest(workflow=workflow):
                self.assertIn(f'uses: ./.github/actions/cached-apt\n        with:\n          profile: {profile}', text)
                self.assertNotIn(profile, artifact.QUALIFICATION_PROFILES)
                self.assertIn('--install-recommends', artifact.apt_install_args(Path('/tmp'), [], profile))
                if workflow != 'ci':
                    self.assertNotIn('apt-get install', text)
        action = (ROOT/'.github/actions/cached-apt/action.yml').read_text()
        for marker in ('steps.image.outputs.version', 'hashFiles(', 'cache-hit', 'mode=install', 'mode=prepare'):
            self.assertIn(marker, action)
        self.assertNotIn('restore-keys', action)

    def test_workflow_has_no_live_package_install_in_qualification(self):
        text = (ROOT/'.github/workflows/ci.yml').read_text()
        qualification = text.split('  linux-qualification:', 1)[1].split('  macos-linux-release:', 1)[0]
        self.assertNotIn('apt-get', qualification)
        self.assertIn('needs: [flutter-desktop, qualification-packages, qualification-package-check]', qualification)
        self.assertIn('runs-on: ubuntu-24.04', qualification)
        self.assertIn('name: qualification-dependency-packages', qualification)
        for command in ('install', 'install --profile audio-pulse', 'install --profile audio-pipewire'):
            self.assertIn('python3 scripts/qualification-packages.py '+command, qualification)
        preparation = text.split('  qualification-packages:', 1)[1].split('  linux-qualification:', 1)[0]
        self.assertIn('actions/cache@v4', preparation)
        self.assertIn("steps.selection.outputs.any == 'true'", preparation)
        self.assertIn("steps.packages.outputs.cache-hit != 'true'", preparation)
        self.assertNotIn('ubuntu-latest', qualification)
        smoke = text.split('  qualification-package-check:', 1)[1].split('  linux-qualification:', 1)[0]
        self.assertIn('needs: [qualification-packages]', smoke)
        self.assertIn('install --profile audio-pipewire', smoke)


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


class ConsumerCompatibilityTests(unittest.TestCase):
    fixture = PackageArtifactTests.fixture

    def test_unrelated_inventory_and_image_revision_drift_are_not_abi_failures(self):
        with tempfile.TemporaryDirectory() as td:
            path, manifest = self.fixture(td)
            current = dict(manifest['baseline'], packages='different-unrelated-tools', version='new-revision')
            artifact.verify(path, current)

    def test_architecture_and_distribution_mismatch_are_rejected_with_details(self):
        for key, value in [('architecture', 'arm64'), ('distribution', {'ID': 'ubuntu', 'VERSION_ID': '26.04'})]:
            with tempfile.TemporaryDirectory() as td:
                path, manifest = self.fixture(td)
                with self.assertRaisesRegex(ValueError, key+' mismatch: prepared='):
                    artifact.verify(path, dict(manifest['baseline'], **{key:value}))

    def test_required_version_drift_still_fails_after_offline_install(self):
        with tempfile.TemporaryDirectory() as td:
            path, manifest = self.fixture(td)
            versions = dict(manifest['installed'])
            versions[artifact.PACKAGES[0]] = 'wrong-version'
            with patch.object(artifact, 'baseline', return_value=manifest['baseline']), patch.object(artifact.S, 'run'), patch.object(artifact, 'check_installed', return_value=versions):
                with self.assertRaisesRegex(ValueError, 'installed package version mismatch'):
                    artifact.install(path, 'base')

    def test_incomplete_version_contract_is_rejected(self):
        with tempfile.TemporaryDirectory() as td:
            path, manifest = self.fixture(td)
            del manifest['installed']
            (path/'manifest.json').write_text(json.dumps(manifest))
            with self.assertRaisesRegex(ValueError, 'installed-version contract'):
                artifact.verify(path, manifest['baseline'])
