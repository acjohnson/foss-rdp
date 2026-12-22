#!/usr/bin/env bash
# Requires an Xcode host with a disposable iOS simulator, not Darling/Linux.
set -euo pipefail
udid=${1:?usage: ios-clipboard-runtime.sh SIMULATOR_UDID}
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
app_id=org.fossrdp.clipboardProbe
log=${CLIPBOARD_LOG:-$PWD/clipboard-ios.log}
cleanup() {
    xcrun simctl terminate "$udid" "$app_id" >/dev/null 2>&1 || true
    rm -rf -- "$work"
}
trap cleanup EXIT
xcrun simctl bootstatus "$udid" -b
bash "$root/scripts/mobile/prepare-clipboard-probe.sh" ios "$work/app"
(cd "$work/app" && flutter build ios --simulator --debug --no-codesign)
app="$work/app/build/ios/iphonesimulator/Runner.app"
app_id=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$app/Info.plist")
xcrun simctl install "$udid" "$app"
xcrun simctl launch --console "$udid" "$app_id" > "$log" 2>&1 &
for _ in $(seq 1 50); do
    if grep -F 'FOSS_MOBILE_CLIPBOARD_FAIL' "$log"; then exit 1; fi
    if grep -F 'FOSS_MOBILE_CLIPBOARD_PASS' "$log"; then exit 0; fi
    sleep 1
done
cat "$log" >&2
exit 1
