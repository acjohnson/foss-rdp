#!/usr/bin/env bash
# Experimental .app construction without xcodebuild/Apple SDK. Not release ready.
set -euo pipefail
output="${1:?output directory required}"
output="$(cd "$output" && pwd)"
llvm_bin="${LLVM_BIN:?LLVM_BIN required}"
engine="$(tr -d '\r\n' < "${FLUTTER_ROOT:?}/bin/cache/engine.stamp")"
[[ "$engine" =~ ^[0-9a-f]{40}$ ]] || exit 2
test -s "$output/flutter_assets/kernel_blob.bin"
printf '%s\n' "$engine" > "$output/app-engine-revision.txt"
curl --fail --location --retry 2 --max-time 180 \
  "https://storage.googleapis.com/flutter_infra_release/flutter/$engine/darwin-x64/framework.zip" \
  --output "$output/debug-framework.zip"
sha256sum "$output/debug-framework.zip" > "$output/debug-framework.sha256"
mkdir -p "$output/debug-framework"
unzip -q -o "$output/debug-framework.zip" -d "$output/debug-framework"
framework="$(find "$output/debug-framework" -type d -name FlutterMacOS.framework -print -quit)"
test -n "$framework"
find "$framework" -type f | sort > "$output/debug-framework-files.txt"
app="$output/FossRdpExperiment.app"
mkdir -p "$app/Contents/"{MacOS,Frameworks,Resources}
cp -a "$framework" "$app/Contents/Frameworks/"
cp -a "$output/flutter_assets" "$app/Contents/Resources/"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>FossRdpExperiment</string>
<key>CFBundleIdentifier</key><string>org.foss-rdp.darling-experiment</string>
<key>CFBundleName</key><string>foss-rdp Darling experiment</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>FLTAssetsPath</key><string>flutter_assets</string>
</dict></plist>
PLIST
sysroot=/usr/libexec/darling
"$llvm_bin/clang" -target x86_64-apple-macos12 -fno-objc-arc -fobjc-exceptions -fexceptions \
  -fno-stack-protector -Wall -Wextra -Werror -c scripts/apple/flutter-app-shell.m -o "$output/app-shell.o"
"$llvm_bin/ld64.lld" -arch x86_64 -platform_version macos 12.0 12.0 \
  -syslibroot "$sysroot" -F "$app/Contents/Frameworks" -F "$sysroot/System/Library/Frameworks" \
  -rpath @executable_path/../Frameworks -rpath /usr/lib/swift \
  -o "$app/Contents/MacOS/FossRdpExperiment" "$output/app-shell.o" \
  -framework FlutterMacOS -framework AppKit -framework Foundation -lobjc -lSystem
file "$app/Contents/MacOS/FossRdpExperiment" > "$output/app-shell-file.txt"
sha256sum "$app/Contents/MacOS/FossRdpExperiment" > "$output/app-shell.sha256"
if ! timeout --kill-after=10 90 darling shell "/Volumes/SystemRoot$app/Contents/MacOS/FossRdpExperiment" > "$output/app-runtime.log" 2>&1; then
  cat "$output/app-runtime.log"
  exit 1
fi
cat "$output/app-runtime.log"
# Requiring Dart markers prevents an AppKit window or engine BOOL being mistaken
# for actual application execution. This gate does not assert presentation/input.
for marker in FRDP_APPKIT_INITIALIZED FRDP_FLUTTER_ENGINE_INSTANCE_CREATED \
  FRDP_NATIVE_WINDOW_CREATED_NOT_PRESENTATION_PROOF FRDP_DART_MAIN_ENTERED \
  FRDP_DART_FIRST_FRAME_BUILT_NOT_PRESENTED FRDP_DART_EVENT_LOOP_ALIVE \
  FRDP_DART_RASTER_TIMING_RECEIVED_NOT_PRESENTATION_PROOF FRDP_NATIVE_SYNTHETIC_INPUT_POSTED \
  FRDP_DART_POINTER_CENTER_DOWN FRDP_DART_KEY_X_DOWN FRDP_APP_SHELL_LOOP_COMPLETED; do
  grep -Fq "$marker" "$output/app-runtime.log"
done
printf '::notice::Real foss-rdp debug Dart startup, frame-build, raster timing, and synthetic AppKit pointer/key delivery to Dart passed in Linux-built macOS shell. Visible presentation and hardware/X11 input are NOT proven.\n'
