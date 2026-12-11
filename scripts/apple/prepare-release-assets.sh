#!/usr/bin/env bash
# Production Dart entrypoint, optimized release kernel and assets; no probe code.
set -Eeuxo pipefail
trap 'echo "::error::Release assets failed at line $LINENO (exit $?)"; find "$output/dart-build" -maxdepth 3 -type f | head -60' ERR
output="${1:?output directory}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
flutter --version --machine > "$output/release-flutter-version.json"
engine="$(tr -d '\r\n' < "${FLUTTER_ROOT:?}/bin/cache/engine.stamp")"
[[ "$engine" =~ ^[0-9a-f]{40}$ ]]
printf '%s\n' "$engine" > "$output/release-engine-revision.txt"
(
  cd flutter
  flutter pub get --enforce-lockfile
  flutter build bundle --release --target-platform=darwin --target=lib/main.dart \
    --asset-dir="$output/dart-build"
  flutter assemble --output="$output/kernel-build" -dBuildMode=release \
    -dTargetPlatform=darwin -dDarwinArchs=arm64 -dTargetFile=lib/main.dart \
    kernel_snapshot_program
)
test -s "$output/dart-build/AssetManifest.bin"
find "$output/dart-build" -type f | sort > "$output/release-assets-files.txt"
mapfile -t kernels < <(find flutter/.dart_tool/flutter_build -type f -name app.dill)
test "${#kernels[@]}" -eq 1 || { echo "Use a clean Flutter build directory; kernel selection must be unambiguous" >&2; exit 1; }
kernel="${kernels[0]}"
test -s "$kernel"
cp "$kernel" "$output/release-app.dill"
for archive in framework gen_snapshot artifacts; do
  curl --fail --location --retry 2 --max-time 180 \
    "https://storage.googleapis.com/flutter_infra_release/flutter/$engine/darwin-x64-release/$archive.zip" \
    -o "$output/release-$archive.zip"
  sha256sum "$output/release-$archive.zip" >> "$output/release-inputs.sha256"
  mkdir -p "$output/release-engine"
  unzip -q -o "$output/release-$archive.zip" -d "$output/release-engine"
done
find "$output/release-engine" -type f | sort > "$output/release-engine-files.txt"
