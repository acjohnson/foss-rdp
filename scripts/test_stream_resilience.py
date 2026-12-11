import importlib.util
from pathlib import Path
import socket
import struct
import unittest
from unittest.mock import Mock, patch

spec = importlib.util.spec_from_file_location("resilience", Path(__file__).with_name("stream-resilience.py"))
resilience = importlib.util.module_from_spec(spec)
spec.loader.exec_module(resilience)


class ResilienceTests(unittest.TestCase):
    def test_progress_requires_both_video_and_pings(self):
        for frames, pings in [(0, 2), (1, 2), (2, 0)]:
            with self.assertRaises(RuntimeError):
                resilience.require_progress({"video_frames": frames, "ping_samples": pings})
        resilience.require_progress({"video_frames": 2, "ping_samples": 1})

    def test_reset_uses_abortive_close(self):
        sock = Mock()
        resilience.reset(sock)
        sock.setsockopt.assert_called_once_with(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
        sock.close.assert_called_once()

    def test_failed_handshake_closes_socket(self):
        sock = Mock()
        benchmark = Mock()
        benchmark.FramedSocket.return_value.receive.side_effect = TimeoutError("no reply")
        with patch.object(resilience.socket, "socket", return_value=sock):
            with self.assertRaises(TimeoutError):
                resilience.start_stream(benchmark, 1234)
        sock.close.assert_called_once()

    def test_stalled_connection_is_reset_even_when_healthy_probe_fails(self):
        sock = Mock()
        benchmark = Mock()
        benchmark.measure_connection.side_effect = [
            {"video_frames": 3, "ping_samples": 2}, TimeoutError("healthy session stalled")]
        with patch.object(resilience, "start_stream", return_value=sock), patch.object(resilience.time, "sleep"):
            with self.assertRaises(TimeoutError):
                resilience.exercise(benchmark, 1234)
        self.assertEqual(sock.close.call_count, 2)
