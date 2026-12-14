#!/usr/bin/env python3
"""Synthetic control-flow contract only; never substitutes for acceptance tests."""
import importlib.util
import json
import os
from pathlib import Path
import sys
ROOT=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location('planner',ROOT/'scripts/qualification-shadow.py')
planner=importlib.util.module_from_spec(spec);spec.loader.exec_module(planner)
CASES={'docs':['docs/guide.md'],'viewer':['crates/client/src/viewer_pacing.rs'],'full':['Cargo.lock']}
report=planner.plan(CASES[sys.argv[1]])
planner.activate(report,os.environ['GITHUB_OUTPUT'])
out=ROOT/'qualification-shadow-results';out.mkdir(exist_ok=True)
(out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
print('Synthetic selection contract:',sys.argv[1],'; not acceptance evidence')
