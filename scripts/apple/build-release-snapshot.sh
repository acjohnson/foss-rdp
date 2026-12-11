#!/usr/bin/env bash
# Run Apple's-targeting official snapshot generator under Darling. No rendering.
set -euo pipefail
output="${1:?output directory}"
output="$(cd "$output" && pwd)"
find "$output/release-engine" -type f -name "*snapshot*" | tee "$output/release-generator-candidates.txt"
mapfile -t generators < <(find "$output/release-engine" -type f -name gen_snapshot_arm64)
test "${#generators[@]}" -eq 1 || { echo "ERROR: expected one ARM64 snapshot generator, got ${#generators[@]}" >&2; exit 1; }
generator="${generators[0]}"
chmod +x "$generator"
file "$generator" | tee "$output/release-generator-file.txt"
mkdir -p "$output/App.framework/Versions/A/Resources"
guest_output="/Volumes/SystemRoot$output"
if ! timeout --kill-after=15 300 darling shell "/Volumes/SystemRoot$generator" \
  --deterministic --snapshot_kind=app-aot-macho-dylib \
  "--macho=$guest_output/App.framework/Versions/A/App" \
  "--macho-object=$guest_output/release-app.o" \
  --macho-min-os-version=13.0 --macho-sdk-version=13.0 \
  '--macho-rpath=@executable_path/../Frameworks,@loader_path/Frameworks' \
  '--macho-install-name=@rpath/App.framework/App' \
  "$guest_output/release-app.dill" > "$output/release-snapshot.log" 2>&1; then
  cat "$output/release-snapshot.log"
  exit 1
fi
cat "$output/release-snapshot.log"
file "$output/App.framework/Versions/A/App" | tee "$output/release-aot-file.txt"
grep -q 'Mach-O 64-bit arm64' "$output/release-aot-file.txt"
printf '::notice::Official macOS gen_snapshot produced an actual ARM64 release AOT Mach-O from production lib/main.dart on Linux. Not a rendering/runtime claim.\n'
