"""Conversion controls only, not live ScreenCaptureKit/audio qualification."""
import ctypes as C
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest


@unittest.skipUnless(sys.platform.startswith('linux') and shutil.which('cc'), 'Linux C conversion control')
class ScreenkitAudioTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory()
        library = str(Path(cls.directory.name) / 'screen_audio.so')
        source = Path(__file__).resolve().parents[1] / 'crates/core/src/platform/macos/screen_audio.c'
        subprocess.run(['cc', '-shared', '-fPIC', '-Wall', '-Wextra', '-Werror', str(source), '-lm', '-o', library], check=True)
        cls.lib = C.CDLL(library)
        cls.convert = cls.lib.foss_sck_pcm_to_s16le
        cls.convert.argtypes = [C.POINTER(C.c_float), C.POINTER(C.c_float), C.c_size_t, C.c_int, C.POINTER(C.c_uint8), C.c_size_t]
        cls.convert.restype = C.c_int

    @classmethod
    def tearDownClass(cls):
        cls.directory.cleanup()

    def test_planar_and_interleaved_preserve_stereo_and_saturate(self):
        left = [0, 1, -1, .5, -.5, 2, -2, float('nan'), float('inf')]
        right = list(reversed(left))
        expected_left = [0, 32767, -32768, 16384, -16384, 32767, -32768, 0, 0]
        expected = [v for pair in zip(expected_left, reversed(expected_left)) for v in pair]
        for planar in (0, 1):
            first = (C.c_float * (len(left) if planar else len(left) * 2))(*(
                left if planar else [v for pair in zip(left, right) for v in pair]))
            second = (C.c_float * len(right))(*right) if planar else None
            output = (C.c_uint8 * (len(left) * 4 + 4))(*([0x55] * (len(left) * 4 + 4)))
            self.assertEqual(self.convert(first, second, len(left), planar, output, len(left) * 4), 0)
            self.assertEqual(list(struct.unpack('<' + 'h' * len(expected), bytes(output)[:-4])), expected)
            self.assertEqual(bytes(output)[-4:], b'\x55' * 4)

    def test_invalid_pointers_counts_and_short_capacity_fail_without_writes(self):
        samples = (C.c_float * 2)(1, -1)
        output = (C.c_uint8 * 4)(*([0x55] * 4))
        for first, second, frames, planar, destination, capacity in (
            (None, None, 1, 0, output, 4), (samples, None, 1, 0, None, 4),
            (samples, None, 0, 0, output, 4), (samples, None, 48001, 0, output, 4),
            (samples, None, 1, 0, output, 3), (samples, None, 1, 1, output, 4),
        ):
            self.assertNotEqual(self.convert(first, second, frames, planar, destination, capacity), 0)
            self.assertEqual(bytes(output), b'\x55' * 4)
