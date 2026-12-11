import array
import importlib.util
import math
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('audio_probe', Path(__file__).with_name('test-linux-audio.py'))
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)


class AudioSignalTests(unittest.TestCase):
    def test_stereo_generated_tones_match_both_channels(self):
        raw = array.array('h')
        for i in range(9600):
            raw.extend(int(10000 * math.sin(2 * math.pi * hz * i / 48000)) for hz in (440, 660))
        report = probe.verify_tone(raw.tobytes())
        self.assertEqual(report['recorded_frames'], 9600)
        self.assertGreater(report['channels'][0]['tone_power_ratio'], .99)
        self.assertGreater(report['channels'][1]['tone_power_ratio'], .99)

    def test_silence_is_not_successful_playback(self):
        with self.assertRaises(AssertionError):
            probe.verify_tone(bytes(48000))

    def test_wrong_channel_frequency_rejected(self):
        raw = array.array('h')
        for i in range(9600):
            raw.extend([int(10000 * math.sin(2 * math.pi * 440 * i / 48000))] * 2)
        with self.assertRaises(AssertionError):
            probe.verify_tone(raw.tobytes())
