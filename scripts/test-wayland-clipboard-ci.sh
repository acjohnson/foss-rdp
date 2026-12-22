#!/usr/bin/env bash
# Called inside an isolated compositor session, never on the user's desktop.
set -euo pipefail
: "${WAYLAND_DISPLAY:?isolated Wayland compositor required}"
: "${XDG_RUNTIME_DIR:?isolated compositor runtime directory required}"
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3
export FOSS_RDP_TEST_WAYLAND_CLIPBOARD=1
printf 'Testing native clipboard on %s\n' "${XDG_CURRENT_DESKTOP:-Wayland}"
timeout --signal=TERM --kill-after=5s 180s cargo test -j3 -p foss-rdp-core \
    native_wayland_clipboard_round_trip -- --ignored --nocapture
# Deliberately separate video permissions from clipboard permissions. Xvfb
# supplies frames; WAYLAND_DISPLAY still selects the real native clipboard.
env -u FOSS_RDP_SERVER_CLIPBOARD timeout --signal=TERM --kill-after=5s 180s \
    xvfb-run -a -s '-screen 0 640x480x24 -noreset' cargo test -j3 -p foss-rdp-server \
    production_server_syncs_native_wayland_clipboard -- --ignored --nocapture
