#!/usr/bin/env bash
# First iOS restoration gate: genuine production kernel + matching iOS engine.
# Intermediate evidence only; never publish this directory as an app/IPA.
set -euo pipefail
output="${1:?output directory}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
flutter --version --machine > "$output/flutter-version.json"
engine="$(tr -d '\r\n' < "${FLUTTER_ROOT:?}/bin/cache/engine.stamp")"
[[ "$engine" =~ ^[0-9a-f]{40}$ ]]
printf '%s\n' "$engine" > "$output/engine-revision.txt"
(
  cd flutter
  flutter pub get --enforce-lockfile
  build_version="$(python3 ../scripts/flutter-build-version.py)"
  flutter build bundle "$build_version" --release --target-platform=ios --target=lib/main.dart \
    --asset-dir="$output/flutter_assets"
)
mapfile -t kernels < <(find flutter/.dart_tool/flutter_build -type f -name app.dill)
test "${#kernels[@]}" -eq 1 || { echo 'Ambiguous production kernel; use a clean checkout' >&2; exit 1; }
cp "${kernels[0]}" "$output/app.dill"
test -s "$output/flutter_assets/AssetManifest.bin"
test ! -e "$output/flutter_assets/kernel_blob.bin"
curl --fail --location --retry 2 --max-time 180 \
  "https://storage.googleapis.com/flutter_infra_release/flutter/$engine/ios-release/artifacts.zip" \
  -o "$output/ios-release.zip"
sha256sum "$output/ios-release.zip" > "$output/inputs.sha256"
mkdir "$output/engine"
unzip -q "$output/ios-release.zip" -d "$output/engine"
find "$output/engine" -type f | sort > "$output/engine-files.txt"
