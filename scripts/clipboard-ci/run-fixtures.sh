#!/usr/bin/env bash
set -euo pipefail
mode="${1:?clipboard mode required}"
fixtures="${2:?fixture directory required}"
: "${WAYLAND_DISPLAY:?isolated Wayland compositor required}"
wayland-info > "$XDG_RUNTIME_DIR/clipboard-globals.log"
if [[ "$mode" == unavailable ]]; then
    if grep -E 'interface: .(ext|zwlr)_data_control_manager_v1' "$XDG_RUNTIME_DIR/clipboard-globals.log"; then
        echo 'Compositor gained data-control; update its coverage to require native transfers.' >&2
        exit 1
    fi
    FOSS_RDP_SERVER_CLIPBOARD=1 FOSS_RDP_TEST_WAYLAND_NO_DATA_CONTROL=1 \
        "$fixtures/foss-rdp-server" production_server_disables_clipboard_without_data_control --ignored --nocapture
else
    if [[ "$mode" == ext ]]; then
        grep -E 'interface: .ext_data_control_manager_v1' "$XDG_RUNTIME_DIR/clipboard-globals.log"
    fi
    if [[ "$mode" == gnome-bridge ]]; then
        FOSS_RDP_TEST_GNOME_CLIPBOARD=1 \
            "$fixtures/foss_rdp_core" native_gnome_clipboard_round_trip --ignored --nocapture
    else
        FOSS_RDP_TEST_WAYLAND_CLIPBOARD=1 \
            "$fixtures/foss_rdp_core" native_wayland_clipboard_round_trip --ignored --nocapture
    fi
    env -u FOSS_RDP_SERVER_CLIPBOARD FOSS_RDP_TEST_WAYLAND_CLIPBOARD=1 \
        xvfb-run -a -s '-screen 0 640x480x24 -noreset' \
        "$fixtures/foss-rdp-server" production_server_syncs_native_wayland_clipboard --ignored --nocapture
fi
