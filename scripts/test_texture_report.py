import copy
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('texture_report', Path(__file__).with_name('texture-report.py'))
report = importlib.util.module_from_spec(spec)
spec.loader.exec_module(report)


def fixture():
    base = dict(elapsed_ms=15000, target_fps=120, synthetic_ui_image_distinct_tiles=32,
                native=dict(decode_errors=0, decoded_frames=900),
                dart_flutter=dict(image_callbacks=300, images_submitted_to_framework=270, rgba_copy=dict(samples=300)),
                viewer_process_cpu_seconds=30)
    texture = copy.deepcopy(base)
    texture['dart_flutter'] = dict(image_callbacks=0, rgba_copy=dict(samples=0))
    texture['native_texture'] = dict(backend='linux_pixel_buffer', raster_acquisitions=600)
    return base, texture


class TextureReportTests(unittest.TestCase):
    def test_distinct_endpoints_are_explicit(self):
        value = report.compare(*fixture())
        self.assertEqual(value['portable_image_callbacks_hz'], 20)
        self.assertEqual(value['texture_raster_acquisitions_hz'], 40)
        self.assertIn('not physical presentation', value['measurement'])

    def test_fallback_copy_or_no_pixels_cannot_pass(self):
        for mutation in ('fallback', 'copy', 'image', 'pixels', 'progress'):
            base, texture = fixture()
            if mutation == 'fallback': texture['native_texture']['backend'] = 'fallback'
            if mutation == 'copy': texture['dart_flutter']['rgba_copy']['samples'] = 1
            if mutation == 'image': texture['dart_flutter']['image_callbacks'] = 1
            if mutation == 'pixels': texture['synthetic_ui_image_distinct_tiles'] = 1
            if mutation == 'progress': texture['native_texture']['raster_acquisitions'] = 0
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                report.compare(base, texture)

    def test_gl_allocation_and_upload_claims_require_evidence(self):
        base, texture = fixture()
        texture['native_texture'].update(backend='linux_gl_reuse', storage_allocations=1, subimage_uploads=599)
        self.assertEqual(report.compare(base, texture, 'linux_gl_reuse')['backend'], 'linux_gl_reuse')
        texture['native_texture']['storage_allocations'] = 50
        with self.assertRaises(ValueError):
            report.compare(base, texture, 'linux_gl_reuse')
