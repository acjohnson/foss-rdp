#!/usr/bin/env bash
# Run the ScreenCast/PipeWire ignored test under headless sway and xdg-desktop-portal-wlr.
set -euo pipefail

exec dbus-run-session -- bash -euo pipefail -s <<'SESSION'
set -euo pipefail

export XDG_RUNTIME_DIR="$(mktemp -d "/tmp/foss-rdp-runtime-${UID}.XXXXXX")"
chmod 700 "$XDG_RUNTIME_DIR"
export XDG_CONFIG_HOME="$XDG_RUNTIME_DIR/config"
export XDG_SESSION_TYPE=wayland
export XDG_CURRENT_DESKTOP=sway
export WLR_BACKENDS=headless
export WLR_LIBINPUT_NO_DEVICES=1
export WLR_RENDERER=pixman

mkdir -p "$XDG_CONFIG_HOME/xdg-desktop-portal" \
    "$XDG_CONFIG_HOME/xdg-desktop-portal-wlr"
cat > "$XDG_CONFIG_HOME/xdg-desktop-portal/sway-portals.conf" <<'PORTALS'
[preferred]
default=gtk
org.freedesktop.impl.portal.ScreenCast=wlr
PORTALS
cat > "$XDG_CONFIG_HOME/xdg-desktop-portal-wlr/config" <<'PORTAL_WLR'
[screencast]
chooser_type=none
max_fps=30
PORTAL_WLR

SWAY_CONFIG="$XDG_RUNTIME_DIR/sway.conf"
cat > "$SWAY_CONFIG" <<'SWAY'
output * mode 1280x720
SWAY

PIPEWIRE_PID=
WIREPLUMBER_PID=
SWAY_PID=
WEV_PID=
PORTAL_PID=
PORTAL_WLR_PID=
DAMAGE_PID=
cleanup() {
    for pid in "$DAMAGE_PID" "$PORTAL_PID" "$PORTAL_WLR_PID" "$WEV_PID" "$SWAY_PID" "$WIREPLUMBER_PID" "$PIPEWIRE_PID"; do
        if [[ -n "$pid" ]]; then
            kill "$pid" 2>/dev/null || true
        fi
    done
    for pid in "$DAMAGE_PID" "$PORTAL_PID" "$PORTAL_WLR_PID" "$WEV_PID" "$SWAY_PID" "$WIREPLUMBER_PID" "$PIPEWIRE_PID"; do
        if [[ -n "$pid" ]]; then
            wait "$pid" 2>/dev/null || true
        fi
    done
    rm -rf "$XDG_RUNTIME_DIR" 2>/dev/null || true
}
trap cleanup EXIT

pipewire >"$XDG_RUNTIME_DIR/pipewire.log" 2>&1 &
PIPEWIRE_PID=$!
pipewire_ready() {
    python3 - "$XDG_RUNTIME_DIR/pipewire-0" <<'PY'
import socket
import sys

sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
sock.settimeout(0.2)
try:
    sock.connect(sys.argv[1])
except OSError:
    sys.exit(1)
finally:
    sock.close()
PY
}
PIPEWIRE_READY=false
for _ in $(seq 1 100); do
    if pipewire_ready; then
        PIPEWIRE_READY=true
        break
    fi
    if ! kill -0 "$PIPEWIRE_PID" 2>/dev/null; then
        cat "$XDG_RUNTIME_DIR/pipewire.log"
        echo "PipeWire exited before creating its socket" >&2
        exit 1
    fi
    sleep 0.1
done
if [[ "$PIPEWIRE_READY" != true ]]; then
    cat "$XDG_RUNTIME_DIR/pipewire.log"
    echo "PipeWire did not accept a client connection" >&2
    exit 1
fi
wireplumber >"$XDG_RUNTIME_DIR/wireplumber.log" 2>&1 &
WIREPLUMBER_PID=$!
sway --config "$SWAY_CONFIG" >"$XDG_RUNTIME_DIR/sway.log" 2>&1 &
SWAY_PID=$!

WAYLAND_SOCKET=
for _ in $(seq 1 100); do
    WAYLAND_SOCKET=$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'wayland-*' -print -quit)
    if [[ -n "$WAYLAND_SOCKET" ]]; then
        break
    fi
    if ! kill -0 "$SWAY_PID" 2>/dev/null; then
        cat "$XDG_RUNTIME_DIR/sway.log"
        exit 1
    fi
    sleep 0.1
done
if [[ -z "$WAYLAND_SOCKET" ]]; then
    cat "$XDG_RUNTIME_DIR/sway.log"
    echo "sway did not create a Wayland socket" >&2
    exit 1
fi
export WAYLAND_DISPLAY="${WAYLAND_SOCKET##*/}"
dbus-update-activation-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_RUNTIME_DIR XDG_CONFIG_HOME XDG_SESSION_TYPE

# Own portal processes in this private session instead of inheriting host
# configuration/autostart state. Keep their diagnostics for older LTS backends.
"${FOSS_RDP_TEST_PORTAL_WLR:-/usr/libexec/xdg-desktop-portal-wlr}" -l DEBUG >"$XDG_RUNTIME_DIR/portal-wlr.log" 2>&1 &
PORTAL_WLR_PID=$!
gdbus wait --session --timeout 10 org.freedesktop.impl.portal.desktop.wlr
/usr/libexec/xdg-desktop-portal -v >"$XDG_RUNTIME_DIR/portal.log" 2>&1 &
PORTAL_PID=$!
gdbus wait --session --timeout 10 org.freedesktop.portal.Desktop

# Exercise the same read-only diagnostic included in Linux release archives.
# The test expects these globals on the isolated headless Sway compositor; it
# does not infer that their presence authorizes or proves working input.
DIAGNOSTIC=$(python3 scripts/diagnose-wayland.py)
printf '%s\n' "$DIAGNOSTIC"
grep -Eq '^Seats: 1 advertised;' <<<"$DIAGNOSTIC"
grep -Eq '^Outputs: 1 advertised;' <<<"$DIAGNOSTIC"
grep -Eq '^Virtual keyboard: [1-9][0-9]* advertised; max version [1-9][0-9]*$' <<<"$DIAGNOSTIC"
grep -Eq '^Virtual pointer: [1-9][0-9]* advertised; max version ([2-9]|[1-9][0-9]+)$' <<<"$DIAGNOSTIC"

TEST_LOG="$XDG_RUNTIME_DIR/wayland-test.log"
if [[ -n ${FOSS_RDP_TEST_PORTAL_WLR:-} ]]; then
    # ext-image-copy-capture can wait for compositor damage. The normal
    # lifecycle test uses an idle output; explicitly repaint for this test.
    export SWAYSOCK="$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'sway-ipc.*.sock' -print -quit)"
    (
        while true; do
            swaymsg 'output * bg #225588 solid_color' >/dev/null
            sleep 0.25
            swaymsg 'output * bg #884422 solid_color' >/dev/null
            sleep 0.25
        done
    ) >"$XDG_RUNTIME_DIR/damage.log" 2>&1 &
    DAMAGE_PID=$!
    # Test both capture modes with the private, patched backend. A successful
    # capture alone is insufficient: assert that neither run silently falls back.
    for mode in mapped pread; do
        if [[ $mode == mapped ]]; then
            unset FOSS_RDP_PIPEWIRE_MEMFD
        else
            export FOSS_RDP_PIPEWIRE_MEMFD=pread
        fi
        if ! timeout --signal=TERM --kill-after=5s 120s env \
            CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
            FOSS_RDP_RUN_WAYLAND_TESTS=1 cargo test -j3 -p foss-rdp-core \
            portal_screencast_returns_a_valid_frame -- --ignored --nocapture >"$TEST_LOG" 2>&1; then
            cat "$XDG_RUNTIME_DIR/portal-wlr.log" "$XDG_RUNTIME_DIR/sway.log" "$XDG_RUNTIME_DIR/damage.log" "$TEST_LOG"
            exit 1
        fi
        cat "$TEST_LOG"
        python3 - "$mode" "$TEST_LOG" <<'PYTHON'
import json
import sys
from pathlib import Path

mode, log = sys.argv[1:]
lines = Path(log).read_text().splitlines()
expected = "PipeWire MemFd capture path=" + ("mapped" if mode == "mapped" else "pread reason=forced_pread")
assert expected in lines, expected
summaries = [json.loads(line.split(" ", 1)[1]) for line in lines if line.startswith("PIPEWIRE_CALLBACK_JSON ")]
assert len(summaries) == 1, summaries
counts = summaries[0]
other = "pread" if mode == "mapped" else "mapped"
assert counts[f"native_{mode}_frames"] == counts[f"memfd_{mode}_frames"] > 0, counts
assert counts[f"memfd_{other}_frames"] == 0, counts
PYTHON
    done
    exit 0
fi
TEST_PHASE=native-wayland-clipboard
if ! timeout --signal=TERM --kill-after=5s 180s env \
    CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
    FOSS_RDP_TEST_WAYLAND_CLIPBOARD=1 cargo test -j3 -p foss-rdp-core \
    native_wayland_clipboard_round_trip -- --ignored --nocapture >"$TEST_LOG" 2>&1; then
    cat "$TEST_LOG"
    exit 1
fi
TEST_PHASE=normal-server-lifecycle
set +e
timeout --signal=TERM --kill-after=5s 180s env \
    CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
    cargo test -j3 -p foss-rdp-server server_stream_lifecycle_with_desktop \
    -- --ignored --nocapture >"$TEST_LOG" 2>&1
TEST_STATUS=$?
if [[ "$TEST_STATUS" -eq 0 ]]; then
    timeout --signal=TERM --kill-after=5s 90s env \
        CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
        cargo test -j3 -p foss-rdp-server server_resumption_with_desktop \
        -- --ignored --nocapture >>"$TEST_LOG" 2>&1
    TEST_STATUS=$?
fi
if [[ "$TEST_STATUS" -eq 0 ]]; then
    timeout --signal=TERM --kill-after=5s 180s env \
        CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
        FOSS_RDP_RUN_WAYLAND_TESTS=1 cargo test -j3 -p foss-rdp-core \
        portal_screencast_returns_a_valid_frame -- --ignored --nocapture \
        >>"$TEST_LOG" 2>&1
    TEST_STATUS=$?
fi
if [[ "$TEST_STATUS" -eq 0 ]]; then
    TEST_PHASE=scaled-capture-and-server-lifecycle
    # Logical output becomes 640x360 while PipeWire pixels remain 1280x720.
    # Establish geometry from the actual frame before advertising a stream.
    export SWAYSOCK="$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'sway-ipc.*.sock' -print -quit)"
    swaymsg 'output * scale 2' >>"$TEST_LOG" 2>&1
    TEST_STATUS=$?
    if [[ "$TEST_STATUS" -eq 0 ]]; then
        swaymsg -t get_outputs -r | python3 -c 'import json,sys; outputs=json.load(sys.stdin); assert len(outputs)==1 and outputs[0]["scale"]==2' >>"$TEST_LOG" 2>&1
        TEST_STATUS=$?
    fi
    if [[ "$TEST_STATUS" -eq 0 ]]; then
        timeout --signal=TERM --kill-after=5s 180s env \
            CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
            FOSS_RDP_RUN_WAYLAND_TESTS=1 FOSS_RDP_EXPECT_CAPTURE_PIXELS=1280x720 \
            cargo test -j3 -p foss-rdp-core portal_screencast_returns_a_valid_frame \
            -- --ignored --nocapture >>"$TEST_LOG" 2>&1
        TEST_STATUS=$?
    fi
    if [[ "$TEST_STATUS" -eq 0 ]]; then
        timeout --signal=TERM --kill-after=5s 180s env \
            CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
            cargo test -j3 -p foss-rdp-server server_stream_lifecycle_with_desktop \
            -- --ignored --nocapture >>"$TEST_LOG" 2>&1
        TEST_STATUS=$?
    fi
    swaymsg 'output * scale 1' >>"$TEST_LOG" 2>&1
    RESTORE_STATUS=$?
    if [[ "$TEST_STATUS" -eq 0 ]]; then TEST_STATUS=$RESTORE_STATUS; fi
fi
if [[ "$TEST_STATUS" -eq 0 ]]; then
    timeout --signal=TERM --kill-after=5s 60s env \
        CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
        FOSS_RDP_RUN_WAYLAND_INPUT_PROBE_TESTS=1 cargo test -j3 -p foss-rdp-core \
        probe_detects_headless_wlroots -- --ignored --nocapture \
        >>"$TEST_LOG" 2>&1
    TEST_STATUS=$?
fi
if [[ "$TEST_STATUS" -eq 0 ]]; then
    # wev receives real input events on a focused Wayland surface. The Rust
    # fixture creates an isolated synthetic seat keyboard for headless Sway;
    # only the test approval callback bypasses an interactive dialog.
    export SWAYSOCK="$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'sway-ipc.*.sock' -print -quit)"
    WEV_LOG="$XDG_RUNTIME_DIR/wev.log"
    stdbuf -oL -eL wev >"$WEV_LOG" 2>&1 &
    WEV_PID=$!
    WEV_READY=false
    for _ in $(seq 1 100); do
        if swaymsg -t get_tree -r 2>/dev/null | grep -Eq '"app_id"\s*:\s*"wev"'; then
            WEV_READY=true
            break
        fi
        if ! kill -0 "$WEV_PID" 2>/dev/null; then break; fi
        sleep 0.1
    done
    if [[ "$WEV_READY" != true ]]; then
        echo "wev did not become ready" >>"$TEST_LOG"
        TEST_STATUS=1
    else
        # Substitute only the dialog program inside this isolated test process;
        # production always launches the real zenity on the server's PATH.
        mkdir -p "$XDG_RUNTIME_DIR/test-bin"
        cat > "$XDG_RUNTIME_DIR/test-bin/zenity" <<'ZENITY'
#!/usr/bin/env bash
printf '%s\n' "$@" > "$FOSS_RDP_TEST_ZENITY_ARGS"
exit 0
ZENITY
        chmod +x "$XDG_RUNTIME_DIR/test-bin/zenity"
        timeout --signal=TERM --kill-after=5s 90s env \
            PATH="$XDG_RUNTIME_DIR/test-bin:$PATH" \
            FOSS_RDP_TEST_ZENITY_ARGS="$XDG_RUNTIME_DIR/zenity-args" \
            CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
            FOSS_RDP_RUN_WLROOTS_INPUT_TESTS=1 cargo test -j3 -p foss-rdp-core \
            wlroots_injects_events_in_headless_sway -- --ignored --nocapture \
            >>"$TEST_LOG" 2>&1
        TEST_STATUS=$?
    fi
    if [[ "$TEST_STATUS" -eq 0 ]]; then
        timeout --signal=TERM --kill-after=5s 90s bash scripts/test-wayland-resumption.sh >>"$TEST_LOG" 2>&1
        TEST_STATUS=$?
    fi
    if [[ "$TEST_STATUS" -eq 0 ]]; then
        if ! grep -Fxq -- '--default-cancel' "$XDG_RUNTIME_DIR/zenity-args" ||
           ! grep -Fq '127.0.0.1:1234' "$XDG_RUNTIME_DIR/zenity-args" ||
           ! grep -Fq 'not authenticated or encrypted' "$XDG_RUNTIME_DIR/zenity-args"; then
            echo 'Production approval prompt did not contain the expected safeguards' >>"$TEST_LOG"
            TEST_STATUS=1
        fi
        for expected in \
            'wl_pointer\] motion:' \
            'button: 272 \(left\), state: 1 \(pressed\)' \
            'button: 272 \(left\), state: 0 \(released\)' \
            'button: 273 \(right\), state: 1 \(pressed\)' \
            'button: 273 \(right\), state: 0 \(released\)' \
            'button: 274 \(middle\), state: 1 \(pressed\)' \
            'button: 274 \(middle\), state: 0 \(released\)' \
            'axis_source: 2 \(continuous\)' \
            'axis: 0 \(vertical\)' \
            'key: 113; state: 1 \(pressed\)' \
            'key: 113; state: 0 \(released\)' \
            'key: 111; state: 1 \(pressed\)' \
            'key: 111; state: 0 \(released\)' \
            'key: 114; state: 1 \(pressed\)' \
            'key: 114; state: 0 \(released\)' \
            'key: 116; state: 1 \(pressed\)' \
            'key: 116; state: 0 \(released\)' \
            'key: 38; state: 1 \(pressed\)' \
            'key: 38; state: 0 \(released\)' \
            'key: 50; state: 1 \(pressed\)' \
            'key: 50; state: 0 \(released\)' \
            'key: 56; state: 1 \(pressed\)' \
            'key: 56; state: 0 \(released\)'; do
            if ! grep -Eq "$expected" "$WEV_LOG"; then
                echo "Missing wev event: $expected" >>"$TEST_LOG"
                TEST_STATUS=1
            fi
        done
        # One unshifted A and one Shift+A, including release after Shift is
        # lifted: both physical key presses and both releases must arrive.
        for state in '1 \(pressed\)' '0 \(released\)'; do
            count=$(grep -Ec "key: 38; state: $state" "$WEV_LOG")
            if [[ "$count" -lt 2 ]]; then
                echo "Expected two A events for state $state; saw $count" >>"$TEST_LOG"
                TEST_STATUS=1
            fi
        done
    fi
    if [[ "$TEST_STATUS" -ne 0 ]]; then
        echo 'wev output:' >>"$TEST_LOG"
        cat "$WEV_LOG" >>"$TEST_LOG"
    fi
fi
set -e
if [[ "$TEST_STATUS" -ne 0 ]]; then
    # One annotation contains useful context before per-line errors exhaust
    # GitHub's annotation budget. This does not retry or bypass any assertion.
    CONTEXT="$(
        echo "Headless phase: $TEST_PHASE; exit status: $TEST_STATUS"
        tail -c 7000 "$TEST_LOG"
        for log in sway pipewire wireplumber portal portal-wlr; do
            echo "--- $log ---"
            tail -c 1500 "$XDG_RUNTIME_DIR/$log.log" 2>/dev/null || true
        done
    )"
    CONTEXT=${CONTEXT//'%'/'%25'}
    CONTEXT=${CONTEXT//$'\r'/'%0D'}
    CONTEXT=${CONTEXT//$'\n'/'%0A'}
    printf '::error title=Headless Wayland context::%s\n' "$CONTEXT"
    echo "::error::Headless cargo test exited with status $TEST_STATUS"
    # Keep the failing Rust assertion visible even if verbose wev output
    # pushes it out of the final log tail.
    while IFS= read -r line; do
        line=${line//'%'/'%25'}
        echo "::error title=wayland-test-failure::$line"
    done < <(grep -n -E -A 5 'panicked|FAILED|rejected command|Missing wev|Expected two' "$TEST_LOG" | head -80)
    cat "$TEST_LOG"
    TEST_LOG_TAIL=$(tail -c 3000 "$TEST_LOG" | base64 -w0)
    echo "::error title=wayland-log-tail-base64::$TEST_LOG_TAIL"
    if [[ -s "$TEST_LOG" ]]; then
        echo "::group::Wayland test output (last 80 lines)"
        tail -n 80 "$TEST_LOG"
        while IFS= read -r line; do
            line=${line//'%'/'%25'}
            line=${line//$'\r'/'%0D'}
            line=${line//$'\n'/'%0A'}
            echo "::error title=wayland-test::$line"
        done < <(tail -n 80 "$TEST_LOG")
        echo "::endgroup::"
    fi
    for log in "$XDG_RUNTIME_DIR/sway.log" "$XDG_RUNTIME_DIR/pipewire.log" \
        "$XDG_RUNTIME_DIR/wireplumber.log" "$XDG_RUNTIME_DIR/portal.log" \
        "$XDG_RUNTIME_DIR/portal-wlr.log"; do
        if [[ -s "$log" ]]; then
            echo "::group::${log##*/} (last 40 lines)"
            tail -n 40 "$log"
            while IFS= read -r line; do
                line=${line//'%'/'%25'}
                line=${line//$'\r'/'%0D'}
                line=${line//$'\n'/'%0A'}
                echo "::error title=${log##*/}::$line"
            done < <(tail -n 40 "$log")
            echo "::endgroup::"
        fi
    done
    exit 1
fi
# Surface (and require) the prompt-count acceptance from the nested fixture.
grep '^::notice::Wayland resumption:' "$TEST_LOG"
SESSION
