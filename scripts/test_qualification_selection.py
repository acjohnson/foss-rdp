import importlib.util
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
ROOT=Path(__file__).resolve().parents[1]

def load(name,path):
    spec=importlib.util.spec_from_file_location(name,ROOT/'scripts'/path)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module
s=load('planner','qualification-shadow.py')
gate=load('result_gate','qualification-results.py')


def fixture(paths):
    report=s.plan(paths);report['mode']='selective'
    owners={step:key for key,entry in report['families'].items() for step in entry['steps']}
    manifest=json.loads((ROOT/'docs/ci/linux-qualification-move.json').read_text())
    states={}
    for index,entry in enumerate(manifest['steps']):
        state='success' if report['families'][owners[entry['name']]]['would_run'] else 'skipped'
        states[f'q_{index:02}']=dict(outcome=state,conclusion=state)
    return report,states


class SelectiveQualification(unittest.TestCase):
    def test_evaluated_paths_and_step_counts(self):
        scenarios=[(['docs/guide.md'],0),(['flutter/lib/viewer.dart'],14),
                   (['crates/core/src/audio/rate.rs'],18),
                   (['crates/client/src/viewer_pacing.rs'],19),
                   (['crates/core/src/codec/openh264.rs'],31),
                   (['crates/client/src/main.rs'],35),(['Cargo.lock'],35),
                   (['.github/workflows/ci.yml'],35),(['unknown'],35)]
        for paths,count in scenarios:
            report,states=fixture(paths)
            observations=gate.validate(report,states)
            self.assertEqual(sum(o['result']=='success' for o in observations),count,paths)
            self.assertEqual(len(observations),35)

    def test_every_selected_failure_cancellation_or_unexpected_skip_is_red(self):
        report,states=fixture(['Cargo.toml'])
        for key in states:
            for bad in ('failure','cancelled','skipped',None):
                altered=json.loads(json.dumps(states));altered[key]['outcome']=bad
                with self.assertRaises(ValueError):gate.validate(report,altered)
            altered=json.loads(json.dumps(states));altered[key]['conclusion']='skipped'
            with self.assertRaises(ValueError):gate.validate(report,altered)
        del states['q_00']
        with self.assertRaises(ValueError):gate.validate(report,states)

    def test_untargeted_execution_and_continue_on_error_cannot_hide(self):
        report,states=fixture(['docs/guide.md'])
        states['q_00']=dict(outcome='success',conclusion='success')
        with self.assertRaises(ValueError):gate.validate(report,states)
        report,states=fixture(['Cargo.lock'])
        states['q_01']=dict(outcome='failure',conclusion='success')
        with self.assertRaises(ValueError):gate.validate(report,states)

    def test_plan_schema_and_prerequisites_fail_closed(self):
        report,states=fixture(['flutter/lib/main.dart'])
        report['families']['rust-viewer']['would_run']=False
        with self.assertRaises(ValueError):gate.validate(report,states)
        for mutate in (lambda r:r.update(mode='shadow-only'),
                       lambda r:r['families'].pop('encoder'),
                       lambda r:r['families']['audio'].update(would_run='false'),
                       lambda r:r['families']['audio'].update(steps=[])):
            report,states=fixture(['Cargo.lock']);mutate(report)
            with self.assertRaises(ValueError):gate.validate(report,states)

    def test_manual_scheduled_and_uncertain_activate_to_full_boolean_outputs(self):
        for event in ('workflow_dispatch','schedule','pull_request'):
            with tempfile.TemporaryDirectory() as td:
                env=dict(GITHUB_EVENT_NAME=event,GITHUB_EVENT_PATH='/missing',GITHUB_OUTPUT=td+'/outputs')
                with patch.dict(os.environ,env,clear=True),patch('sys.argv',['selector','--activate','--output',td]):s.main()
                lines=(Path(td)/'outputs').read_text().splitlines()
                self.assertEqual(set(lines),{key+'=true' for key in s.families()}|{'any=true'})
                self.assertEqual(json.loads((Path(td)/'report.json').read_text())['mode'],'selective')

    def test_actual_pr_docs_only_and_override(self):
        event={'pull_request':{'base':{'sha':'a'*40},'head':{'sha':'b'*40}}}
        for force in ('false','true'):
            with tempfile.TemporaryDirectory() as td:
                path=Path(td);(path/'event.json').write_text(json.dumps(event))
                env=dict(GITHUB_EVENT_NAME='pull_request',GITHUB_EVENT_PATH=str(path/'event.json'),GITHUB_OUTPUT=str(path/'outputs'),SHADOW_FORCE_FULL=force)
                with patch.dict(os.environ,env,clear=True),patch('sys.argv',['selector','--activate','--output',td]),patch.object(s,'changed_paths',return_value=(['docs/guide.md'],'a'*40)):
                    s.main()
                lines=(path/'outputs').read_text().splitlines()
                self.assertEqual(set(lines),{key+'='+force for key in s.families()}|{'any='+force})

    def test_real_workflow_contract_uses_identical_gate_ids(self):
        import re
        text=(ROOT/'.github/workflows/ci.yml').read_text()
        contract=text.split('  qualification-contract:\n',1)[1].split('  linux-qualification:\n',1)[0]
        actual=text.split('  linux-qualification:\n',1)[1].split('  macos-linux-release:\n',1)[0]
        pattern=r'        id: (q_\d+)\n        if: ([^\n]+)'
        self.assertEqual(re.findall(pattern,contract),re.findall(pattern,actual))
        self.assertEqual(len(re.findall(pattern,actual)),35)
        self.assertIn("matrix.case",contract)
        self.assertIn("case: [docs, viewer, full]",contract)
        self.assertIn('run: python3 scripts/qualification-results.py',actual)
        self.assertIn('run: python3 scripts/qualification-results.py',contract)

    def test_evaluation_snapshot_matches_reviewed_rule_decisions(self):
        cases=json.loads((ROOT/'docs/ci/qualification-evaluation.json').read_text())
        for case in cases:
            report,states=fixture(case['paths'])
            rows=gate.validate(report,states)
            self.assertEqual(sorted(k for k,v in report['families'].items() if v['would_run']),case['selected'])
            self.assertEqual(sum(row['result']=='skipped' for row in rows),case['skipped_steps'])

    def test_runner_partition_is_complete_and_workflow_matrices_match(self):
        import re
        shards=gate.partition.shards()
        text=(ROOT/'.github/workflows/ci.yml').read_text()
        matrices=re.findall(r'^        shard: \[([^\n]+)\]',text,re.M)
        self.assertEqual(len(matrices),2)
        for matrix in matrices:
            self.assertEqual(matrix.split(', '),list(shards))
        self.assertEqual(sorted(i for values in shards.values() for i in values),list(range(35)))
        self.assertIn('fail-fast: false',text.split('  linux-qualification:',1)[1])
        collector=load('collector','collect-release-assets.py')
        for name in shards:
            self.assertIn('qualification-shadow-evidence-'+name,collector.EVIDENCE)

    def test_every_runner_enforces_selected_steps_and_off_runner_skips(self):
        for paths in (['Cargo.lock'], ['docs/guide.md'], ['flutter/lib/main.dart']):
            report,full_states=fixture(paths)
            counts=0
            for shard,indices in gate.partition.shards().items():
                states={key:dict(value) if int(key[2:]) in indices else dict(outcome='skipped',conclusion='skipped') for key,value in full_states.items()}
                rows=gate.validate(report,states,shard)
                counts+=sum(row['result']=='success' for row in rows)
                self.assertEqual(gate.partition.active(report,shard),any(states[f'q_{i:02}']['outcome']=='success' for i in indices))
                for index in range(35):
                    bad={k:dict(v) for k,v in states.items()}
                    bad[f'q_{index:02}']=dict(outcome='failure',conclusion='failure')
                    with self.assertRaises(ValueError):gate.validate(report,bad,shard)
                    bad={k:dict(v) for k,v in states.items()}
                    bad.pop(f'q_{index:02}')
                    with self.assertRaises(ValueError):gate.validate(report,bad,shard)
            self.assertEqual(counts,sum(v['outcome']=='success' for v in full_states.values()))
        with self.assertRaises(KeyError):gate.validate(report,states,'unknown')

    def test_skipped_selected_step_reports_upstream_setup_cancellation(self):
        report,states=fixture(['Cargo.lock'])
        states['install_prerequisites']=dict(outcome='cancelled',conclusion='cancelled')
        states['q_14']=dict(outcome='skipped',conclusion='skipped')
        with self.assertRaisesRegex(ValueError,'install_prerequisites=cancelled/cancelled'):
            gate.validate(report,states)
