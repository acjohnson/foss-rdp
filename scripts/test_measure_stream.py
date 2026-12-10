import contextlib
import importlib.util
import io
import json
from pathlib import Path
import select
import socket
import socketserver
import struct
import threading
import time
import unittest


spec = importlib.util.spec_from_file_location(
    "measure_stream", Path(__file__).with_name("measure-stream.py")
)
benchmark = importlib.util.module_from_spec(spec)
spec.loader.exec_module(benchmark)


def send_message(sock, message):
    data = json.dumps(message, separators=(",", ":")).encode()
    sock.sendall(struct.pack(">I", len(data)) + data)


def receive_message(sock):
    def read(n):
        data = bytearray()
        while len(data) < n:
            part = sock.recv(n - len(data))
            if not part:
                raise EOFError()
            data.extend(part)
        return data
    return json.loads(read(struct.unpack(">I", read(4))[0]))


class FakeServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


class StreamHandler(socketserver.BaseRequestHandler):
    def handle(self):
        self.request.settimeout(3)
        try:
            hello = receive_message(self.request)
            if hello.get("type") != "hello":
                return
            send_message(self.request, {"type": "hello", "version": 1, "server_name": "private-host"})
            if receive_message(self.request).get("type") != "start_stream":
                return
            send_message(self.request, {"type": "stream_started", "session_id": "private-session", "width": 640, "height": 480, "fps": 30, "codec": "h264"})
            next_frame = time.monotonic()
            while True:
                ready, _, _ = select.select([self.request], [], [], 0.01)
                if ready:
                    message = receive_message(self.request)
                    if message["type"] == "ping":
                        send_message(self.request, {"type": "pong", "seq": message["seq"]})
                    elif message["type"] == "stop_stream":
                        send_message(self.request, {"type": "stream_stopped"})
                        break
                if time.monotonic() >= next_frame:
                    send_message(self.request, {"type": "video_frame", "pts_us": 1, "key_frame": True, "data": [1, 2, 3, 255]})
                    next_frame = time.monotonic() + 0.02
            receive_message(self.request)  # bye
        except (EOFError, OSError):
            return


class FramingTests(unittest.TestCase):
    def test_partial_frame_and_wire_byte_counts(self):
        left, right = socket.socketpair()
        with left, right:
            wire = benchmark.FramedSocket(left, 2)
            payload = b'{"type":"pong","seq":7}'
            frame = struct.pack(">I", len(payload)) + payload
            def writer():
                for byte in frame:
                    right.sendall(bytes([byte]))
            thread = threading.Thread(target=writer)
            thread.start()
            self.assertEqual(wire.receive(), {"type": "pong", "seq": 7})
            thread.join(2)
            self.assertEqual(wire.wire_bytes_received, len(frame))
            wire.send({"type": "ping", "seq": 7})
            self.assertEqual(receive_message(right), {"type": "ping", "seq": 7})
            self.assertGreater(wire.wire_bytes_sent, 4)

    def test_rejects_oversized_invalid_and_truncated_frames(self):
        for packet in [struct.pack(">I", benchmark.MAX_FRAME_SIZE + 1), b'\x00\x00\x00\x02{}', b'\x00\x00\x00\x02{x', b'\x00\x00\x00\x03x']:
            left, right = socket.socketpair()
            with left, right:
                right.sendall(packet)
                right.shutdown(socket.SHUT_WR)
                with self.assertRaises(benchmark.BenchmarkError):
                    benchmark.FramedSocket(left, 1).receive()

    def test_nearest_rank_percentiles(self):
        self.assertIsNone(benchmark.percentile([], 0.95))
        self.assertEqual(benchmark.percentile([100, 1, 3, 4], 0.5), 3)
        self.assertEqual(benchmark.percentile([100, 1, 3, 4], 0.95), 100)

    def test_rejects_nonfinite_arguments(self):
        for value in ["nan", "inf", "0", "-1"]:
            with self.assertRaises(Exception):
                benchmark.positive_float(value)


class BenchmarkIntegrationTests(unittest.TestCase):
    def test_consecutive_streams_measure_rtt_and_do_not_report_contents(self):
        with FakeServer(("127.0.0.1", 0), StreamHandler) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    status = benchmark.main([
                        "--host", "127.0.0.1", "--port", str(server.server_address[1]),
                        "--duration", "0.25", "--connections", "2", "--ping-interval", "0.05", "--timeout", "2",
                    ])
                self.assertEqual(status, 0)
                report = json.loads(out.getvalue())
                self.assertEqual(len(report["connections"]), 2)
                for result in report["connections"]:
                    self.assertGreaterEqual(result["video_frames"], 2)
                    self.assertGreater(result["ping_samples"], 0)
                    self.assertEqual(result["encoded_h264_bytes"], result["video_frames"] * 4)
                    self.assertGreater(result["video_wire_bytes"], result["encoded_h264_bytes"])
                    self.assertIsNotNone(result["observed_fps"])
                    self.assertIsNotNone(result["first_frame_ms"])
                self.assertNotIn("private-host", out.getvalue())
                self.assertNotIn("private-session", out.getvalue())
                self.assertNotIn('"data"', out.getvalue())
            finally:
                server.shutdown()
                thread.join(2)

    def test_connection_failure_returns_nonzero(self):
        sock = socket.socket()
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        # Bound but not listening, so no other process can race to use the port.
        try:
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(benchmark.main(["--host", "127.0.0.1", "--port", str(port), "--timeout", "1"]), 1)
        finally:
            sock.close()


if __name__ == "__main__":
    unittest.main()
