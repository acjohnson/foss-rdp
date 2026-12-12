#!/usr/bin/env python3
"""Diagnose native bitmap/layer composition independently of minifb/Metal.

Raw stock MetalKit cases diagnose the pinned runtime's initialization defect.
Bitmap, CALayer, raw Metal and explicitly visible MTKView are positive controls;
the production viewer's strict pixel gate still runs afterwards.
"""
import json
import re
from pathlib import Path
import subprocess as S
import sys
import time


REQUIRED_CONTROLS = ('bitmap', 'layer', 'metal', 'mtk-visible')


def visible_phase(rgb):
    if len(rgb) != 3:
        return None
    r, g, b = rgb
    if r > 200 and g < 40 and b < 40:
        return 'red'
    if b > 200 and r < 40 and g < 40:
        return 'blue'
    return None


def validate_controls(results):
    missing = [name for name in REQUIRED_CONTROLS if not results.get(name, {}).get('passed')]
    if missing:
        raise AssertionError('Independent native presentation positive controls failed: ' + ', '.join(missing))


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
                        phase = visible_phase(rgb)
                        if phase:
                            seen.add(phase)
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
        text = path.read_text(errors='replace')
        initial = re.search(r'MTK_INITIAL_LAYER opacity=([0-9.e+-]+) alpha=([0-9.e+-]+)', text)
        if initial:
            report['initial_layer_opacity'] = float(initial[1])
            report['initial_view_alpha'] = float(initial[2])
        results[mode] = report
        # A failed diagnostic is explicitly not a passed presentation check.
        print('Independent AppKit presentation diagnostic ' + mode + ' ' + json.dumps(report), flush=True)
        print(text, flush=True)
    (output / 'appkit-presentation.json').write_text(json.dumps(results, indent=2) + '\n')
    validate_controls(results)
    print('::notice::Independent AppKit bitmap/layer/Metal/visible-MTK controls passed; stock MTK initialization is diagnostic only. ' + json.dumps(results), flush=True)


if __name__ == '__main__':
    run(sys.argv[1])
