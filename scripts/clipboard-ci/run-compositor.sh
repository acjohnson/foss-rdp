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
cleanup() {
    status=$?
    if ((status != 0)); then
        tail -n 15 "$XDG_RUNTIME_DIR/compositor.log" >&2
        grep -E "Foss RDP clipboard:|Extension foss-rdp-clipboard" "$XDG_RUNTIME_DIR/compositor.log" | tail -6 >&2 || true
    fi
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
