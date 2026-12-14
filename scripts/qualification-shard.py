#!/usr/bin/env python3
"""Reviewed runner partition; selection prerequisites are not job dependencies.

Each runner builds its own binary prerequisites, rather than waiting for another
runner's benchmark to finish. No performance comparisons share a runner.
"""
import json
import os
from pathlib import Path
ROOT = Path(__file__).resolve().parents[1]


def shards():
    config = json.loads((ROOT/'docs/ci/qualification-shards.json').read_text())
    indices = [i for values in config.values() for i in values]
    if sorted(indices) != list(range(35)) or any(type(i) is not int for i in indices):
        raise ValueError('runner partition must cover every preserved step exactly once')
    return config


def active(report, shard):
    manifest = json.loads((ROOT/'docs/ci/linux-qualification-move.json').read_text())['steps']
    names = {manifest[i]['name'] for i in shards()[shard]}
    return any(v['would_run'] for v in report['families'].values() if names.intersection(v['steps']))


if __name__ == '__main__':
    report = json.loads((ROOT/'qualification-shadow-results/report.json').read_text())
    with open(os.environ['GITHUB_OUTPUT'], 'a') as output:
        output.write('active='+str(active(report, os.environ['QUALIFICATION_SHARD'])).lower()+'\n')
