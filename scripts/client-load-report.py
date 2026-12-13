#!/usr/bin/env python3
"""Summarize stage costs, not an end-to-end latency estimate."""
import json
from pathlib import Path
import sys


def summarize(reports):
    rows = []
    for scenario, report in reports.items():
        native = report['native']
        dart = report['dart_flutter']
        stages = {key: native[key] for key in ('decode', 'decoded_queue_residence')}
        stages.update({key: dart[key] for key in ('rgba_copy', 'rgba_to_ui_image_callback', 'image_ready_to_framework_frame_end',
                      'viewer_active_flutter_build', 'viewer_active_flutter_raster')})
        if report['elapsed_ms'] < 15000:
            raise ValueError('load scenario shorter than 15 seconds')
        minimum = 3 if scenario == 'idle' else 30
        if native['decoded_frames'] < minimum or dart['image_callbacks'] < minimum:
            raise ValueError('insufficient workload samples: ' + scenario)
        for key, stage in stages.items():
            if stage['samples'] < minimum or stage['p95_upper_us'] is None:
                raise ValueError('missing stage observations: ' + key)
        if scenario == 'tiled-changing':
            if report.get('synthetic_ui_image_distinct_tiles', 0) < 16:
                raise ValueError('tiled workload did not reach decoded UI image')
        rows.append({'scenario': scenario, 'elapsed_ms': report['elapsed_ms'],
                     'decoded': native['decoded_frames'], 'polled': native['polled_frames'],
                     'superseded': native['decoded_frames_superseded'],
                     'image_callbacks': dart['image_callbacks'],
                     'distinct_ui_tiles': report.get('synthetic_ui_image_distinct_tiles'),
                     'largest_observed_p95_stage': max(stages, key=lambda key: stages[key]['p95_upper_us']),
                     'stages': stages})
    if set(reports) != {'idle', 'changing', 'cpu-contention', 'tiled-changing'}:
        raise ValueError('expected all four controlled scenarios')
    return rows


def main():
    path = Path(sys.argv[1])
    rows = summarize(json.loads(path.read_text()))
    lines = ['# Client stage costs under synthetic load', '',
             'Microseconds; p95 values are histogram bucket upper bounds. Stages overlap; '
             'do not add them. Software-rendered CI is not physical presentation latency.', '',
             '| Scenario | Decoded / polled / superseded | Stage | Samples | Mean us | p95 upper us |',
             '| --- | --- | --- | --- | --- | --- |']
    for row in rows:
        for stage, values in row['stages'].items():
            lines.append(f"| {row['scenario']} | {row['decoded']}/{row['polled']}/{row['superseded']} | "
                         f"{stage} | {values['samples']} | {values['mean_us']:.1f} | {values['p95_upper_us']} |")
        compact = {key: value['p95_upper_us'] for key, value in row['stages'].items()}
        print('::notice::Client load ' + row['scenario'] + ' p95_upper_us=' + json.dumps(compact, separators=(',', ':')))
    path.with_suffix('.md').write_text('\n'.join(lines) + '\n')
    path.with_name('stage-summary.json').write_text(json.dumps(rows, indent=2) + '\n')


if __name__ == '__main__':
    main()
