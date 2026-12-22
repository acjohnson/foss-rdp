#!/usr/bin/env bash
# Isolated labwc virtual-input check; no interaction with the user's desktop.
set -euo pipefail
exec dbus-run-session -- bash -euo pipefail -s <<'SESSION'
export XDG_RUNTIME_DIR="$(mktemp -d "/tmp/foss-rdp-labwc-${UID}.XXXXXX")"
chmod 700 "$XDG_RUNTIME_DIR"
export XDG_CONFIG_HOME="$XDG_RUNTIME_DIR/config"
export XDG_CURRENT_DESKTOP=labwc
export WLR_BACKENDS=headless
export WLR_HEADLESS_OUTPUTS=1
export WLR_LIBINPUT_NO_DEVICES=1
export WLR_RENDERER=pixman
mkdir -p "$XDG_CONFIG_HOME/labwc" "$XDG_RUNTIME_DIR/test-bin"
LABWC_PID=
WEV_PID=
cleanup() {
    local status=$?
    if [[ "$status" -ne 0 ]]; then
        for log in "$XDG_RUNTIME_DIR/test.log" "$XDG_RUNTIME_DIR/wev.log" "$XDG_RUNTIME_DIR/labwc.log"; do
            if [[ -s "$log" ]]; then
                while IFS= read -r line; do
                    line=${line//'%'/'%25'}
                    line=${line//$'\r'/'%0D'}
                    echo "::error title=labwc-${log##*/}::$line"
                done < <(tail -n 30 "$log")
            fi
        done
    fi
    for pid in "$WEV_PID" "$LABWC_PID"; do
        if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; fi
    done
    for pid in "$WEV_PID" "$LABWC_PID"; do
        if [[ -n "$pid" ]]; then wait "$pid" 2>/dev/null || true; fi
    done
    rm -rf "$XDG_RUNTIME_DIR"
}
trap cleanup EXIT
labwc -C "$XDG_CONFIG_HOME/labwc" >"$XDG_RUNTIME_DIR/labwc.log" 2>&1 &
LABWC_PID=$!
SOCKET=
for _ in $(seq 1 100); do
    SOCKET=$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'wayland-*' -print -quit)
    if [[ -n "$SOCKET" ]]; then break; fi
    if ! kill -0 "$LABWC_PID" 2>/dev/null; then break; fi
    sleep 0.1
done
if [[ -z "$SOCKET" ]]; then
    cat "$XDG_RUNTIME_DIR/labwc.log"
    echo 'labwc did not create a Wayland socket' >&2
    exit 1
fi
export WAYLAND_DISPLAY="${SOCKET##*/}"
stdbuf -oL -eL wev >"$XDG_RUNTIME_DIR/wev.log" 2>&1 &
WEV_PID=$!
READY=false
for _ in $(seq 1 100); do
    if grep -q 'xdg_surface.*configure' "$XDG_RUNTIME_DIR/wev.log"; then READY=true; break; fi
    if ! kill -0 "$WEV_PID" 2>/dev/null; then break; fi
    sleep 0.1
done
if [[ "$READY" != true ]]; then
    cat "$XDG_RUNTIME_DIR/labwc.log" "$XDG_RUNTIME_DIR/wev.log"
    echo 'wev did not become ready' >&2
    exit 1
fi
# Only the isolated test process sees this substitute, never production.
cat > "$XDG_RUNTIME_DIR/test-bin/zenity" <<'ZENITY'
#!/usr/bin/env bash
exit 0
ZENITY
chmod +x "$XDG_RUNTIME_DIR/test-bin/zenity"
set +e
timeout --signal=TERM --kill-after=5s 90s env \
    PATH="$XDG_RUNTIME_DIR/test-bin:$PATH" \
    FOSS_RDP_RUN_WLROOTS_INPUT_TESTS=1 FOSS_RDP_TEST_LABWC=1 \
    CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=3 \
    cargo test -j3 -p foss-rdp-core wlroots_injects_events_in_headless_sway \
    -- --ignored --nocapture >"$XDG_RUNTIME_DIR/test.log" 2>&1
status=$?
set -e
if [[ "$status" -eq 0 ]]; then
    for expected in \
        'button: 272 \(left\), state: 1 \(pressed\)' \
        'button: 274 \(middle\), state: 1 \(pressed\)' \
        'button: 273 \(right\), state: 1 \(pressed\)' \
        'button: 273 \(right\), state: 0 \(released\)' \
        'axis_source: 2 \(continuous\)' \
        'axis: 0 \(vertical\)' \
        'key: 113; state: 1 \(pressed\)' \
        'key: 111; state: 1 \(pressed\)' \
        'key: 114; state: 1 \(pressed\)' \
        'key: 116; state: 1 \(pressed\)' \
        'key: 50; state: 1 \(pressed\)'; do
        if ! grep -Eq "$expected" "$XDG_RUNTIME_DIR/wev.log"; then
            echo "Missing labwc wev event: $expected" >>"$XDG_RUNTIME_DIR/test.log"
            status=1
        fi
    done
fi
if [[ "$status" -ne 0 ]]; then
    cat "$XDG_RUNTIME_DIR/test.log" "$XDG_RUNTIME_DIR/wev.log" "$XDG_RUNTIME_DIR/labwc.log"
    # Surface the failure in annotations even when verbose compositor output
    # would otherwise push it out of the log tail.
    while IFS= read -r line; do
        line=${line//'%'/'%25'}
        echo "::error title=labwc-input-test::$line"
    done < <(grep -E -A 5 'panicked|FAILED|Missing labwc' "$XDG_RUNTIME_DIR/test.log" | head -60)
    exit "$status"
fi
scripts/test-wayland-clipboard-ci.sh >>"$XDG_RUNTIME_DIR/test.log" 2>&1
echo 'labwc headless input events passed'
SESSION
