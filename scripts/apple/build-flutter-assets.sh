#!/usr/bin/env bash
# Linux-hosted JIT kernel/assets for the real project, not a release/AOT build.
set -euo pipefail
output="${1:?output directory required}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
flutter --version --machine > "$output/app-flutter-version.json"
(
  cd flutter
  flutter pub get --enforce-lockfile
  flutter build bundle --debug --target-platform=darwin \
    --target=tool/apple_runtime_probe.dart --asset-dir="$output/flutter_assets"
)
test -s "$output/flutter_assets/kernel_blob.bin"
# Record only inventory/digests, not large binary build artifacts in Git.
find "$output/flutter_assets" -type f -print0 | sort -z | xargs -0 sha256sum > "$output/app-assets.sha256"
printf '::notice::Actual foss-rdp Dart JIT kernel and assets built on Linux for target darwin; no app launch claim.\n'
