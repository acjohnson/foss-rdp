#!/usr/bin/env python3
"""Observed software-runner throughput, not display refresh certification."""
import json
from pathlib import Path

STAGES = ('decode', 'decoded_queue_residence', 'rgba_copy',
          'rgba_to_ui_image_callback', 'image_ready_to_framework_frame_end',
          'viewer_active_flutter_build', 'viewer_active_flutter_raster')


def summarize(reports, preset="balanced"):
    if set(reports) != {60, 90, 120}:
        raise ValueError('expected 60/90/120 targets')
    rows = []
    for target, report in sorted(reports.items()):
        if report['encoder_preset'] != preset:
            raise ValueError('mislabeled encoder preset')
        if report['target_fps'] != target or report['elapsed_ms'] < 15000:
            raise ValueError('wrong target or insufficient measurement duration')
        native, dart = report['native'], report['dart_flutter']
        source = report['source']
        if source['target_fps'] != target or source['elapsed_seconds'] < 10 or source['updates'] < 30:
            raise ValueError('missing animated source progress')
        if report.get('synthetic_ui_image_distinct_tiles', 0) < 16:
            raise ValueError('missing decoded tiled image')
        if native['decode_errors'] != 0:
            raise ValueError('decode errors')
        stages = {}
        for name in STAGES:
            stage = (native if name in STAGES[:2] else dart)[name]
            if stage['samples'] < 30 or stage['p95_upper_us'] is None:
                raise ValueError('insufficient observations: ' + name)
            stages[name] = stage['p95_upper_us']
        seconds = report['elapsed_ms'] / 1000
        if any(report[key] < 0 for key in ('viewer_process_cpu_seconds', 'server_process_cpu_seconds')):
            raise ValueError('invalid process CPU time')
        headless = report['headless']
        if headless['decoded_frames'] != 120 or headless['elapsed_seconds'] <= 0 or headless['decoded_hz'] <= 0:
            raise ValueError('missing headless comparison')
        pipeline_stages = {}
        for session in ('viewer', 'headless'):
            pipeline = report['server_pipeline'][session]
            if pipeline['encoded_frames'] < 30:
                raise ValueError('insufficient server encoded progress')
            pipeline_stages[session] = {}
            for name in ('capture_or_damage_poll', 'pixel_compare', 'encode', 'queue_reservation_wait'):
                stage = pipeline[name]
                if stage['samples'] < 30 or stage['p95_upper_us'] is None:
                    raise ValueError('missing server stage: ' + name)
                pipeline_stages[session][name] = stage
        rows.append(dict(target_fps=target, encoder_preset=preset,
                         server_pipeline_stages=pipeline_stages,
                         headless_decode_hz=headless['decoded_hz'],
                         source_update_hz=source['updates'] / source['elapsed_seconds'],
                         decoded_hz=native['decoded_frames'] / seconds,
                         image_callback_hz=dart['image_callbacks'] / seconds,
                         framework_submission_hz=dart['images_submitted_to_framework'] / seconds,
                         superseded_decoded=native['decoded_frames_superseded'],
                         pending_image_poll_ticks=dart['poll_ticks_while_image_pending'],
                         server_cpu_core_equivalents=report['server_process_cpu_seconds'] / seconds,
                         viewer_cpu_core_equivalents=report['viewer_process_cpu_seconds'] / seconds,
                         stage_p95_upper_us=stages))
    return rows


def main():
    root = Path('client-timing-results')
    rows = []
    for preset in ('balanced', 'fast'):
        suffix = '-fast' if preset == 'fast' else ''
        reports = {target: json.loads((root / f'refresh-{target}{suffix}' / 'tiled-changing-client-timing.json').read_text())
                   for target in (60, 90, 120)}
        rows.extend(summarize(reports, preset))
    (root / 'high-refresh-summary.json').write_text(json.dumps(rows, indent=2) + '\n')
    for row in rows:
        print('::notice::High refresh observed ' + json.dumps(row, separators=(',', ':')))


if __name__ == '__main__':
    main()
