#!/usr/bin/env python3
"""Linux-only bounded stability gates; real server, no remote input or recording."""
import importlib.util
from pathlib import Path
import re
import socket
import time

spec = importlib.util.spec_from_file_location("faults", Path(__file__).with_name("stream-resilience.py"))
faults = importlib.util.module_from_spec(spec)
spec.loader.exec_module(faults)


def resources(pid):
    status = Path(f"/proc/{pid}/status").read_text()
    return {"rss_kib": int(re.search(r"^VmRSS:\s+(\d+)", status, re.M)[1]),
            "threads": int(re.search(r"^Threads:\s+(\d+)", status, re.M)[1]),
            "fds": len(list(Path(f"/proc/{pid}/fd").iterdir()))}


def wait_workers_released(log_path, timeout=15):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        log = log_path.read_text(errors="replace")
        acquired = log.count("stream worker acquired")
        released = log.count("stream worker released")
        if acquired and acquired == released:
            return {"acquired": acquired, "released": released}
        time.sleep(0.1)
    raise RuntimeError(f"capture workers not reclaimed within {timeout}s: {acquired} acquired, {released} released")


def run(benchmark, port, pid, log_path, soak_seconds=30, churn=12):
    wait_workers_released(log_path)
    baseline = resources(pid)
    # Graceful warmup has run already. Include RST, FIN, write-half-close and
    # clients that remain connected but stop consuming video for >write timeout.
    for mode in ("reset", "fin", "half_close", "stalled"):
        sock = faults.start_stream(benchmark, port)
        try:
            if mode == "half_close":
                sock.shutdown(socket.SHUT_WR)
                # Do not read queued frames while the server sees reader EOF.
                time.sleep(1)
            elif mode == "stalled":
                healthy = benchmark.measure_connection("127.0.0.1", port, 0, 15, 0.5, 20)
                faults.require_progress(healthy)
                # Still-open non-reading socket must have lost its capture
                # worker to the writer deadline, not just release on RST.
                wait_workers_released(log_path)
        finally:
            if mode == "reset":
                faults.reset(sock)
            else:
                sock.close()
        wait_workers_released(log_path)
    for _ in range(churn):
        faults.reset(faults.start_stream(benchmark, port))
        wait_workers_released(log_path)
    # An incomplete pre-handshake frame must not retain a writer forever.
    with socket.create_connection(("127.0.0.1", port), timeout=5) as sock:
        sock.sendall(b"\x00\x00\x00\x20{\"")
    soak = benchmark.measure_connection("127.0.0.1", port, 0, soak_seconds, 0.5, 15)
    faults.require_progress(soak)
    workers = wait_workers_released(log_path)
    time.sleep(1)
    final = resources(pid)
    # Allocators and Tokio's blocking pool retain high-water allocations and
    # idle threads. Gates catch gross per-session growth, not byte-perfect frees.
    if final["rss_kib"] - baseline["rss_kib"] > 96 * 1024:
        raise RuntimeError(f"RSS growth exceeds 96 MiB after warmup: {baseline} -> {final}")
    if final["fds"] - baseline["fds"] > 3:
        raise RuntimeError(f"file descriptor growth exceeds allowance: {baseline} -> {final}")
    if final["threads"] - baseline["threads"] > 8:
        raise RuntimeError(f"thread growth exceeds blocking-pool allowance: {baseline} -> {final}")
    return {"baseline": baseline, "final": final, "workers": workers,
            "churn_connections": churn, "soak": soak,
            "faults": ["reset", "fin", "half_close", "stalled_reader", "truncated_hello"]}
