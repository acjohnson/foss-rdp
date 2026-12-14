#!/usr/bin/env python3
"""Fail closed on selected-family execution; intentional skips require a plan."""
import importlib.util
import json
import os
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location('qualification', ROOT/'scripts/qualification-shadow.py')
selector = importlib.util.module_from_spec(spec); spec.loader.exec_module(selector)


def validate(report, results):
    config = selector.families()
    if report.get('mode') != 'selective' or set(report.get('families',{})) != set(config):
        raise ValueError('missing/invalid selective plan')
    selected = set()
    for family, entry in report['families'].items():
        if type(entry.get('would_run')) is not bool:
            raise ValueError('family selection must be boolean')
        if entry['steps'] != config[family]['steps'] or entry['requires'] != config[family]['requires']:
            raise ValueError('plan differs from current dependency map')
        if entry['would_run']: selected.add(family)
    if any(dep not in selected for family in selected for dep in config[family]['requires']):
        raise ValueError('selected family prerequisite missing')
    manifest = json.loads((ROOT/'docs/ci/linux-qualification-move.json').read_text())
    owners = {name:family for family,c in config.items() for name in c['steps']}
    observations = []
    for index, step in enumerate(manifest['steps']):
        key = f'q_{index:02}'
        expected = 'success' if owners[step['name']] in selected else 'skipped'
        actual = results.get(key,{})
        if actual.get('outcome') != expected or actual.get('conclusion') != expected:
            raise ValueError(f'{key} {step["name"]}: expected {expected}; got {actual.get("outcome")}/{actual.get("conclusion")}')
        observations.append(dict(step=step['name'],family=owners[step['name']],result=expected))
    return observations


if __name__ == '__main__':
    path = ROOT/'qualification-shadow-results'
    report = json.loads((path/'report.json').read_text())
    observations = validate(report,json.loads(os.environ['QUALIFICATION_STEPS']))
    (path/'execution.json').write_text(json.dumps(observations,indent=2)+'\n')
    counts = {status:sum(x['result']==status for x in observations) for status in ('success','skipped')}
    summary = f"\n## Qualification execution verified\n{counts['success']} steps passed; {counts['skipped']} intentionally skipped by the reviewed plan.\n"
    if os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(os.environ['GITHUB_STEP_SUMMARY'],'a') as f: f.write(summary)
    print(summary)
