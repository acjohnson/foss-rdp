#!/usr/bin/env python3
"""Capture the real Linux release app under Xvfb; no simulated remote session."""
import argparse
import os
from pathlib import Path
import subprocess
import time


def capture(executable, output):
    output.mkdir(parents=True, exist_ok=True)
    environment = dict(os.environ, GDK_BACKEND="x11", LIBGL_ALWAYS_SOFTWARE="1")
    with (output / "client.log").open("w") as log:
        app = subprocess.Popen([str(executable.resolve())], env=environment,
                               stdout=log, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 30
            window = None
            while time.monotonic() < deadline:
                if app.poll() is not None:
                    raise RuntimeError("Flutter exited before screenshot capture; see client.log")
                result = subprocess.run(["xdotool", "search", "--onlyvisible", "--pid", str(app.pid)],
                                        capture_output=True, text=True, check=False)
                if result.returncode == 0 and result.stdout.strip():
                    window = result.stdout.splitlines()[0]
                    break
                time.sleep(0.25)
            if window is None:
                raise RuntimeError("Flutter window did not appear within 30 seconds")
            for name, width, height in [("connect-desktop", 1200, 820), ("connect-compact", 540, 820)]:
                subprocess.run(["xdotool", "windowsize", "--sync", window, str(width), str(height)],
                               check=True, timeout=10)
                time.sleep(3)  # allow Flutter's native resize and rasterization to settle
                subprocess.run(["import", "-window", window, str(output / f"{name}.png")],
                               check=True, timeout=15)
                if app.poll() is not None:
                    raise RuntimeError("Flutter exited while capturing")
        finally:
            app.terminate()
            try:
                app.wait(timeout=10)
            except subprocess.TimeoutExpired:
                app.kill()
                app.wait(timeout=5)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=Path("flutter/build/linux/x64/release/bundle/foss_rdp_client"))
    parser.add_argument("--output", type=Path, default=Path("screenshot-results"))
    args = parser.parse_args()
    capture(args.app, args.output)
