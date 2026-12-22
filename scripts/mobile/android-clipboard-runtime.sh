#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
cleanup() {
    adb logcat -d -s flutter AndroidRuntime > "${CLIPBOARD_LOG:-$PWD/clipboard-android.log}" || true
    adb emu kill >/dev/null 2>&1 || true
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
image='system-images;android-35;google_apis;x86_64'
echo 'Provisioning Android 35 emulator image'
"$tools/sdkmanager" --install emulator platform-tools "$image"
printf 'no\n' | "$tools/avdmanager" create avd --force --name foss-clipboard --package "$image"
"$sdk/emulator/emulator" -avd foss-clipboard -no-window -no-audio -no-boot-anim \
    -no-snapshot -gpu swiftshader_indirect -accel on > "$work/emulator.log" 2>&1 &
emulator_pid=$!
bash "$root/scripts/mobile/prepare-clipboard-probe.sh" android "$work/app"
(cd "$work/app" && flutter build apk --debug)
timeout 120 adb wait-for-device
for _ in $(seq 1 60); do
    [[ $(adb shell getprop sys.boot_completed | tr -d '\r') != 1 ]] || break
    if ! kill -0 "$emulator_pid" 2>/dev/null; then
        tail -100 "$work/emulator.log" >&2
        exit 1
    fi
    sleep 2
done
[[ $(adb shell getprop sys.boot_completed | tr -d '\r') == 1 ]]
adb shell input keyevent 82
adb install "$work/app/build/app/outputs/flutter-apk/app-debug.apk"
adb logcat -c
adb shell am start -W -n org.fossrdp.clipboard_probe/.MainActivity
for _ in $(seq 1 50); do
    log=$(adb logcat -d -s flutter AndroidRuntime)
    if grep -F 'FOSS_MOBILE_CLIPBOARD_FAIL' <<< "$log"; then exit 1; fi
    if grep -F 'FOSS_MOBILE_CLIPBOARD_PASS' <<< "$log"; then exit 0; fi
    sleep 1
done
printf '%s\n' "$log" >&2
exit 1
