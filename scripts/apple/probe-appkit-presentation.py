#!/usr/bin/env python3
"""Diagnose native bitmap/layer composition independently of minifb/Metal.

This records failures, not acceptance: the production viewer's strict pixel gate
still runs afterwards and remains the release prerequisite.
"""
import json
from pathlib import Path
import subprocess as S
import sys
import time


def run(output):
    output = Path(output).resolve()
    results = {}
    for mode in ('bitmap', 'layer', 'metal', 'mtk', 'mtk-nested', 'mtk-visible'):
        S.run(['xsetroot', '-solid', '#000000'], check=True, timeout=5)
        path = output / ('appkit-' + mode + '.log')
        with path.open('w') as log:
            process = S.Popen(['darling', 'shell', '/Volumes/SystemRoot' + str(output / 'appkit-presentation-probe'), mode], stdout=log, stderr=S.STDOUT)
            seen = set()
            samples = []
            try:
                deadline = time.monotonic() + 15
                while process.poll() is None and time.monotonic() < deadline:
                    result = S.run(['import', '-window', 'root', '-crop', '1x1+320+240', '+repage', '-depth', '8', 'rgb:-'], capture_output=True, timeout=5)
                    if result.returncode == 0 and len(result.stdout) == 3:
                        rgb = list(result.stdout)
                        if not samples or samples[-1] != rgb:
                            samples.append(rgb)
                        r, g, b = rgb
                        if r > 200 and g < 40 and b < 40:
                            seen.add('red')
                        if b > 200 and r < 40 and g < 40:
                            seen.add('blue')
                    time.sleep(0.05)
                if process.poll() is None:
                    process.kill()
                code = process.wait(timeout=5)
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=5)
        report = {'exit_code': code, 'visible_phases': sorted(seen), 'samples': samples[:20],
                  'passed': code == 0 and seen == {'red', 'blue'}}
        results[mode] = report
        # A failed diagnostic is explicitly not a passed presentation check.
        print('::notice::Independent AppKit presentation diagnostic ' + mode + ' ' + json.dumps(report), flush=True)
        print(path.read_text(errors='replace'), flush=True)
    (output / 'appkit-presentation.json').write_text(json.dumps(results, indent=2) + '\n')


if __name__ == '__main__':
    run(sys.argv[1])
