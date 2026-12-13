#!/usr/bin/env python3
"""Compare opt-in texture and portable paths without equating acquisition to scanout."""
import json
from pathlib import Path


def compare(baseline, texture):
    for report in (baseline, texture):
        if report['elapsed_ms'] < 15000 or report['target_fps'] != 120:
            raise ValueError('expected 15-second 120 target sessions')
        if report['native']['decode_errors'] or report.get('synthetic_ui_image_distinct_tiles', 0) < 16:
            raise ValueError('missing decoded pixel correctness')
    native = texture['native_texture']
    dart = texture['dart_flutter']
    if native['backend'] != 'linux_pixel_buffer' or native['raster_acquisitions'] < 30:
        raise ValueError('texture backend/progress not established')
    if dart['rgba_copy']['samples'] != 0 or dart['image_callbacks'] != 0:
        raise ValueError('texture path still copies Dart pixels or builds UI images')
    if baseline['dart_flutter']['image_callbacks'] < 30:
        raise ValueError('missing portable baseline')
    return dict(
        portable_image_callbacks_hz=baseline['dart_flutter']['image_callbacks'] * 1000 / baseline['elapsed_ms'],
        portable_framework_submission_hz=baseline['dart_flutter']['images_submitted_to_framework'] * 1000 / baseline['elapsed_ms'],
        texture_raster_acquisitions_hz=native['raster_acquisitions'] * 1000 / texture['elapsed_ms'],
        portable_decoded_hz=baseline['native']['decoded_frames'] * 1000 / baseline['elapsed_ms'],
        texture_decoded_hz=texture['native']['decoded_frames'] * 1000 / texture['elapsed_ms'],
        portable_viewer_cpu=baseline['viewer_process_cpu_seconds'] * 1000 / baseline['elapsed_ms'],
        texture_viewer_cpu=texture['viewer_process_cpu_seconds'] * 1000 / texture['elapsed_ms'],
        measurement='distinct client stage endpoints, not physical presentation; sequential session windows')


if __name__ == '__main__':
    root = Path('client-timing-results')
    result = compare(json.loads((root / 'refresh-120/tiled-changing-client-timing.json').read_text()),
                     json.loads((root / 'texture/refresh-120/tiled-changing-client-timing.json').read_text()))
    (root / 'texture-comparison.json').write_text(json.dumps(result, indent=2) + '\n')
    print('::notice::Native texture comparison ' + json.dumps(result, separators=(',', ':')))
