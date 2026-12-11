#!/usr/bin/env bash
# Actual ARM64 release bundle, no Darling/Impeller compatibility overlays.
set -euo pipefail
output="${1:?output directory}"
output="$(cd "$output" && pwd)"
llvm_bin="${LLVM_BIN:?}"
sysroot=/usr/libexec/darling
app="$output/foss_rdp_client.app"
frameworks="$app/Contents/Frameworks"
mkdir -p "$frameworks" "$app/Contents/MacOS" "$app/Contents/Resources"
mapfile -t frameworks_found < <(find "$output/release-engine" -type d -name FlutterMacOS.framework)
test "${#frameworks_found[@]}" -eq 1
cp -a "${frameworks_found[0]}" "$frameworks/"
cp -a "$output/App.framework" "$frameworks/"
cp -a "$output/dart-build/." "$frameworks/App.framework/Versions/A/Resources/flutter_assets/"
# Only resources belong here: never ship a debug kernel or snapshot generator.
test ! -e "$frameworks/App.framework/Versions/A/Resources/flutter_assets/kernel_blob.bin"
for framework in FlutterMacOS; do
  binary="$frameworks/$framework.framework/Versions/A/$framework"
  "$llvm_bin/llvm-lipo" "$binary" -thin arm64 -output "$output/$framework.arm64"
  install -m 755 "$output/$framework.arm64" "$binary"
done
cat > "$frameworks/App.framework/Versions/A/Resources/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>App</string>
<key>CFBundleIdentifier</key><string>io.flutter.flutter.app</string>
<key>CFBundleName</key><string>App</string>
<key>CFBundlePackageType</key><string>FMWK</string>
<key>CFBundleVersion</key><string>1</string>
</dict></plist>
PLIST
ln -s A "$frameworks/App.framework/Versions/Current"
ln -s Versions/Current/App "$frameworks/App.framework/App"
ln -s Versions/Current/Resources "$frameworks/App.framework/Resources"
cp assets/icons/foss-rdp-client.icns "$app/Contents/Resources/AppIcon.icns"
python3 - "$app" <<'PY'
from pathlib import Path
import plistlib
import sys
app = Path(sys.argv[1])
plist = {
    'CFBundleExecutable': 'foss_rdp_client',
    'CFBundleIdentifier': 'io.github.acjohnson.foss_rdp_client',
    'CFBundleName': 'foss-rdp', 'CFBundleDisplayName': 'foss-rdp',
    'CFBundlePackageType': 'APPL', 'CFBundleVersion': '1',
    'CFBundleShortVersionString': '0.0.1', 'CFBundleIconFile': 'AppIcon',
    'LSMinimumSystemVersion': '13.0', 'NSHighResolutionCapable': True,
    'NSPrincipalClass': 'NSApplication',
    'NSLocalNetworkUsageDescription': 'Connect to foss-rdp servers on your local network.',
}
(app / 'Contents/Info.plist').write_bytes(plistlib.dumps(plist))
PY
"$llvm_bin/clang" -target arm64-apple-macos13 -fno-objc-arc -fobjc-exceptions \
  -Wall -Wextra -Werror -c scripts/apple/release-runner.m -o "$output/release-runner.o"
"$llvm_bin/ld64.lld" -arch arm64 -platform_version macos 13.0 13.0 \
  -syslibroot "$sysroot" -F "$frameworks" -F "$sysroot/System/Library/Frameworks" \
  -rpath @executable_path/../Frameworks -o "$app/Contents/MacOS/foss_rdp_client" \
  "$output/release-runner.o" -framework FlutterMacOS -framework AppKit -framework Foundation -lobjc -lSystem
# Link the actual Rust/OpenH264 ARM64 archive against the open Darwin sysroot.
"$llvm_bin/ld64.lld" -dylib -arch arm64 -platform_version macos 13.0 13.0 \
  -syslibroot "$sysroot" -F "$sysroot/System/Library/Frameworks" \
  -install_name @rpath/libfoss_rdp_ffi.dylib -compatibility_version 1.0 -current_version 1.0 \
  -o "$frameworks/libfoss_rdp_ffi.dylib" -force_load "$output/libfoss_rdp_ffi.a" \
  -lSystem -lc++ -liconv -lresolv -framework Security
cp LICENSE "$app/Contents/Resources/LICENSE"
