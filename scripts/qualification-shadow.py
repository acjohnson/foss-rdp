#!/usr/bin/env python3
"""Conservative PR-wide qualification planner; shadow or explicit selective mode."""
import argparse
import json
import os
from pathlib import Path, PurePosixPath
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
CONFIG = ROOT/'docs/ci/qualification-families.json'
FAMILY_NAMES = {'audio','rust-viewer','decode-window','frame-aware','encoder','flutter-pipeline'}


def families():
    config = json.loads(CONFIG.read_text())
    if set(config) != FAMILY_NAMES: raise ValueError('unexpected family IDs')
    moved = json.loads((ROOT/'docs/ci/linux-qualification-move.json').read_text())
    steps = [s for f in config.values() for s in f['steps']]
    if len(steps) != len(set(steps)) or set(steps) != {s['name'] for s in moved['steps']}:
        raise ValueError('family map must cover every preserved step exactly once')
    def visit(key, stack):
        if key in stack: raise ValueError('cyclic prerequisites')
        for dep in config[key]['requires']:
            if dep not in config: raise ValueError('unknown prerequisite')
            visit(dep, stack | {key})
    for key in config: visit(key, set())
    return config


def classify(path):
    """Return None for uncertainty (full suite), set() only for allowed prose."""
    p = PurePosixPath(path)
    if not path or p.is_absolute() or '..' in p.parts or '\\' in path:
        return None, 'unrecognized path'
    if path in ('README.md','M4.md','ARCHITECTURE.md') or (path.startswith('docs/') and p.suffix == '.md'):
        return set(), 'allowlisted prose documentation'
    if path.startswith('crates/core/src/codec/'):
        return {'encoder','decode-window','frame-aware','flutter-pipeline'}, 'video codec affects encode and downstream decode/window controls'
    if path == 'crates/core/src/audio.rs' or path.startswith('crates/core/src/audio/'):
        return {'audio','flutter-pipeline'}, 'audio implementation and session/viewer integration'
    if path in ('crates/client/src/viewer_pacing.rs','crates/client/src/keyboard.rs','crates/client/src/input_map.rs'):
        return {'rust-viewer','decode-window','frame-aware','flutter-pipeline'}, 'Rust viewer/input/pacing and shared frontend integration'
    if path.startswith('flutter/lib/') or path.startswith('flutter/linux/'):
        return {'flutter-pipeline'}, 'Flutter viewer/native shell integration'
    # Protocol/transport, shared sessions/types/FFI, platform capture/input,
    # manifests/lockfiles/vendor, workflows/harnesses and unknown paths are full.
    return None, 'shared, executable/configuration, harness or unclassified change: full suite'


def parse_name_status(data):
    if not data: return []
    fields = data.split(b'\0')
    if not fields or fields[-1] != b'': raise ValueError('unterminated git diff')
    fields.pop()
    paths = []
    while fields:
        status = fields.pop(0).decode('ascii')
        count = 2 if re.fullmatch(r'[RC]\d+', status) else 1
        if count == 1 and status not in ('A','M','D'):
            raise ValueError('unknown git diff status')
        if len(fields) < count: raise ValueError('incomplete git diff record')
        for _ in range(count): paths.append(fields.pop(0).decode('utf-8', errors='strict'))
    return sorted(set(paths))


def changed_paths(base, head, cwd=ROOT):
    for sha in (base, head):
        if not isinstance(sha,str) or not re.fullmatch(r'[0-9a-fA-F]{40}',sha):
            raise ValueError('missing/invalid PR commit SHA')
    def git(*args):
        return subprocess.check_output(['git',*args],cwd=cwd,stderr=subprocess.PIPE,timeout=30)
    merge_base = git('merge-base',base,head).decode().strip()
    if not re.fullmatch(r'[0-9a-f]{40}',merge_base): raise ValueError('invalid merge base')
    raw = git('diff','--no-ext-diff','--no-textconv','--name-status','-z','--find-renames',merge_base,head,'--')
    return parse_name_status(raw), merge_base


def plan(paths, fallback=None):
    config = families()
    selected, reasons, files = set(), [], []
    if fallback: selected.update(config); reasons.append(fallback)
    if not paths and not fallback:
        selected.update(config); reasons.append('empty or unavailable diff: full suite')
    for path in sorted(set(paths)):
        affected, reason = classify(path)
        files.append(dict(path=path,reason=reason,families=sorted(config if affected is None else affected)))
        selected.update(config if affected is None else affected)
    direct = set(selected)
    while True:
        expanded = selected | {d for k in selected for d in config[k]['requires']}
        if expanded == selected: break
        selected = expanded
    return dict(mode='shadow-only',execution_policy='ALL 35 STEPS STILL RUN; no workflow outputs or execution switches',
                fallback_reasons=reasons,files=files,
                families={k:dict(would_run=k in selected, reason=('direct impact or conservative full fallback' if k in direct else 'prerequisite of selected family' if k in selected else 'no mapped impact (shadow only; still executes)'), requires=v['requires'],steps=v['steps']) for k,v in config.items()})


def activate(report, output):
    if set(report['families']) != FAMILY_NAMES: raise ValueError('unexpected family IDs')
    report['mode'] = 'selective'
    report['execution_policy'] = 'Selected families run in full; all unselected steps must be intentionally skipped.'
    for value in report['families'].values():
        if type(value['would_run']) is not bool: raise ValueError('selection must be boolean')
        value['reason'] = value['reason'].replace(' (shadow only; still executes)', '')
    with open(output,'a') as f:
        for key,value in report['families'].items():
            f.write(key+'='+str(value['would_run']).lower()+'\n')
        f.write('any='+str(any(v['would_run'] for v in report['families'].values())).lower()+'\n')


def markdown(report):
    active = report['mode'] == 'selective'
    text = ['## Linux qualification impact — '+('SELECTIVE' if active else 'SHADOW ONLY'),
            ('**Selected families execute completely; unselected steps are intentionally skipped.**' if active else '**All 35 steps still execute. No test skips are enabled.**'),'',
            '| Family | Hypothetical decision | Reason |','|---|---|---|']
    for key, value in report['families'].items():
        text.append(f"| {key} | {'run' if value['would_run'] else 'skip'} | {value['reason']} |")
    for reason in report['fallback_reasons']: text.append('\nFallback: '+json.dumps(reason,ensure_ascii=True))
    text += ['', 'Changed paths and per-file reasons (JSON-escaped):', '', '```json',
             json.dumps(report['files'][:150],indent=2,ensure_ascii=True).replace('`','\\u0060'), '```',
             'Display limited to 150 paths; complete diff/reasons are in report.json.' if len(report['files']) > 150 else '', '']
    return '\n'.join(text)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--output', default='qualification-shadow-results')
    parser.add_argument('--force-full', action='store_true')
    parser.add_argument('--activate', action='store_true', help='emit family decisions for reviewed workflow gates')
    args = parser.parse_args()
    paths, merge_base, fallback = [], None, None
    try:
        if args.force_full or os.environ.get('SHADOW_FORCE_FULL') == 'true':
            fallback = 'explicit full-suite report requested'
        elif os.environ.get('GITHUB_EVENT_NAME') != 'pull_request':
            fallback = 'manual/non-PR event: full suite'
        else:
            event = json.loads(Path(os.environ['GITHUB_EVENT_PATH']).read_text())
            paths, merge_base = changed_paths(event['pull_request']['base']['sha'],event['pull_request']['head']['sha'])
    except (OSError, ValueError, TypeError, KeyError, UnicodeError, subprocess.SubprocessError) as error:
        fallback = 'diff unavailable or uncertain: '+type(error).__name__+'; full suite'
    report = plan(paths, fallback)
    report['merge_base'] = merge_base
    if args.activate:
        activate(report, os.environ['GITHUB_OUTPUT'])
    out = Path(args.output); out.mkdir(parents=True,exist_ok=True)
    (out/'report.json').write_text(json.dumps(report,indent=2,ensure_ascii=True)+'\n')
    summary = markdown(report)
    (out/'summary.md').write_text(summary)
    if os.environ.get('GITHUB_STEP_SUMMARY'):
        with open(os.environ['GITHUB_STEP_SUMMARY'],'a') as f: f.write(summary)
    # Never echo paths as Actions commands. Outputs contain fixed family names/booleans only.
    print('Qualification plan written; mode: '+report['mode'])


if __name__ == '__main__': main()
