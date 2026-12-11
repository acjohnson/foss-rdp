#!/usr/bin/env python3
"""Read bounded server-local stage summaries; never infer input-to-photon time."""
import json
import re
import time


def summaries(text, marker='M4_PIPELINE_JSON'):
    return [json.loads(match) for match in re.findall(re.escape(marker) + r' (\{[^\n]*\})', text)]


def wait_for_summaries(path, count, timeout=5):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        values = summaries(path.read_text(errors='replace'))
        if len(values) >= count:
            return values[:count]
        time.sleep(0.05)
    raise RuntimeError(f'missing pipeline summaries: expected {count}, got {len(values)}')


def verify_damage(static, changing):
    for stream in static:
        skipped = stream['native_damage_skipped'] + stream['unchanged_skipped']
        if stream['capture_attempts'] < 10 or skipped * 2 <= stream['capture_attempts']:
            raise RuntimeError('static workload did not avoid a majority of pixel-read/encode opportunities')
        if stream['keyframes'] < 2 or stream['encoded_frames'] < 2:
            raise RuntimeError('static workload lost periodic keyframe refresh')
    if changing['encoded_frames'] <= max(stream['encoded_frames'] for stream in static):
        raise RuntimeError('changing workload did not deliver more updates than static refresh')
