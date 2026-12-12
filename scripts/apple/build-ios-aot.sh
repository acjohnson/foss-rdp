#!/usr/bin/env bash
# Run the official iOS-targeting generator, not the macOS-targeting generator.
set -euo pipefail
output="${1:?output directory}"
output="$(cd "$output" && pwd)"
mapfile -t generators < <(find "$output/engine" -type f -name gen_snapshot_arm64)
test "${#generators[@]}" -eq 1 || { echo "Expected one iOS ARM64 generator, got ${#generators[@]}" >&2; exit 1; }
generator="${generators[0]}"
chmod +x "$generator"
file "$generator" | tee "$output/generator-file.txt"
guest="/Volumes/SystemRoot$output"
mkdir "$output/App.framework"
if ! timeout --kill-after=15 300 darling shell "/Volumes/SystemRoot$generator" \
  --deterministic --snapshot_kind=app-aot-macho-dylib \
  "--macho=$guest/App.framework/App" "--macho-object=$guest/app.o" \
  --macho-min-os-version=17.0 --macho-sdk-version=17.0 \
  '--macho-rpath=@executable_path/Frameworks,@loader_path/Frameworks' \
  '--macho-install-name=@rpath/App.framework/App' \
  "$guest/app.dill" > "$output/snapshot.log" 2>&1; then
  cat "$output/snapshot.log"
  exit 1
fi
cat "$output/snapshot.log"
file "$output/App.framework/App"
