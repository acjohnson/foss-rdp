#!/usr/bin/env python3
"""Matched PR53 reference, cache-only control, and capped frame-aware experiment."""
import importlib.util
from pathlib import Path
spec = importlib.util.spec_from_file_location('decode_window', Path(__file__).with_name('test-rust-decode-window.py'))
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)
import contextlib
import sys
output = sys.stdout
class ProbeLog:
    def write(self, text): return output.write(text.replace('::notice::', 'Detailed measurement: '))
    def flush(self): output.flush()
with contextlib.redirect_stdout(ProbeLog()):
    probe.run('rust-frame-aware-results', ('target', 'target-cached', 'frame-aware'))
# Compact, separate evidence per renderer; full stage/raw results in artifact.
import json
root = Path('rust-frame-aware-results')
summary = json.loads((root/'replay.json').read_text())['summary']
live = json.loads((root/'live.json').read_text())
for backend in probe.reporter.MODES:
    replay = [dict(pacing=c['pacing'], rates={rate:dict(decoded_hz=r['decoded_cadence_hz'], consumed_hz=r['consumed_cadence_hz'], consumed=r['consumed'], viewer_cores=r['viewer_cpu_cores']) for rate,r in c['rates'].items()}) for c in summary['configurations'] if c['backend']==backend]
    observed = [dict(pacing=r['pacing'], decoded_hz=r['decoded_during_loop_hz'], consumed_hz=r['unique_frame_consumption_hz'], viewer_cores=r['viewer_cpu_core_equivalents']) for r in live if r['backend']==backend]
    print('::notice::Frame-aware comparison '+json.dumps(dict(backend=backend,replay=replay,live=observed),separators=(',',':')),flush=True)
