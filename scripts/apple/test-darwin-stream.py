#!/usr/bin/env python3
"""Under Xvfb: real Linux capture/encode/server -> Darling Darwin FFI decode."""
import argparse
import os
from pathlib import Path
import queue
import re
import signal
import subprocess
import threading


def run(output, native=False):
    output = output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    subprocess.run(['xsetroot', '-solid', '#ff0000'], check=True, timeout=10)
    environment = dict(os.environ, NO_COLOR='1', CARGO_TERM_COLOR='never')
    with (output / 'stream-server.log').open('w') as log:
        server = subprocess.Popen([
            'target/release/foss-rdp-server', '--host', '127.0.0.1', '--port', '0',
            '--capture-backend', 'x11', '--no-input', '--fps', '15',
        ], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=environment)
        ready = queue.Queue()
        def reader():
            for line in server.stdout:
                log.write(line)
                log.flush()
                match = re.search(r'listening on 127\.0\.0\.1:(\d+)', line)
                if match:
                    ready.put(match.group(1))
        thread = threading.Thread(target=reader, daemon=True)
        thread.start()
        try:
            port = ready.get(timeout=15)
            if native:
                command = [str(Path('experiment-results/stream-probe-native').resolve()), str(Path('target/release/libfoss_rdp_ffi.so').resolve()), '127.0.0.1', port]
            else:
                command = ['darling', 'shell', '/Volumes/SystemRoot' + str(output / 'stream-probe'),
                           '/Volumes/SystemRoot' + str(Path('target/x86_64-apple-darwin/release/libfoss_rdp_ffi.dylib').resolve()),
                           '127.0.0.1', port]
            # Use a regular log file: detached Darling children must not hold a
            # parent log pipe open forever. Kill the process group on timeout.
            with (output / 'stream-runtime.log').open('w') as runtime_log:
                process = subprocess.Popen(command, stdout=runtime_log, stderr=subprocess.STDOUT, start_new_session=True)
                try:
                    code = process.wait(timeout=150)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=10)
                    raise
            text = (output / 'stream-runtime.log').read_text(errors='replace')
            print(text, end='')
            if code or 'DARWIN_NETWORK_DECODE_RECONNECT_OK' not in text:
                raise RuntimeError(f'Darwin stream probe failed (exit {code})')
        finally:
            server.terminate()
            try:
                server.wait(timeout=10)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait(timeout=5)
            thread.join(5)
            server.stdout.close()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=Path('experiment-results'))
    parser.add_argument('--native', action='store_true', help='Linux control run, NOT Darwin validation')
    args = parser.parse_args()
    run(args.output, args.native)
