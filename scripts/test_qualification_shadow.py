import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch
ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('shadow',ROOT/'scripts/qualification-shadow.py')
s = importlib.util.module_from_spec(spec); spec.loader.exec_module(s)


class ShadowTests(unittest.TestCase):
    def selected(self,paths,reason=None):
        return {k for k,v in s.plan(paths,reason)['families'].items() if v['would_run']}

    def test_family_inventory_and_dependencies(self):
        config=s.families()
        self.assertEqual(sum(len(v['steps']) for v in config.values()),35)
        self.assertEqual(self.selected(['crates/client/src/viewer_pacing.rs']),
                         {'rust-viewer','decode-window','frame-aware','flutter-pipeline'})
        self.assertEqual(self.selected(['flutter/lib/main.dart']),{'flutter-pipeline','rust-viewer'})
        self.assertEqual(self.selected(['crates/core/src/audio/rate.rs']),{'audio','flutter-pipeline','rust-viewer'})
        self.assertIn('encoder',self.selected(['crates/core/src/codec/openh264.rs']))

    def test_invalid_family_maps_fail_closed(self):
        original=s.families()
        for fault in ('duplicate','missing','unknown','cycle'):
            config=json.loads(json.dumps(original))
            if fault=='duplicate': config['audio']['steps'].append(config['audio']['steps'][0])
            if fault=='missing': config['audio']['steps'].pop()
            if fault=='unknown': config['audio']['requires']=['absent']
            if fault=='cycle': config['audio']['requires']=['audio']
            with tempfile.TemporaryDirectory() as td:
                path=Path(td)/'families.json';path.write_text(json.dumps(config))
                with patch.object(s,'CONFIG',path), self.assertRaises(ValueError): s.families()

    def test_prose_only_is_narrow_and_unknown_mixed_paths_expand_to_full(self):
        self.assertEqual(self.selected(['docs/new-guide.md','README.md']),set())
        for path in ['Cargo.lock','Cargo.toml','crates/protocol/src/messages.rs',
                     'crates/transport/src/lib.rs','crates/client/src/live/mailbox.rs',
                     'crates/core/src/platform/linux.rs','crates/ffi/src/lib.rs',
                     'scripts/test-rust-frame-aware.py','.github/workflows/ci.yml',
                     'vendor/minifb/src/lib.rs','docs/ci/qualification-families.json',
                     'docs/fixture.html','unknown.txt','/abs','../README.md']:
            with self.subTest(path=path):self.assertEqual(self.selected(['README.md',path]),set(s.families()))
        self.assertEqual(self.selected([]),set(s.families()))
        self.assertEqual(self.selected(['README.md'],'forced'),set(s.families()))

    def test_nul_diff_handles_add_delete_rename_both_sides_and_odd_names(self):
        data=b'A\0docs/a b.md\0D\0crates/core/src/audio.rs\0R100\0crates/protocol/src/old.rs\0docs/new\nname.md\0'
        paths=s.parse_name_status(data)
        self.assertIn('crates/protocol/src/old.rs',paths)
        self.assertIn('docs/new\nname.md',paths)
        self.assertEqual(self.selected(paths),set(s.families()))
        for bad in [b'M\0file',b'R100\0old\0',b'Q\0foo\0',b'U\0file\0',b'T\0docs/a.md\0',b'M\0\xff\0']:
            with self.assertRaises((ValueError,UnicodeError)):s.parse_name_status(bad)

    def test_diff_is_entire_pr_not_latest_commit_and_merge_base_ignores_base_only_changes(self):
        with tempfile.TemporaryDirectory() as td:
            def git(*args):return subprocess.check_output(['git',*args],cwd=td,stderr=subprocess.PIPE).decode().strip()
            git('init');git('config','user.email','test@example.invalid');git('config','user.name','Test')
            p=Path(td);(p/'README.md').write_text('base');git('add','.');git('commit','-m','base');base=git('rev-parse','HEAD')
            # Create history using detached commits only inside this temporary test repo.
            (p/'core.txt').write_text('first PR change');git('add','.');git('commit','-m','first')
            (p/'README.md').write_text('second PR change');git('add','.');git('commit','-m','second');head=git('rev-parse','HEAD')
            git('checkout','--detach',base);(p/'base-only.txt').write_text('unrelated');git('add','.');git('commit','-m','base advanced');advanced=git('rev-parse','HEAD')
            paths,merge_base=s.changed_paths(advanced,head,cwd=td)
            self.assertEqual(paths,['README.md','core.txt']);self.assertEqual(merge_base,base)
            with self.assertRaises(ValueError):s.changed_paths('--bad',head,cwd=td)
            with self.assertRaises(subprocess.SubprocessError):s.changed_paths('0'*40,head,cwd=td)

    def test_fallback_manual_override_and_summary_never_control_execution(self):
        for env in [dict(GITHUB_EVENT_NAME='workflow_dispatch'),
                    dict(GITHUB_EVENT_NAME='pull_request',GITHUB_EVENT_PATH='/nonexistent'),
                    dict(GITHUB_EVENT_NAME='pull_request',SHADOW_FORCE_FULL='true')]:
            with tempfile.TemporaryDirectory() as td, patch.dict(os.environ,env,clear=True), patch('sys.argv',['shadow','--output',td]):
                s.main();report=json.loads((Path(td)/'report.json').read_text())
                self.assertTrue(all(f['would_run'] for f in report['families'].values()))
                self.assertEqual(report['mode'],'shadow-only')
                self.assertNotIn('outputs',report)
        text=s.markdown(s.plan(['docs/```\n::error::fake.md']))
        self.assertNotIn('docs/```',text)
        self.assertIn('All 35 steps still execute',text)

    def test_publisher_explicit_status_guard_survives_skipped_qualification_ancestor(self):
        ci=(ROOT/'.github/workflows/ci.yml').read_text()
        publisher=ci.split('  publish:\n',1)[1]
        condition=next(line.strip() for line in publisher.splitlines() if line.strip().startswith('if:'))
        self.assertIn('!cancelled()',condition)
        self.assertIn("needs.release-layout.result == 'success'",condition)
        self.assertIn("github.event_name == 'push'",condition)
        self.assertIn("github.ref == 'refs/heads/main'",condition)
        self.assertIn('needs: [release-layout]',publisher)

    def test_activated_workflow_and_evidence_is_not_release_asset(self):
        ci=(ROOT/'.github/workflows/ci.yml').read_text()
        self.assertIn('fetch-depth: 0',ci)
        self.assertIn('run: python3 scripts/qualification-shadow.py',ci)
        self.assertNotIn('needs.shadow',ci)
        self.assertNotIn('steps.shadow',ci)
        self.assertIn('run: python3 scripts/qualification-shadow.py --activate',ci)
        self.assertIn('run: python3 scripts/qualification-results.py',ci)
        self.assertIn("- cron: '23 7 * * 1'",ci)
        collector=(ROOT/'scripts/collect-release-assets.py').read_text()
        self.assertIn("'qualification-shadow-evidence'",collector)
