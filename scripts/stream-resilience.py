#!/usr/bin/env python3
"""Bounded transport fault probes. No input, decoding, or robustness claims."""
import socket
import struct
import time


def start_stream(benchmark, port):
    sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    try:
        # Set before connect so TCP window negotiation reflects a small reader.
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
        sock.settimeout(10)
        sock.connect(("127.0.0.1", port))
        wire = benchmark.FramedSocket(sock, 10)
        wire.send({"type": "hello", "version": 1, "client_name": "m4-fault-probe"})
        benchmark.expect_type(wire.receive(), "hello")
        wire.send({"type": "start_stream", "display": 0})
        benchmark.expect_type(wire.receive(), "stream_started")
        benchmark.expect_type(wire.receive(), "video_frame")
        return sock
    except BaseException:
        sock.close()
        raise


def reset(sock):
    # Abort rather than FIN: exercise the writer's socket error path.
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
    sock.close()


def exercise(benchmark, port, duration=2):
    results = []
    for scenario in ("abrupt_disconnect", "stalled_reader"):
        sock = start_stream(benchmark, port)
        try:
            if scenario == "stalled_reader":
                # No recv calls on this connection. A distinct healthy session
                # must still exchange video and ping replies concurrently.
                time.sleep(1)
                healthy = benchmark.measure_connection("127.0.0.1", port, 0, duration, 0.25, 10)
                require_progress(healthy)
            else:
                healthy = None
        finally:
            reset(sock)
        recovery = benchmark.measure_connection("127.0.0.1", port, 0, duration, 0.25, 10)
        require_progress(recovery)
        results.append({"scenario": scenario, "concurrent_healthy_connection": healthy,
                        "fresh_connection_after_reset": recovery})
    return results


def require_progress(result):
    if result["video_frames"] < 2 or result["ping_samples"] < 1:
        raise RuntimeError("fault recovery did not receive video and ping replies")
