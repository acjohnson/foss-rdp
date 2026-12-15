#!/bin/sh
# This runs in an isolated, network-disabled container. Use a private Xvfb
# without xauth hostname lookup or TCP listeners.
set -eu
export DISPLAY=:92
export LIBGL_ALWAYS_SOFTWARE=1
export XDG_RUNTIME_DIR="$(mktemp -d)"
unset WAYLAND_DISPLAY
Xvfb "$DISPLAY" -screen 0 1920x1200x24 -noreset -nolisten tcp -ac >&2 &
xvfb=$!
trap 'kill "$xvfb" 2>/dev/null || true; wait "$xvfb" 2>/dev/null || true; rmdir "$XDG_RUNTIME_DIR" 2>/dev/null || true' EXIT
for attempt in $(seq 1 50); do
    if xdpyinfo >/dev/null 2>&1; then
        echo 'Local replay: Xvfb is accepting connections' >&2
        "$@"
        exit
    fi
    kill -0 "$xvfb" || exit 1
    sleep 0.1
done
echo 'Local replay: Xvfb did not become ready' >&2
exit 1
