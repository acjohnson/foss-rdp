#!/usr/bin/env bash
# Build-only third-party mirror of Apple-licensed SDK materials, not open-source
# headers and not included in the app. Users must comply with applicable SDK terms.
set -euo pipefail
output="${1:?output directory}"
revision=0222fd5413cf4b9af096f37b4621afa2688572f7
mkdir -p "$output/sdk"
output="$(cd "$output" && pwd)"
git -C "$output/sdk" init -q
git -C "$output/sdk" remote add origin https://github.com/theos/sdks.git
git -C "$output/sdk" sparse-checkout init --cone
git -C "$output/sdk" sparse-checkout set iPhoneOS16.5.sdk
git -C "$output/sdk" fetch --depth=1 --filter=blob:none origin "$revision"
git -C "$output/sdk" checkout --detach FETCH_HEAD
actual="$(git -C "$output/sdk" rev-parse HEAD)"
test "$actual" = "$revision"
printf '%s\n' "$actual" > "$output/sdk-revision.txt"
cp "$output/sdk/LICENSE.md" "$output/sdk-license.txt"
test -s "$output/sdk/iPhoneOS16.5.sdk/usr/lib/libSystem.tbd"
test -s "$output/sdk/iPhoneOS16.5.sdk/System/Library/Frameworks/UIKit.framework/UIKit.tbd"
