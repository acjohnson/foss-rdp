#!/usr/bin/env bash
# Minimal Flutter app embedding the same native host code as the viewer.
set -euo pipefail
platform=${1:?usage: prepare-clipboard-probe.sh android|ios DIR}
output=${2:?output directory is required}
project=${3:-clipboard_probe}
root=$(cd "$(dirname "$0")/../.." && pwd)
case "$platform" in
    android) language=(--android-language kotlin) ;;
    ios) language=(--ios-language objc) ;;
    *) exit 2 ;;
esac
flutter create --platforms="$platform" "${language[@]}" --org org.fossrdp \
    --project-name "$project" "$output"
# The checked-in probe lives in tool/; the generated app uses it as lib/main.dart.
sed "s|import 'package:foss_rdp_client/native_client.dart';|import 'native_client.dart';|" \
    "$root/flutter/tool/mobile_clipboard_probe.dart" > "$output/lib/main.dart"
cp "$root"/flutter/lib/{native_client,native_library,client_metrics}.dart "$output/lib/"
(cd "$output" && flutter pub add 'ffi:^2.1.0')
if [[ "$platform" == android ]]; then
    # Flutter's plugin adds its own Maven repository for engine artifacts.
    # Don't query Google Maven or Central for io.flutter: a 429 from a repo
    # that doesn't host those artifacts can abort resolution before fallback.
    gradle="$output/android/build.gradle.kts"
    for repository in google mavenCentral; do
        grep -Eq "^[[:space:]]*$repository\\(\\)[[:space:]]*$" "$gradle"
        sed -i -E "s/^([[:space:]]*)$repository\\(\\)[[:space:]]*$/\\1$repository { content { excludeGroup(\"io.flutter\") } }/" "$gradle"
    done
    mkdir -p "$output/tool/android"
    cp "$root/flutter/tool/install_android_clipboard.py" "$output/tool/"
    cp "$root/flutter/tool/android/MainActivity.kt.in" "$output/tool/android/"
    python3 "$output/tool/install_android_clipboard.py"
else
    # Use the production UIApplication delegate. The generated shell already
    # supplies main(), so omit that function, and retain its AppDelegate name.
    awk '/^int main\(/ {exit} {print}' "$root/scripts/apple/ios-runner.m" |
        sed 's/FOSSAppDelegate/AppDelegate/g' > "$output/ios/Runner/AppDelegate.m"
    cp "$root/scripts/apple/clipboard-packet.h" "$output/ios/Runner/"
    # This application delegate owns the window directly, as in production.
    /usr/libexec/PlistBuddy -c 'Delete :UIApplicationSceneManifest' \
        "$output/ios/Runner/Info.plist" 2>/dev/null || true
fi
