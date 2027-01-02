#!/usr/bin/env bash
set -euo pipefail
export XDG_RUNTIME_DIR="$(mktemp -d /tmp/foss-clipboard.XXXXXX)"
export XDG_CONFIG_HOME="$XDG_RUNTIME_DIR/config"
export XDG_SESSION_TYPE=wayland
export LIBGL_ALWAYS_SOFTWARE=1
export QT_QPA_PLATFORM=offscreen
case "${1:?compositor required}" in
    kde)
        export XDG_CURRENT_DESKTOP=KDE
        command=(kwin_wayland --virtual --width 640 --height 480 --no-lockscreen --socket wayland-clipboard)
        mode=ext
        ;;
    gnome)
        export XDG_CURRENT_DESKTOP=GNOME
        command=(mutter --headless --wayland --virtual-monitor 640x480)
        mode=unavailable
        ;;
    gnome-portal)
        export XDG_CURRENT_DESKTOP=GNOME
        export XDG_DATA_HOME="$XDG_RUNTIME_DIR/data"
        export GTK_A11Y=atspi
        export LC_ALL=C.UTF-8
        dbus-update-activation-environment XDG_CONFIG_HOME XDG_DATA_HOME XDG_RUNTIME_DIR XDG_CURRENT_DESKTOP XDG_SESSION_TYPE GTK_A11Y LC_ALL
        # The ordinary Shell session opens Overview at startup. Without a
        # physical seat it can keep keyboard focus away from the GTK reader.
        # Use a test-only session mode; leave the portal and consent UI intact.
        export XDG_DATA_DIRS="$XDG_RUNTIME_DIR/session-mode:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
        export GNOME_SHELL_SESSION_MODE=foss-rdp-clipboard-ci
        modes="$XDG_RUNTIME_DIR/session-mode/gnome-shell/modes"
        mkdir -p "$modes"
        cat > "$modes/$GNOME_SHELL_SESSION_MODE.json" <<'JSON'
{"parentMode":"user","hasOverview":false,"showWelcomeDialog":false,"panel":{"left":[],"center":[],"right":["screenSharing","quickSettings"]}}
JSON
        gnome-shell --list-modes | grep -Fxq "$GNOME_SHELL_SESSION_MODE"
        command=(gnome-shell --headless --wayland --virtual-monitor 1280x800)
        mode=gnome-portal
        ;;
    gnome-viewers)
        export XDG_CURRENT_DESKTOP=GNOME
        export XDG_DATA_HOME="$XDG_RUNTIME_DIR/data"
        dbus-update-activation-environment XDG_RUNTIME_DIR XDG_CURRENT_DESKTOP XDG_SESSION_TYPE
        command=(env WAYLAND_DEBUG=server gnome-shell --headless --wayland --virtual-monitor 1280x800
            --automation-script "$PWD/scripts/clipboard-ci/gnome-viewer-focus.js")
        mode=gnome-viewers
        ;;
    gnome-bridge)
        export XDG_CURRENT_DESKTOP=GNOME
        export XDG_DATA_HOME="$XDG_RUNTIME_DIR/data"
        extensions="$XDG_DATA_HOME/gnome-shell/extensions"
        mkdir -p "$extensions"
        cp -R tools/gnome-clipboard/foss-rdp-clipboard@foss-rdp "$extensions/"
        bash tools/gnome-clipboard/build-rich-source.sh "$extensions/foss-rdp-clipboard@foss-rdp"
        dbus-update-activation-environment XDG_CONFIG_HOME XDG_DATA_HOME XDG_RUNTIME_DIR
        gsettings set org.gnome.shell disable-user-extensions false
        gsettings set org.gnome.shell enabled-extensions "['foss-rdp-clipboard@foss-rdp']"
        test "$(gsettings get org.gnome.shell enabled-extensions)" = "['foss-rdp-clipboard@foss-rdp']"
        command=(gnome-shell --headless --wayland --virtual-monitor 640x480)
        mode=gnome-bridge
        ;;
    *) exit 2 ;;
esac
"${command[@]}" > "$XDG_RUNTIME_DIR/compositor.log" 2>&1 &
pid=$!
portal_job=
pipewire_job=
cleanup() {
    status=$?
    if ((status != 0)); then
        for log in pipewire; do
            if [[ -f "$XDG_RUNTIME_DIR/$log.log" ]]; then
                tail -n 20 "$XDG_RUNTIME_DIR/$log.log" >&2
            fi
        done
        if [[ "$mode" == gnome-viewers ]]; then
            protocol=$(grep -E '(wl_data_(source|offer).*image/png|wl_data_device.*set_selection|wl_keyboard.*enter)' \
                "$XDG_RUNTIME_DIR/compositor.log" | tail -55 || true)
            protocol=${protocol//'%'/'%25'}
            protocol=${protocol//$'\r'/'%0D'}
            protocol=${protocol//$'\n'/'%0A'}
            printf '::error title=GNOME viewer selection trace::%s\n' "$protocol"
        fi
        tail -n 15 "$XDG_RUNTIME_DIR/compositor.log" >&2
        grep -E "Foss RDP clipboard:|Extension foss-rdp-clipboard" "$XDG_RUNTIME_DIR/compositor.log" | tail -6 >&2 || true
        if [[ -f "$XDG_RUNTIME_DIR/authorization.log" ]]; then
            tail -n 25 "$XDG_RUNTIME_DIR/authorization.log" >&2
        fi
    fi
    if [[ -n "$portal_job" ]]; then kill "$portal_job" 2>/dev/null || true; fi
    if [[ -n "$pipewire_job" ]]; then kill "$pipewire_job" 2>/dev/null || true; fi
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    rm -rf "$XDG_RUNTIME_DIR"
}
trap cleanup EXIT
socket=
for _ in $(seq 1 100); do
    socket=$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'wayland-*' -print -quit)
    [[ -z "$socket" ]] || break
    kill -0 "$pid"
    sleep 0.1
done
[[ -n "$socket" ]]
export WAYLAND_DISPLAY="${socket##*/}"
if [[ "$mode" == gnome-portal ]]; then
    dbus-update-activation-environment WAYLAND_DISPLAY
    pipewire > "$XDG_RUNTIME_DIR/pipewire.log" 2>&1 &
    pipewire_job=$!
    for _ in $(seq 1 100); do
        [[ ! -S "$XDG_RUNTIME_DIR/pipewire-0" ]] || break
        kill -0 "$pipewire_job"
        sleep 0.1
    done
    [[ -S "$XDG_RUNTIME_DIR/pipewire-0" ]]
    export FOSS_RDP_GNOME_CLIPBOARD_READER="$PWD/scripts/clipboard-ci/read-gnome-portal-selection.py"
    bash scripts/clipboard-ci/test-gnome-portal-authorization.sh /fixtures/foss_rdp_core \
        > "$XDG_RUNTIME_DIR/authorization.log" 2>&1 &
    portal_job=$!
    timeout --kill-after=5s 65s /usr/bin/python3 scripts/clipboard-ci/accept-gnome-portal-consent.py
    wait "$portal_job"
    cat "$XDG_RUNTIME_DIR/authorization.log"
    rm -f "$XDG_RUNTIME_DIR"/foss-rdp-clipboard-{reader-handle,reverse-verified,out.png}
    timeout --kill-after=5s 65s xvfb-run -a -s '-screen 0 640x480x24 -noreset' \
        /fixtures/foss-rdp-server production_server_syncs_gnome_portal_clipboard_over_tcp \
        --ignored --nocapture >> "$XDG_RUNTIME_DIR/authorization.log" 2>&1 &
    portal_job=$!
    # The first phase recorded this session's consent, so the portal usually
    # opens no second dialog; the production-server test alone decides whether
    # the grant still holds.
    timeout --kill-after=5s 65s /usr/bin/python3 scripts/clipboard-ci/accept-gnome-portal-consent.py --if-present
    wait "$portal_job"
    cat "$XDG_RUNTIME_DIR/authorization.log"
    exit 0
fi
if [[ "$mode" == gnome-viewers ]]; then
    dbus-update-activation-environment WAYLAND_DISPLAY
    bundle=/fixtures/clipboard-viewers/flutter
    flutter_viewer=$(find "$bundle" -maxdepth 1 -type f -executable -print -quit)
    test -n "$flutter_viewer"
    viewer_failed=0
    for viewer in cli flutter; do
        executable=/fixtures/clipboard-viewers/foss-rdp-client
        if [[ "$viewer" == flutter ]]; then executable=$flutter_viewer; fi
        timeout --kill-after=5s 100s xvfb-run -a -s '-screen 0 640x480x24 -noreset' \
            /usr/bin/python3 scripts/clipboard-ci/test-gnome-viewers.py "$viewer" "$executable" || viewer_failed=1
    done
    exit "$viewer_failed"
fi
if [[ "$mode" == gnome-bridge ]]; then
    bridge="$XDG_RUNTIME_DIR/foss-rdp-clipboard-${WAYLAND_DISPLAY}.sock"
    for _ in $(seq 1 100); do
        [[ ! -S "$bridge" ]] || break
        kill -0 "$pid"
        sleep 0.1
    done
    if [[ ! -S "$bridge" ]]; then
        echo 'GNOME Shell extension did not start its clipboard bridge' >&2
        gnome-extensions info foss-rdp-clipboard@foss-rdp >&2 || true
        grep -Ei 'clipboard|extension|wayland display' "$XDG_RUNTIME_DIR/compositor.log" | tail -12 >&2 || true
        exit 1
    fi
fi
timeout -k 5s 75s bash scripts/clipboard-ci/run-fixtures.sh "$mode" /fixtures
