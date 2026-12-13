#!/usr/bin/env python3
"""Compare opt-in texture and portable paths without equating acquisition to scanout."""
import json
from pathlib import Path


def compare(baseline, texture, backend="linux_pixel_buffer"):
    for report in (baseline, texture):
        if report['elapsed_ms'] < 15000 or report['target_fps'] != 120:
            raise ValueError('expected 15-second 120 target sessions')
        if report['native']['decode_errors'] or report.get('synthetic_ui_image_distinct_tiles', 0) < 16:
            raise ValueError('missing decoded pixel correctness')
    native = texture['native_texture']
    dart = texture['dart_flutter']
    if native['backend'] != backend or native['raster_acquisitions'] < 30:
        raise ValueError('texture backend/progress not established')
    if dart['rgba_copy']['samples'] != 0 or dart['image_callbacks'] != 0:
        raise ValueError('texture path still copies Dart pixels or builds UI images')
    if backend == 'linux_gl_reuse':
        if native['storage_allocations'] != 1 or native['subimage_uploads'] < 29:
            raise ValueError('GL storage not reused for changing frames')
    if baseline['dart_flutter']['image_callbacks'] < 30:
        raise ValueError('missing portable baseline')
    return dict(backend=backend,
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
    baseline = json.loads((root / 'refresh-120/tiled-changing-client-timing.json').read_text())
    results = []
    for directory, backend in [('texture', 'linux_pixel_buffer'), ('texture-gl', 'linux_gl_reuse')]:
        result = compare(baseline, json.loads((root / directory / 'refresh-120/tiled-changing-client-timing.json').read_text()), backend)
        results.append(result)
        print('::notice::Native texture comparison ' + json.dumps(result, separators=(',', ':')))
    (root / 'texture-comparison.json').write_text(json.dumps(results, indent=2) + '\n')
