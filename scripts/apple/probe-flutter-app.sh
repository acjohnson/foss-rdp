#!/usr/bin/env bash
# Experimental .app construction without xcodebuild/Apple SDK. Not release ready.
set -euo pipefail
output="${1:?output directory required}"
output="$(cd "$output" && pwd)"
llvm_bin="${LLVM_BIN:?LLVM_BIN required}"
engine="$(tr -d '\r\n' < "${FLUTTER_ROOT:?}/bin/cache/engine.stamp")"
[[ "$engine" =~ ^[0-9a-f]{40}$ ]] || exit 2
renderer="${FOSS_FLUTTER_RENDERER:-impeller}"
case "$renderer" in
  impeller) impeller_value='<true/>' ;;
  skia) impeller_value='<false/>' ;;
  *) echo 'Renderer must be explicitly impeller or skia' >&2; exit 2 ;;
esac
printf '%s\n' "$renderer" > "$output/app-renderer.txt"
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
cat > "$app/Contents/Info.plist" <<PLIST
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
<key>FLTEnableImpeller</key>$impeller_value
<key>FLTAssetsPath</key><string>flutter_assets</string>
</dict></plist>
PLIST
sysroot=/usr/libexec/darling
"$llvm_bin/clang" -target x86_64-apple-macos12 -fno-objc-arc -fobjc-exceptions -fexceptions \
  -fno-stack-protector -Wall -Wextra -Werror -c scripts/apple/flutter-app-shell.m -o "$output/app-shell.o"
"$llvm_bin/clang" -target x86_64-apple-macos12 -fno-objc-arc -fno-stack-protector \
  -Wall -Wextra -Werror -Wno-objc-protocol-method-implementation \
  -c scripts/apple/view-backing-fix.m -o "$output/view-backing-fix.o"
"$llvm_bin/ld64.lld" -arch x86_64 -platform_version macos 12.0 12.0 \
  -syslibroot "$sysroot" -F "$app/Contents/Frameworks" -F "$sysroot/System/Library/Frameworks" \
  -rpath @executable_path/../Frameworks -rpath /usr/lib/swift \
  -o "$app/Contents/MacOS/FossRdpExperiment" "$output/app-shell.o" "$output/view-backing-fix.o" \
  -framework FlutterMacOS -framework AppKit -framework Foundation -lobjc -lSystem
file "$app/Contents/MacOS/FossRdpExperiment" > "$output/app-shell-file.txt"
sha256sum "$app/Contents/MacOS/FossRdpExperiment" > "$output/app-shell.sha256"
if ! timeout --kill-after=10 90 darling shell "/Volumes/SystemRoot$app/Contents/MacOS/FossRdpExperiment" > "$output/app-runtime.log" 2>&1; then
  cat "$output/app-runtime.log"
  exit 1
fi
cat "$output/app-runtime.log"
# Fail even if the first frame callback fires for a Flutter error widget.
python3 scripts/apple/audit-flutter-app.py "$output/app-runtime.log" "$output/app-startup-result.json" --renderer "$renderer"
printf '::notice::Real foss-rdp debug Dart startup, frame-build, raster timing, and synthetic AppKit pointer/key delivery to Dart passed in Linux-built macOS shell. Visible presentation and hardware/X11 input are NOT proven.\n'
