#!/usr/bin/env bash
# Linux linker + Apple-licensed SDK from a pinned third-party mirror. No SDK is shipped.
set -euo pipefail
output="${1:?output directory}"
output="$(cd "$output" && pwd)"
sdk="${IOS_SDKROOT:?iPhoneOS SDK required}"
llvm="${LLVM_BIN:?LLVM tools required}"
app="$output/Payload/foss_rdp_client.app"
mkdir -p "$app/Frameworks/App.framework"
cp -a "$output/engine/Flutter.xcframework/ios-arm64/Flutter.framework" "$app/Frameworks/"
# Never ship engine debug symbols, simulator slices, SDK headers or build tools.
rm -rf "$app/Frameworks/Flutter.framework/Headers" "$app/Frameworks/Flutter.framework/Modules" "$app/Frameworks/Flutter.framework/_CodeSignature"
cp "$output/App.framework/App" "$app/Frameworks/App.framework/App"
cp -a "$output/flutter_assets" "$app/Frameworks/App.framework/"
chmod 755 "$app/Frameworks/App.framework/App" "$app/Frameworks/Flutter.framework/Flutter"
cp assets/icons/foss-rdp-client-120.png "$app/AppIcon60x60@2x.png"
cp assets/icons/foss-rdp-client-180.png "$app/AppIcon60x60@3x.png"
cp assets/icons/foss-rdp-client-152.png "$app/AppIcon76x76@2x~ipad.png"
cp assets/icons/foss-rdp-client-167.png "$app/AppIcon83.5x83.5@2x~ipad.png"
python3 - "$app" <<'PY'
from pathlib import Path
import plistlib, re, sys
app = Path(sys.argv[1])
version = re.search(r'^version:\s*(\d+\.\d+\.\d+)\+(\d+)\s*$', Path('flutter/pubspec.yaml').read_text(), re.M)
assert version
common = {'CFBundleVersion':version[2], 'CFBundleShortVersionString':version[1],
          'MinimumOSVersion':'17.0', 'CFBundleSupportedPlatforms':['iPhoneOS']}
info = dict(common, CFBundleExecutable='foss_rdp_client', CFBundleIdentifier='io.github.acjohnson.foss-rdp-client',
            CFBundleName='foss-rdp', CFBundleDisplayName='foss-rdp', CFBundlePackageType='APPL',
            LSRequiresIPhoneOS=True, UIDeviceFamily=[1,2],
            NSLocalNetworkUsageDescription='Connect to foss-rdp servers on your local network.',
            UILaunchScreen={}, CADisableMinimumFrameDurationOnPhone=True,
            UISupportedInterfaceOrientations=['UIInterfaceOrientationPortrait','UIInterfaceOrientationLandscapeLeft','UIInterfaceOrientationLandscapeRight'],
            CFBundleIcons={'CFBundlePrimaryIcon':{'CFBundleIconFiles':['AppIcon60x60']}})
info['CFBundleIcons~ipad']={'CFBundlePrimaryIcon':{'CFBundleIconFiles':['AppIcon60x60','AppIcon76x76','AppIcon83.5x83.5']}}
(app/'Info.plist').write_bytes(plistlib.dumps(info))
(app/'PkgInfo').write_bytes(b'APPL????')
framework = dict(common, CFBundleExecutable='App', CFBundleIdentifier='io.flutter.flutter.app',
                 CFBundleName='App', CFBundlePackageType='FMWK')
(app/'Frameworks/App.framework/Info.plist').write_bytes(plistlib.dumps(framework))
PY
# Compile against genuine device SDK/engine declarations, not macOS stubs.
engine="$output/engine/Flutter.xcframework/ios-arm64"
"$llvm/clang" --target=arm64-apple-ios17.0 -isysroot "$sdk" -F "$engine" \
  -fobjc-arc -fobjc-exceptions -Wall -Wextra -Werror \
  -c scripts/apple/ios-runner.m -o "$output/ios-runner.o"
python3 - "$output" <<'PY'
from pathlib import Path
import re, sys
out=Path(sys.argv[1])
exports=sorted({'_'+x for x in re.findall(r'\b(frdp_\w+)\s*\(',Path('crates/ffi/include/foss_rdp.h').read_text())})
(out/'ios-exports.txt').write_text('\n'.join(['_main']+exports)+'\n')
PY
"$llvm/ld64.lld" -arch arm64 -platform_version ios 17.0 16.5 \
  -syslibroot "$sdk" -F "$engine" -rpath @executable_path/Frameworks \
  -o "$app/foss_rdp_client" "$output/ios-runner.o" \
  -force_load "$output/libfoss_rdp_ffi.a" -exported_symbols_list "$output/ios-exports.txt" \
  -framework Flutter -framework UIKit -framework Foundation -framework Security \
  -framework CoreFoundation -framework SystemConfiguration -lobjc -lSystem -lc++ -liconv -lresolv
"$llvm/llvm-nm" --defined-only --extern-only "$app/foss_rdp_client" > "$output/ios-linked-exports.txt"
cp LICENSE "$app/LICENSE"
cat > "$app/BUILD-VALIDATION.md" <<EOF
# Linux-built iOS device app — unsigned
Source: $(git -c safe.directory="$PWD" rev-parse HEAD)
Flutter engine: $(cat "$output/engine-revision.txt")
SDK mirror: theos/sdks at $(cat "$output/sdk-revision.txt") (iPhoneOS16.5.sdk; Apple-licensed, not shipped).
ARM64 iOS 17+; production Dart release AOT; actual statically linked Rust/OpenH264 FFI.
No simulator/debug/static-library substitute. No Darling runtime or SDK files shipped.
Linux compilation/static audits only. Device launch/render/input/streaming untested.
Unsigned: no Apple development/distribution identity, provisioning profile or App Store certification.
Re-sign the app and nested frameworks with your own valid identity/provisioning using an
appropriate iOS signing/installation tool. The unsigned IPA cannot be installed directly.
App identifier: io.github.acjohnson.foss-rdp-client (change/reprovision when re-signing if needed).
EOF
