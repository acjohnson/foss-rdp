"""Audit the structural move without YAML dependencies or relaxing acceptance."""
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
        for entry in manifest['steps']:
            block = blocks[entry['name']]
            self.assertEqual(hashlib.sha256(block.encode()).hexdigest(), entry['sha256'], entry['name'])
            self.assertNotIn('- name: '+entry['name']+'\n', job(ci, 'flutter-desktop'))
            positions.append(target.index('- name: '+entry['name']+'\n'))
        self.assertEqual(positions, sorted(positions))
        self.assertGreater(len(positions), 30)

    def test_graph_pr_gate_and_main_skip_are_explicit(self):
        ci = (ROOT/'.github/workflows/ci.yml').read_text()
        qualification = job(ci, 'linux-qualification')
        self.assertIn("if: github.event_name == 'pull_request' || github.event_name == 'workflow_dispatch'", qualification)
        self.assertIn('needs: [flutter-desktop]', qualification)
        release = job(ci, 'release-layout')
        self.assertIn('needs: [linux-qualification, rust,', release)
        self.assertIn('if: always() && !cancelled()', release)
        self.assertIn('python3 scripts/check-release-dependencies.py', release)
        self.assertIn('needs: [release-layout]', job(ci, 'publish'))
        self.assertIn("github.event_name == 'push' && github.ref == 'refs/heads/main'", job(ci, 'publish'))

    def test_fail_closed_status_matrix(self):
        for event, ref in [('pull_request','refs/pull/55/merge'), ('workflow_dispatch','refs/heads/main'), ('push','refs/heads/main')]:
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
        with self.assertRaises(ValueError): deps.validate('schedule','refs/heads/main', results)
