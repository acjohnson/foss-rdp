#!/usr/bin/env python3
"""Real Darwin production CLI handshake/pings/H264 decode against Linux capture."""
import os
from pathlib import Path
import queue
import re
import subprocess as S
import sys
import threading


def run(output):
    output = Path(output).resolve()
    executable = '/Volumes/SystemRoot' + str(Path('target/x86_64-apple-darwin/release/foss-rdp-client').resolve())
    S.run(['xsetroot', '-solid', '#aa4422'], check=True, timeout=5)
    with (output / 'cli-stream-server.log').open('w') as log:
        server = S.Popen(['target/release/foss-rdp-server', '--host', '127.0.0.1', '--port', '0',
                          '--capture-backend', 'x11', '--no-input', '--fps', '15'],
                         env=dict(os.environ, NO_COLOR='1'), stdout=S.PIPE, stderr=S.STDOUT, text=True)
        ready = queue.Queue()

        def reader():
            for line in server.stdout:
                log.write(line)
                log.flush()
                match = re.search(r'listening on 127\.0\.0\.1:(\d+)', line)
                if match:
                    ready.put(match[1])

        thread = threading.Thread(target=reader, daemon=True)
        thread.start()
        try:
            port = ready.get(timeout=15)
            for name, options, markers in (
                ('smoke', ['--smoke', '--pings', '3'], ['ping 1:', 'ping 2:', 'ping 3:', 'stream: 640x480', 'bye']),
                ('decode', ['--frames', '3'], ['first frame 640x480', 'decoded 3/3 frames,']),
            ):
                path = output / ('darwin-cli-' + name + '.log')
                with path.open('w') as runtime:
                    result = S.run(['darling', 'shell', executable, '--host', '127.0.0.1', '--port', port] + options,
                                   stdout=runtime, stderr=S.STDOUT, timeout=45)
                text = path.read_text(errors='replace')
                print(text, flush=True)
                assert result.returncode == 0 and all(marker in text for marker in markers), name
            print('::notice::Actual Darwin production CLI passed three network pings and three H264 frames from Linux X11 capture; no window/presentation claim.', flush=True)
        finally:
            server.terminate()
            try:
                server.wait(timeout=5)
            except S.TimeoutExpired:
                server.kill()
                server.wait(timeout=5)
            thread.join(timeout=5)
            server.stdout.close()


if __name__ == '__main__':
    run(sys.argv[1])
