#!/usr/bin/env bash
# Run one server on a private session bus, using the existing Wayland/PipeWire
# session and a separately built portal. Do not replace desktop services.
set -euo pipefail
if [[ $# -lt 2 ]]; then
    echo "Usage: $0 PATCHED_PORTAL SERVER [SERVER_ARGUMENTS...]" >&2
    exit 2
fi
portal=$(realpath -- "$1")
shift
[[ -x $portal ]] || { echo "Not executable: $portal" >&2; exit 2; }
: "${WAYLAND_DISPLAY:?Run inside the captured Wayland session}"
: "${XDG_RUNTIME_DIR:?Run as the desktop user}"
exec dbus-run-session -- bash -euo pipefail -c '
    frontend=${FOSS_RDP_TEST_PORTAL_FRONTEND:-/usr/libexec/xdg-desktop-portal}
    config=$(mktemp -d)
    backend_pid= frontend_pid=
    cleanup() {
        for pid in "$frontend_pid" "$backend_pid"; do
            if [[ -n $pid ]]; then kill "$pid" 2>/dev/null || true; fi
        done
        wait || true
        rm -rf -- "$config"
    }
    trap cleanup EXIT
    export XDG_CONFIG_HOME=$config
    mkdir -p "$config/xdg-desktop-portal"
    printf "[preferred]\ndefault=gtk\norg.freedesktop.impl.portal.ScreenCast=wlr\n" \
        > "$config/xdg-desktop-portal/portals.conf"
    export XDG_CURRENT_DESKTOP=foss-rdp-portal-test
    "$1" &
    backend_pid=$!
    shift
    gdbus wait --session --timeout 10 org.freedesktop.impl.portal.desktop.wlr
    "$frontend" &
    frontend_pid=$!
    gdbus wait --session --timeout 10 org.freedesktop.portal.Desktop
    "$@"
' portal-test "$portal" "$@"
