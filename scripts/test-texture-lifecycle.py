#!/usr/bin/env python3
"""Bounded diagnostic repetition of existing probes; never retries away failure."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def commands(cycles):
    if not 1 <= cycles <= 20:
        raise ValueError('cycles must be between 1 and 20')
    for cycle in range(cycles):
        # First probe builds the diagnostic entrypoint; all later probes reuse it.
        yield cycle, 'open-close', [sys.executable, 'scripts/test-client-timing.py', '--texture', '--target-fps', '60'] + ([] if cycle == 0 else ['--skip-build'])
        yield cycle, 'refresh-120', [sys.executable, 'scripts/test-client-timing.py', '--texture', '--target-fps', '120', '--skip-build']
        yield cycle, 'restart', [sys.executable, 'scripts/test-client-reconnect.py']
        yield cycle, 'retained', [sys.executable, 'scripts/test-client-reconnect.py', '--retain']


def run(cycles, output):
    output = Path(output)
    # Never mix evidence across runs or overwrite an earlier failing reproduction.
    output.mkdir(parents=True, exist_ok=False)
    rows = []
    env = dict(os.environ, FOSS_RDP_TEST_FRONTENDS='flutter', FOSS_RDP_PROBE_TEXTURE='1', LIBGL_ALWAYS_SOFTWARE='1')
    for cycle, phase, command in commands(cycles):
        dest = output/f'{cycle:02}-{phase}'
        dest.mkdir()
        print(f'Texture lifecycle cycle {cycle + 1}/{cycles}: {phase}', flush=True)
        row = dict(cycle=cycle, phase=phase, command=command)
        # Clear disposable probe evidence so stale files cannot masquerade as
        # current results. Dedicated output directories are never removed.
        source = ROOT/('client-timing-results' if phase in ('open-close', 'refresh-120') else 'client-reconnect-results')
        if source.exists(): shutil.rmtree(source)
        try:
            with (dest/'runner.log').open('w') as log:
                result = subprocess.run(command, cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=420)
            row['returncode'] = result.returncode
        except subprocess.TimeoutExpired:
            row['timeout'] = True
        finally:
            if source.exists(): shutil.copytree(source, dest/'evidence')
            rows.append(row)
            (output/'execution.json').write_text(json.dumps(rows, indent=2)+'\n')
        if row.get('returncode') != 0:
            print((dest/'runner.log').read_text(errors='replace'), flush=True)
            raise RuntimeError(f'texture lifecycle failed: {row}; preserved in {dest}')
    print(f'All {len(rows)} lifecycle probes passed; no failures suppressed.', flush=True)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cycles', type=int, default=3, choices=range(1, 21))
    parser.add_argument('--output', default='texture-lifecycle-results')
    args = parser.parse_args()
    run(args.cycles, args.output)
