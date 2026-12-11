#!/usr/bin/env python3
"""Run under xvfb-run: real X11 capture/encode/TCP baseline, no remote input."""

import argparse
import importlib.util
import json
import os
from pathlib import Path
import queue
import re
import subprocess
import threading
import time

spec = importlib.util.spec_from_file_location("measure_stream", Path(__file__).with_name("measure-stream.py"))
benchmark = importlib.util.module_from_spec(spec)
spec.loader.exec_module(benchmark)
fault_spec = importlib.util.spec_from_file_location("stream_resilience", Path(__file__).with_name("stream-resilience.py"))
resilience = importlib.util.module_from_spec(fault_spec)
fault_spec.loader.exec_module(resilience)


def run(server_binary, output, duration, connections, stability=False, soak_seconds=30, churn=12, verify_damage=False):
    output.mkdir(parents=True, exist_ok=True)
    environment = os.environ.copy()
    environment["NO_COLOR"] = "1"
    with (output / "server.log").open("w", encoding="utf-8") as log:
        server = subprocess.Popen([
            str(server_binary.resolve()), "--host", "127.0.0.1", "--port", "0",
            "--capture-backend", "x11", "--no-input", "--fps", "30",
        ], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=environment)
        ready = queue.Queue()
        def read_log():
            for line in server.stdout:
                log.write(line)
                log.flush()
                match = re.search(r"listening on 127\.0\.0\.1:(\d+)", line)
                if match:
                    ready.put(int(match.group(1)))
        reader = threading.Thread(target=read_log, daemon=True)
        reader.start()
        stop_animation = threading.Event()
        animator = None
        workload = None
        animation_errors = queue.Queue()
        try:
            port = ready.get(timeout=15)
            if stability:
                workload = subprocess.Popen(["python3", str(Path(__file__).with_name("stability-workload.py"))], stdout=subprocess.PIPE, text=True)
                workload_ready = queue.Queue()
                def read_workload():
                    workload_ready.put(workload.stdout.readline().strip())
                threading.Thread(target=read_workload, daemon=True).start()
                if workload_ready.get(timeout=10) != "workload ready":
                    raise RuntimeError("stability workload failed to start")
            results = []
            for _ in range(connections):
                results.append(benchmark.measure_connection("127.0.0.1", port, 0, duration, 0.5, 15))
            def animate():
                colors = ["#112233", "#774422", "#226644", "#663366"]
                index = 0
                try:
                    while not stop_animation.is_set():
                        subprocess.run(["xsetroot", "-solid", colors[index % len(colors)]], check=True, timeout=5)
                        index += 1
                        stop_animation.wait(0.2)
                except Exception as error:
                    animation_errors.put(error)
            animator = threading.Thread(target=animate, daemon=True)
            animator.start()
            changing = benchmark.measure_connection("127.0.0.1", port, 0, duration, 0.5, 15)
            stop_animation.set()
            animator.join(7)
            if not animation_errors.empty():
                raise RuntimeError("changing-desktop workload failed") from animation_errors.get()
            for result in results + [changing]:
                if result["video_frames"] < 2 or result["ping_samples"] < 1:
                    raise RuntimeError("baseline did not receive video and ping replies")
            pipeline_spec = importlib.util.spec_from_file_location("pipeline_report", Path(__file__).with_name("pipeline-report.py"))
            pipeline = importlib.util.module_from_spec(pipeline_spec)
            pipeline_spec.loader.exec_module(pipeline)
            stages = pipeline.wait_for_summaries(output / "server.log", connections + 1)
            if verify_damage:
                pipeline.verify_damage(stages[:connections], stages[connections])
                print("::notice::M4 damage accepted " + json.dumps({
                    "static_attempts": stages[0]["capture_attempts"],
                    "static_native_skips": stages[0]["native_damage_skipped"],
                    "static_pixel_skips": stages[0]["unchanged_skipped"],
                    "static_encodes": stages[0]["encoded_frames"],
                    "changing_encodes": stages[connections]["encoded_frames"],
                    "static_encode_p95_upper_us": stages[0]["encode"]["p95_upper_us"],
                    "changing_encode_p95_upper_us": stages[connections]["encode"]["p95_upper_us"],
                }, separators=(",", ":")))
            fault_results = resilience.exercise(benchmark, port)
            stability_result = None
            if stability:
                suite_spec = importlib.util.spec_from_file_location("suite", Path(__file__).with_name("stability-suite.py"))
                suite = importlib.util.module_from_spec(suite_spec)
                suite_spec.loader.exec_module(suite)
                stability_result = suite.run(benchmark, port, server.pid, output / "server.log", soak_seconds, churn)
            report = {
                "schema_version": 1,
                "environment": "GitHub Linux runner / Xvfb / loopback / receiver without decoding",
                "static_desktop_connections": results,
                "changing_desktop": changing,
                "transport_fault_probes": fault_results,
                "extended_stability": stability_result,
                "pipeline_stages": {"static": stages[:connections], "changing": stages[connections]},
                "writer_summaries_unpaired": pipeline.summaries((output / "server.log").read_text(), "M4_WRITER_JSON"),
                "notes": [
                    "Consecutive connections exercise graceful stream stop and fresh connection startup.",
                    "No hardware-independent FPS or RTT gate: shared runners are noisy.",
                    "Fault probes check concurrent/recovery progress, not bounded memory, worker cleanup, or sustained congestion.",
                    "This does not measure rendering, input-to-photon latency, physical LAN, CPU, or audio.",
                ],
            }
            (output / "baseline.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
            print(json.dumps(report, indent=2))
            if stability_result is not None:
                summary = {
                    "profile": output.name,
                    "resources_before": stability_result["baseline"],
                    "resources_after": stability_result["final"],
                    "workers": stability_result["workers"],
                    "churn_connections": stability_result["churn_connections"],
                    "soak_video_frames": stability_result["soak"]["video_frames"],
                }
                print("::notice::M4 stability accepted " + json.dumps(summary, separators=(",", ":")))
        finally:
            stop_animation.set()
            if animator is not None:
                animator.join(7)
            if workload is not None:
                workload.terminate()
                try:
                    workload.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    workload.kill()
                    workload.wait(timeout=5)
                workload.stdout.close()
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait(timeout=5)
            reader.join(5)
            server.stdout.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", type=Path, default=Path("target/release/foss-rdp-server"))
    parser.add_argument("--output", type=Path, default=Path("baseline-results"))
    parser.add_argument("--duration", type=benchmark.positive_float, default=5)
    parser.add_argument("--connections", type=benchmark.positive_int, default=3)
    parser.add_argument("--stability", action="store_true", help="Linux resource/reclamation, churn and 30s soak gates")
    parser.add_argument("--soak-seconds", type=benchmark.positive_float, default=30)
    parser.add_argument("--churn", type=benchmark.positive_int, default=12)
    parser.add_argument("--verify-damage", action="store_true", help="gate static suppression, keyframe refresh and changing updates")
    args = parser.parse_args()
    if args.verify_damage and args.stability:
        parser.error("--verify-damage requires the normal static/changing workload, not --stability")
    run(args.server, args.output, args.duration, args.connections, args.stability, args.soak_seconds, args.churn, args.verify_damage)
