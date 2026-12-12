import array
import importlib.util
import math
from pathlib import Path
import unittest
from unittest.mock import patch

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


class SchedulingAcceptanceTests(unittest.TestCase):
    def setUp(self):
        self.before = dict(aligned_releases=4, held_releases=2, superseded_frames=3,
                           fallback_releases=1)
        self.current = dict(self.before, aligned_releases=5, held_releases=3,
                            superseded_frames=5, fallback_releases=2,
                            last_release_video_minus_audio_estimate_us=None)

    def ready(self, snapshot, **overrides):
        flags = dict(frames_advanced=True, wire_advanced=True)
        flags.update(overrides)
        return probe.scheduling_ready('early', 'aligned_releases', snapshot, self.before, **flags)

    def test_cumulative_success_then_null_fallback_waits_for_measured_release(self):
        # Exact reported race: aligned/held counters advanced, but a subsequent
        # fallback has overwritten the latest release's optional skew with null.
        valid = dict(self.current, aligned_releases=6,
                     last_release_video_minus_audio_estimate_us=-19_999)
        snapshots = iter([self.current, valid])
        observed = []
        def check():
            current = next(snapshots)
            observed.append(current)
            return current if self.ready(current) else None
        with patch.object(probe.time, 'sleep'):
            result = probe.wait_for(check, 1)
        self.assertIs(result, valid)
        self.assertEqual(len(observed), 2)
        self.assertIsNone(self.current['last_release_video_minus_audio_estimate_us'])

    def test_missing_invalid_and_out_of_range_skew_never_pass(self):
        for skew in (None, True, '0', 0.0, -20_001, 20_001):
            with self.subTest(skew=skew):
                current = dict(self.current, last_release_video_minus_audio_estimate_us=skew)
                self.assertFalse(self.ready(current))
                # Deterministic deadline; never treat absent timing as success.
                with patch.object(probe.time, 'monotonic', side_effect=[0, 0, 2]), patch.object(probe.time, 'sleep'):
                    with self.assertRaisesRegex(AssertionError, 'timed out'):
                        probe.wait_for(lambda: current if self.ready(current) else None, 1)

    def test_zero_and_both_tolerance_boundaries_are_valid(self):
        for skew in (-20_000, 0, 20_000):
            self.assertTrue(self.ready(dict(self.current, last_release_video_minus_audio_estimate_us=skew)))

    def test_measured_skew_does_not_replace_counter_or_wire_requirements(self):
        valid = dict(self.current, last_release_video_minus_audio_estimate_us=0)
        for key in ('aligned_releases', 'held_releases', 'superseded_frames'):
            self.assertFalse(self.ready(dict(valid, **{key:self.before[key]})))
        self.assertFalse(self.ready(valid, frames_advanced=False))
        self.assertFalse(self.ready(valid, wire_advanced=False))

    def test_expected_missing_clock_fallback_still_accepts_null(self):
        for mode in ('missing', 'frozen', 'extreme'):
            self.assertTrue(probe.scheduling_ready(mode, 'fallback_releases', self.current,
                self.before, frames_advanced=True, wire_advanced=True))
