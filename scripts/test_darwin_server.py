import ctypes as C
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('darwin_server', Path(__file__).parent / 'apple/test-darwin-server.py')
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)


class DarwinServerPixelAcceptanceTests(unittest.TestCase):
    colors = ((255, 0, 0), (0, 255, 0), (0, 0, 255), (255, 255, 0))

    def fixture(self, colors=None):
        data = (C.c_uint8 * (640 * 480 * 4))()
        for (x, y), rgb in zip(((160, 120), (480, 120), (160, 360), (480, 360)), colors or self.colors):
            offset = y * 2560 + x * 4
            data[offset:offset + 4] = (*rgb, 255)
        frame = probe.Frame(640, 480, 2560, len(data), data)
        return frame, data

    def test_asymmetric_orientation_and_channels_pass(self):
        frame, backing = self.fixture()
        self.assertEqual(probe.check_pixels(frame, self.colors), [list(rgb) + [255] for rgb in self.colors])

    def test_gray_black_flipped_and_wrong_channels_fail(self):
        for colors in (((236, 236, 236),) * 4, ((0, 0, 0),) * 4,
                       self.colors[2:] + self.colors[:2], tuple((b, g, r) for r, g, b in self.colors)):
            frame, backing = self.fixture(colors)
            with self.subTest(colors=colors), self.assertRaises(AssertionError):
                probe.check_pixels(frame, self.colors)

    def test_wrong_geometry_and_transparency_fail(self):
        for field in ('width', 'height', 'stride', 'length'):
            frame, backing = self.fixture()
            setattr(frame, field, 0)
            with self.subTest(field=field), self.assertRaises(AssertionError):
                probe.check_pixels(frame, self.colors)
        frame, backing = self.fixture()
        backing[120 * 2560 + 160 * 4 + 3] = 0
        with self.assertRaises(AssertionError):
            probe.check_pixels(frame, self.colors)
