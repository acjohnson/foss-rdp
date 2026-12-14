"""Audit preserved test bodies and reviewed selection metadata without YAML dependencies."""
import hashlib
import importlib.util
import json
from pathlib import Path
import re
import unittest
ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('release_deps', ROOT/'scripts/check-release-dependencies.py')
deps = importlib.util.module_from_spec(spec)
spec.loader.exec_module(deps)


def job(text, name):
    return re.search(r'(?ms)^  '+re.escape(name)+r':\n(.*?)(?=^  [\w-]+:|\Z)', text).group(1)


class QualificationSplit(unittest.TestCase):
    def test_every_original_step_is_preserved_verbatim_in_order(self):
        ci = (ROOT/'.github/workflows/ci.yml').read_text()
        manifest = json.loads((ROOT/'docs/ci/linux-qualification-move.json').read_text())
        target = job(ci, 'linux-qualification')
        blocks = {re.search(r'^      - name: (.*)', b).group(1): b.strip()
                  for b in re.split(r'(?m)(?=^      - name: )', target)
                  if b.startswith('      - name: ')}
        positions = []
        owners = {name:key for key,value in json.loads((ROOT/'docs/ci/qualification-families.json').read_text()).items() for name in value['steps']}
        shards = json.loads((ROOT/'docs/ci/qualification-shards.json').read_text())
        runners = {i:k for k,v in shards.items() for i in v}
        for index, entry in enumerate(manifest['steps']):
            block = blocks[entry['name']]
            self.assertIn(f'        id: q_{index:02}\n', block)
            upload = entry['name'].startswith('Upload ')
            gate = 'always()' if upload else 'success()'
            expected = f"        if: {gate} && steps.selection.outputs.{owners[entry['name']]} == 'true' && matrix.shard == '{runners[index]}'"
            self.assertIn(expected, block)
            block = block.replace(f'        id: q_{index:02}\n','')
            original = "        if: always() && runner.os == 'Linux'" if upload else "        if: runner.os == 'Linux'"
            block = block.replace(expected, original)
            # Only dependency provisioning moved into the offline artifact;
            # runtime assertions/controls and all other original bytes stay fixed.
            installs = {
                1: 'timeout -k 10s 300s sudo env DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a apt-get -o DPkg::Lock::Timeout=60 install -y pulseaudio pulseaudio-utils',
                2: 'timeout -k 10s 300s sudo env DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a apt-get -o DPkg::Lock::Timeout=60 install -y pipewire-pulse wireplumber',
                4: 'sudo apt-get install -y libegl1-mesa-dev libgles2-mesa-dev libwayland-dev',
            }
            if index in installs:
                replacement = {1: 'install --profile audio-pulse', 2: 'install --profile audio-pipewire', 4: 'check'}[index]
                offline = 'python3 scripts/qualification-packages.py ' + replacement
                self.assertEqual(block.count(offline), 1)
                block = block.replace(offline, installs[index])
            self.assertEqual(hashlib.sha256(block.encode()).hexdigest(), entry['sha256'], entry['name'])
            self.assertNotIn('- name: '+entry['name']+'\n', job(ci, 'flutter-desktop'))
            positions.append(target.index('- name: '+entry['name']+'\n'))
        self.assertEqual(positions, sorted(positions))
        self.assertGreater(len(positions), 30)

    def test_graph_pr_gate_and_main_skip_are_explicit(self):
        ci = (ROOT/'.github/workflows/ci.yml').read_text()
        qualification = job(ci, 'linux-qualification')
        self.assertIn("if: github.event_name == 'pull_request' || github.event_name == 'workflow_dispatch'", qualification)
        self.assertIn('needs: [flutter-desktop, qualification-packages, qualification-package-check]', qualification)
        release = job(ci, 'release-layout')
        self.assertIn('needs: [qualification-contract, linux-qualification, rust,', release)
        self.assertIn('if: always() && !cancelled()', release)
        self.assertIn('python3 scripts/check-release-dependencies.py', release)
        self.assertIn('needs: [release-layout]', job(ci, 'publish'))
        self.assertIn("github.event_name == 'push' && github.ref == 'refs/heads/main'", job(ci, 'publish'))

    def test_fail_closed_status_matrix(self):
        for event, ref in [('pull_request','refs/pull/55/merge'), ('workflow_dispatch','refs/heads/main'), ('schedule','refs/heads/main'), ('push','refs/heads/main')]:
            results = {name:dict(result='success') for name in deps.BUILDS | {deps.QUALIFICATION}}
            if event == 'push': results[deps.QUALIFICATION]['result'] = 'skipped'
            deps.validate(event, ref, results)
            for name in results:
                for bad in ['failure', 'cancelled', 'pending', None, 'skipped' if results[name]['result']=='success' else 'success']:
                    changed = {k:dict(v) for k,v in results.items()}
                    changed[name]['result'] = bad
                    with self.assertRaises(ValueError): deps.validate(event, ref, changed)
            with self.assertRaises(ValueError): deps.validate(event, ref, {})
        with self.assertRaises(ValueError): deps.validate('push','refs/heads/other', results)
        with self.assertRaises(ValueError): deps.validate('unknown','refs/heads/main', results)
