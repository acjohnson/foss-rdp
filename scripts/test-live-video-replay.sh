#!/usr/bin/env bash
# Run inside Xvfb against the release binaries already built by CI.
set -euo pipefail
out=${1:?output directory required}
mkdir -p "$out"
server=target/release/foss-rdp-server
viewer=target/release/foss-rdp-client
"$server" --host 127.0.0.1 --port 0 --capture-backend x11 --no-input --no-audio > "$out/server.log" 2>&1 &
server_pid=$!
paint_pid=''
trap 'if [[ -n "$paint_pid" ]]; then kill "$paint_pid" 2>/dev/null || true; fi; kill "$server_pid" 2>/dev/null || true; wait || true' EXIT
port=''
for ((i=0; i<100; i++)); do
    port=$(sed -n 's/.*listening on 127\.0\.0\.1:\([0-9]*\).*/\1/p' "$out/server.log" | head -n 1)
    [[ -z "$port" ]] || break
    kill -0 "$server_pid"
    sleep .1
done
[[ -n "$port" ]]
(
    while true; do
        for color in '#113366' '#553311' '#227744'; do
            xsetroot -solid "$color"
            sleep .25
        done
    done
) &
paint_pid=$!
FOSS_RDP_RUST_RENDERER=gl-yuv "$viewer" "127.0.0.1:$port" --record "$out/desktop.frdp"
kill "$paint_pid" 2>/dev/null || true
paint_pid=''
FOSS_RDP_RUST_RENDERER=gl-yuv "$viewer" --replay "$out/desktop.frdp" --replay-decode-only
FOSS_RDP_RUST_RENDERER=gl-yuv "$viewer" --replay "$out/desktop.frdp" --replay-arrivals
python3 - "$out/desktop.arrivals.json" <<'PY'
import json,sys
with open(sys.argv[1]) as f:
    offsets = json.load(f)
assert offsets[0] == 0 and len(offsets) > 20 and offsets[-1] > 20_000_000, offsets
PY
