#!/usr/bin/env bash
set -euo pipefail
(cd flutter; flutter create --platforms=android .)
python3 scripts/apply-app-icons.py android
version=$(sed -n 's/^Pkg.Revision *= *//p' "$ANDROID_NDK_HOME/source.properties" | tr -d '\r')
test -n "$version"
sed -i -E "s/ndkVersion = (flutter\.ndkVersion|\"[^\"]*\")/ndkVersion = \"$version\"/" flutter/android/app/build.gradle.kts
grep -F "ndkVersion = \"$version\"" flutter/android/app/build.gradle.kts
cargo ndk -t arm64-v8a -t x86_64 -o flutter/android/app/src/main/jniLibs \
    build --locked --release -p foss-rdp-ffi
bash scripts/package-android-cxx-runtime.sh
(cd flutter; python3 ../scripts/build-android-apk.py --log-dir ../.local-ci/android-apk-logs)
python3 scripts/audit-android-apk.py --apk flutter/build/app/outputs/flutter-apk/app-release.apk
