import copy
import unittest
from av_stamp_proxy import rewrite


class StampProxyTests(unittest.TestCase):
    def test_only_independent_video_frames_are_duplicated(self):
        frame = dict(type='video_frame', pts_us=1, key_frame=True, data=[1, 2, 3])
        messages, _, _ = rewrite(frame, 'early', 100_000, None)
        self.assertEqual([m['pts_us'] for m in messages], [100_000, 110_000, 120_000])
        self.assertTrue(all(m['data'] == [1, 2, 3] for m in messages))
        frame['key_frame'] = False
        self.assertEqual(len(rewrite(frame, 'early', 100_000, None)[0]), 1)

    def test_missing_and_frozen_source_metadata_preserve_pcm(self):
        packet = dict(type='audio_packet', packet=dict(sample_time_us=10, pts_us=20, data=[42]))
        messages, source, _ = rewrite(copy.deepcopy(packet), 'missing', None, None)
        self.assertNotIn('sample_time_us', messages[0]['packet'])
        self.assertEqual(messages[0]['packet']['data'], [42])
        messages, _, frozen = rewrite(copy.deepcopy(packet), 'frozen', None, None)
        packet['packet']['sample_time_us'] = 30
        messages, source, _ = rewrite(packet, 'frozen', source, frozen)
        self.assertEqual(source, 30)
        self.assertEqual(messages[0]['packet']['sample_time_us'], 10)

    def test_late_extreme_and_normal_do_not_mutate_codec_data(self):
        frame = dict(type='video_frame', pts_us=7, key_frame=False, data=[9])
        self.assertEqual(rewrite(copy.deepcopy(frame), 'late', 100, None)[0][0]['pts_us'], 0)
        self.assertEqual(rewrite(copy.deepcopy(frame), 'extreme', 100, None)[0][0]['pts_us'], 5_000_100)
        self.assertEqual(rewrite(copy.deepcopy(frame), 'normal', 100, None)[0][0], frame)
