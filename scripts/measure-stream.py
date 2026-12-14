#!/usr/bin/env python3
"""Measure a foss-rdp stream without displaying or recording its contents.

The output is an aggregate transport baseline, not an input-to-photon latency
measurement: ping RTT includes client processing and server queueing, and no
clock synchronization between hosts is assumed. The current protocol encodes
video in JSON, so wire bytes are deliberately counted separately from H.264
bytes. Run only against a server you own or are authorized to use.
"""

import argparse
import json
import math
import socket
import struct
import sys
import time

PROTOCOL_VERSION = 1
MAX_FRAME_SIZE = 16 * 1024 * 1024


class BenchmarkError(Exception):
    pass


def positive_float(value):
    try:
        number = float(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError("must be a positive number") from error
    if not math.isfinite(number) or number <= 0:
        raise argparse.ArgumentTypeError("must be a finite positive number")
    return number


def positive_int(value):
    try:
        number = int(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError("must be a positive integer") from error
    if number <= 0:
        raise argparse.ArgumentTypeError("must be a positive integer")
    return number


def percentile(values, percent):
    """Nearest-rank percentile; no interpolation or invented observations."""
    if not values:
        return None
    ordered = sorted(values)
    return ordered[max(0, math.ceil(percent * len(ordered)) - 1)]


class FramedSocket:
    def __init__(self, sock, timeout):
        self.sock = sock
        self.timeout = timeout
        self.wire_bytes_received = 0
        self.wire_bytes_sent = 0

    def send(self, message):
        payload = json.dumps(message, separators=(",", ":")).encode("utf-8")
        if len(payload) > MAX_FRAME_SIZE:
            raise BenchmarkError("outbound message exceeds frame limit")
        frame = struct.pack(">I", len(payload)) + payload
        self.sock.settimeout(self.timeout)
        self.sock.sendall(frame)
        self.wire_bytes_sent += len(frame)

    def _read_exact(self, size, deadline):
        data = bytearray()
        while len(data) < size:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise BenchmarkError("timed out reading a framed message")
            self.sock.settimeout(remaining)
            chunk = self.sock.recv(min(size - len(data), 65536))
            if not chunk:
                raise BenchmarkError("connection closed mid-message")
            data.extend(chunk)
            self.wire_bytes_received += len(chunk)
        return bytes(data)

    def receive(self, deadline=None):
        if deadline is None:
            deadline = time.monotonic() + self.timeout
        size = struct.unpack(">I", self._read_exact(4, deadline))[0]
        if size > MAX_FRAME_SIZE:
            raise BenchmarkError("server message exceeds frame limit")
        try:
            message = json.loads(self._read_exact(size, deadline))
        except (UnicodeDecodeError, json.JSONDecodeError) as error:
            raise BenchmarkError("server sent invalid JSON") from error
        if not isinstance(message, dict) or not isinstance(message.get("type"), str):
            raise BenchmarkError("server sent an invalid message")
        return message


def expect_type(message, expected):
    if message.get("type") == "error":
        raise BenchmarkError("server returned an error: " + str(message.get("message", "unknown")))
    if message.get("type") != expected:
        raise BenchmarkError(f"expected {expected}, received {message.get('type')}")


def measure_connection(host, port, display, duration, ping_interval, timeout):
    started = time.monotonic()
    with socket.create_connection((host, port), timeout=timeout) as sock:
        sock.settimeout(timeout)
        wire = FramedSocket(sock, timeout)
        wire.send({"type": "hello", "version": PROTOCOL_VERSION, "client_name": "foss-rdp-benchmark"})
        hello = wire.receive()
        expect_type(hello, "hello")
        if hello.get("version") != PROTOCOL_VERSION:
            raise BenchmarkError("server protocol version is incompatible")
        handshake_ms = (time.monotonic() - started) * 1000
        request_at = time.monotonic()
        wire.send({"type": "start_stream", "display": display})
        info = wire.receive()
        expect_type(info, "stream_started")
        stream_at = time.monotonic()
        width, height, fps = info.get("width"), info.get("height"), info.get("fps")
        if any(not isinstance(n, int) or isinstance(n, bool) or n <= 0 for n in (width, height, fps)):
            raise BenchmarkError("server returned invalid stream dimensions or frame rate")
        if info.get("codec") != "h264":
            raise BenchmarkError("server returned an unsupported codec")

        deadline = stream_at + duration
        next_ping = stream_at
        outstanding = None
        seq = 0
        rtts = []
        frame_count = 0
        first_frame_at = None
        last_frame_at = None
        encoded_bytes = 0
        video_wire_bytes = 0
        first_frame_ms = None
        first_frame_key = None
        while time.monotonic() < deadline:
            now = time.monotonic()
            if outstanding is None and now >= next_ping:
                seq += 1
                wire.send({"type": "ping", "seq": seq})
                outstanding = (seq, time.monotonic())
                next_ping = now + ping_interval
            before = wire.wire_bytes_received
            message = wire.receive()
            now = time.monotonic()
            kind = message["type"]
            if kind == "video_frame":
                data = message.get("data")
                if not isinstance(data, list):
                    raise BenchmarkError("invalid video payload")
                encoded_bytes += len(data)
                video_wire_bytes += wire.wire_bytes_received - before
                frame_count += 1
                last_frame_at = now
                if first_frame_at is None:
                    first_frame_at = now
                    first_frame_key = message.get("key_frame") is True
                    first_frame_ms = (now - request_at) * 1000
            elif kind == "pong":
                if outstanding is not None and message.get("seq") == outstanding[0]:
                    rtts.append((now - outstanding[1]) * 1000)
                    outstanding = None
            elif kind == "error":
                raise BenchmarkError("server returned an error: " + str(message.get("message", "unknown")))
            else:
                raise BenchmarkError(f"unexpected message while streaming: {kind}")
        end_at = time.monotonic()
        received_during_stream = wire.wire_bytes_received
        sent_during_stream = wire.wire_bytes_sent

        # Drain queued frames until the stop acknowledgment; stop is bounded by
        # the socket timeout and a separate overall deadline.
        wire.send({"type": "stop_stream"})
        stop_deadline = time.monotonic() + timeout
        while True:
            remaining = stop_deadline - time.monotonic()
            if remaining <= 0:
                raise BenchmarkError("timed out stopping stream")
            message = wire.receive(deadline=stop_deadline)
            if message["type"] == "stream_stopped":
                break
            if message["type"] not in ("video_frame", "pong"):
                expect_type(message, "stream_stopped")
        wire.send({"type": "bye"})
        elapsed = max(end_at - stream_at, 1e-9)
        frame_span = last_frame_at - first_frame_at if frame_count > 1 else 0
        return {
            "stream": {"width": width, "height": height, "target_fps": fps, "codec": "h264"},
            "handshake_ms": round(handshake_ms, 3),
            "stream_start_ms": round((stream_at - request_at) * 1000, 3),
            "first_frame_key": first_frame_key,
            "first_frame_ms": round(first_frame_ms, 3) if first_frame_ms is not None else None,
            "measurement_seconds": round(elapsed, 3),
            "video_frames": frame_count,
            "observed_fps": round((frame_count - 1) / frame_span, 3) if frame_span > 0 else None,
            "encoded_h264_bytes": encoded_bytes,
            "video_wire_bytes": video_wire_bytes,
            "received_wire_bytes_including_setup": received_during_stream,
            "sent_wire_bytes_including_setup": sent_during_stream,
            "video_wire_mbps": round(video_wire_bytes * 8 / elapsed / 1_000_000, 3),
            "ping_samples": len(rtts),
            "ping_unanswered_at_end": outstanding is not None,
            "ping_rtt_ms": {
                "min": round(min(rtts), 3) if rtts else None,
                "median": round(percentile(rtts, 0.5), 3) if rtts else None,
                "p95": round(percentile(rtts, 0.95), 3) if rtts else None,
                "max": round(max(rtts), 3) if rtts else None,
            },
        }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", required=True, help="server hostname or IP")
    parser.add_argument("--port", type=positive_int, default=4891)
    parser.add_argument("--display", type=int, default=0)
    parser.add_argument("--duration", type=positive_float, default=10, help="measurement seconds per connection")
    parser.add_argument("--connections", type=positive_int, default=1, help="consecutive connections")
    parser.add_argument("--ping-interval", type=positive_float, default=1)
    parser.add_argument("--timeout", type=positive_float, default=15, help="socket and stop timeout in seconds")
    args = parser.parse_args(argv)
    if args.port > 65535 or args.display < 0 or args.display > 0xffffffff:
        parser.error("port must be 1–65535 and display must be a non-negative 32-bit integer")
    results = []
    try:
        for _ in range(args.connections):
            results.append(measure_connection(args.host, args.port, args.display, args.duration, args.ping_interval, args.timeout))
    except (OSError, BenchmarkError) as error:
        print(f"benchmark failed: {error}", file=sys.stderr)
        return 1
    print(json.dumps({
        "schema_version": 1,
        "measurement": "framed TCP receiver; no display, no decoding",
        "notes": [
            "Ping RTT includes client processing, TCP transport, and server queueing; it is not input-to-photon latency.",
            "Wire bytes include the length prefix and JSON overhead; H.264 bytes are reported separately.",
            "Measurements depend on the chosen desktop workload and environment; loopback is not a physical LAN.",
        ],
        "connections": results,
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
