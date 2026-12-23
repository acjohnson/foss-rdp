#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
server_pid=
cleanup() {
    if [[ -n "$server_pid" ]]; then
        kill "$server_pid" 2>/dev/null || true
        tail -n 35 "$PWD/clipboard-android-server.log" >&2 || true
    fi
    timeout 15 adb logcat -d -s flutter AndroidRuntime > "${CLIPBOARD_LOG:-$PWD/clipboard-android.log}" || true
    timeout 10 adb emu kill >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:?Android SDK required}}
# Hosted runners do not consistently put the SDK utilities on PATH.
tools="$sdk/cmdline-tools/latest/bin"
if [[ ! -x "$tools/sdkmanager" || ! -x "$tools/avdmanager" ]]; then
    sdkmanager_path=$(find "$sdk/cmdline-tools" -type f -name sdkmanager | sort -V | tail -1)
    [[ -n "$sdkmanager_path" ]] || { echo 'Android command-line tools are missing' >&2; exit 1; }
    tools=$(dirname "$sdkmanager_path")
fi
export PATH="$sdk/platform-tools:$tools:$PATH"
stage() {
    local label=$1 limit=$2
    shift 2
    printf '::group::%s\n' "$label"
    local status=0
    timeout --kill-after=10 "$limit" "$@" </dev/null || status=$?
    printf '::endgroup::\n'
    if ((status != 0)); then
        echo "::error::Android clipboard stage '$label' exited $status (124 means timed out)"
        return "$status"
    fi
}

# Use the same SDK metadata and AVD home for install, creation, and launch.
export ANDROID_USER_HOME="$work/android-user"
export ANDROID_EMULATOR_HOME="$ANDROID_USER_HOME"
export ANDROID_AVD_HOME="$ANDROID_EMULATOR_HOME/avd"
mkdir -p "$ANDROID_AVD_HOME"

image='system-images;android-35;google_apis;x86_64'
stage 'Install Android 35 emulator image' 8m "$tools/sdkmanager" --install emulator platform-tools "$image"
# Build before starting the emulator so Gradle and boot do not compete for RAM.
stage 'Generate production clipboard probe shell' 3m \
    bash "$root/scripts/mobile/prepare-clipboard-probe.sh" android "$work/app"
if [[ -n ${FOSS_RDP_ANDROID_CLIPBOARD_JNI:-} ]]; then
    test -s "$FOSS_RDP_ANDROID_CLIPBOARD_JNI/x86_64/libfoss_rdp_ffi.so"
    mkdir -p "$work/app/android/app/src/main/jniLibs"
    cp -R "$FOSS_RDP_ANDROID_CLIPBOARD_JNI/x86_64" "$work/app/android/app/src/main/jniLibs/"
fi
stage 'Build probe APK' 12m bash -c 'cd "$1" && flutter build apk --debug' _ "$work/app"
stage 'Generate the independent paste consumer' 3m \
    bash "$root/scripts/mobile/prepare-clipboard-probe.sh" android "$work/peer" clipboard_peer
stage 'Build the independent consumer APK' 8m \
    bash -c 'cd "$1" && flutter build apk --debug' _ "$work/peer"
# Supplying a stock profile avoids avdmanager's interactive hardware prompt.
stage 'Create Android emulator profile' 3m "$tools/avdmanager" create avd --force \
    --name foss-clipboard --package "$image" --abi x86_64 --device pixel_6 \
    --path "$ANDROID_AVD_HOME/foss-clipboard.avd"
if [[ ! -f "$ANDROID_AVD_HOME/foss-clipboard.ini" ]] ||
    ! "$sdk/emulator/emulator" -list-avds | grep -Fxq foss-clipboard; then
    echo '::error::The emulator cannot find the AVD created by avdmanager'
    ls -al "$ANDROID_AVD_HOME"
    "$tools/avdmanager" list avd || true
    exit 1
fi
echo 'Start Android emulator'
"$sdk/emulator/emulator" -avd foss-clipboard -no-window -no-audio -no-boot-anim \
    -no-snapshot -gpu swiftshader_indirect -accel on > "$work/emulator.log" 2>&1 &
emulator_pid=$!
if ! stage 'Wait for emulator device' 2m adb wait-for-device; then
    tail -100 "$work/emulator.log" >&2
    exit 1
fi
for _ in $(seq 1 60); do
    [[ $(adb shell getprop sys.boot_completed | tr -d '\r') != 1 ]] || break
    if ! kill -0 "$emulator_pid" 2>/dev/null; then
        tail -100 "$work/emulator.log" >&2
        exit 1
    fi
    sleep 2
done
[[ $(adb shell getprop sys.boot_completed | tr -d '\r') == 1 ]]
# A cold headless emulator can show keyguard (or turn the display off) even
# after boot_completed. Keep the test screen on and dismiss keyguard before
# each real activity launch; the native bridge still requires window focus.
stage 'Keep the emulator screen on' 30s adb shell svc power stayon true
stage 'Install probe APK' 1m adb install "$work/app/build/app/outputs/flutter-apk/app-debug.apk"
stage 'Install independent consumer APK' 1m adb install "$work/peer/build/app/outputs/flutter-apk/app-debug.apk"

run_probe() {
    local package=$1 route=$2 log
    stage 'Wake and unlock the emulator' 30s bash -c '
        adb shell input keyevent KEYCODE_WAKEUP && adb shell wm dismiss-keyguard
    '
    timeout 15 adb logcat -c
    stage "Launch $package $route" 1m adb shell am start -W -n "$package/.MainActivity" --es route "$route"
    for _ in $(seq 1 50); do
        log=$(timeout 10 adb logcat -d -s flutter AndroidRuntime)
        if grep -F 'FOSS_MOBILE_CLIPBOARD_FAIL' <<< "$log"; then
            printf 'Probe foreground state (%s %s):\n' "$package" "$route" >&2
            timeout 10 adb shell dumpsys window | grep -E 'mCurrentFocus|mFocusedApp|mShowingLockscreen' >&2 || true
            return 1
        fi
        if grep -F 'FOSS_MOBILE_CLIPBOARD_PASS' <<< "$log"; then return 0; fi
        sleep 1
    done
    printf '%s\n' "$log" >&2
    return 1
}

writer=org.fossrdp.clipboard_probe
peer=org.fossrdp.clipboard_peer
run_probe "$writer" /writer-html
run_probe "$peer" /peer-html
# Kill only the consumer before the next read. Keep the source app available
# throughout PNG paste so Android can open its granted content-provider URI.
stage 'Restart writer for the PNG fixture' 30s adb shell am force-stop "$writer"
run_probe "$writer" /
stage 'Restart independent consumer' 30s adb shell am force-stop "$peer"
run_probe "$peer" /peer-png

if [[ -n ${FOSS_RDP_ANDROID_CLIPBOARD_FIXTURES:-} ]]; then
    export FOSS_RDP_ANDROID_CLIPBOARD_PORT_FILE="$work/live-port"
    env -u WAYLAND_DISPLAY FOSS_RDP_SERVER_CLIPBOARD=1 \
        timeout --kill-after=5s 90s xvfb-run -a -s '-screen 0 640x480x24 -noreset' \
        "$FOSS_RDP_ANDROID_CLIPBOARD_FIXTURES/foss-rdp-server" \
        production_server_syncs_android_clipboard_over_tcp --ignored --nocapture \
        > "$PWD/clipboard-android-server.log" 2>&1 &
    server_pid=$!
    for _ in $(seq 1 100); do
        [[ ! -s "$FOSS_RDP_ANDROID_CLIPBOARD_PORT_FILE" ]] || break
        kill -0 "$server_pid"
        sleep 0.1
    done
    host_port=$(cat "$FOSS_RDP_ANDROID_CLIPBOARD_PORT_FILE")
    [[ "$host_port" =~ ^[0-9]+$ ]]
    stage 'Route emulator traffic to the live server' 30s adb reverse tcp:39088 "tcp:$host_port"
    stage 'Restart the writer for the live probe' 30s adb shell am force-stop "$writer"
    run_probe "$writer" /live
    wait "$server_pid"
    server_pid=
    cat "$PWD/clipboard-android-server.log"
    stage 'Remove live-probe forwarding' 30s adb reverse --remove tcp:39088
fi
