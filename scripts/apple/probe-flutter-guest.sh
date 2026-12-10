#!/usr/bin/env bash
# Run both probes in one Xvfb/DBus session so the guest retains a valid display.
set -euo pipefail
output="${1:?output directory required}"
if ! timeout --kill-after=10 90 darling shell "/Volumes/SystemRoot$output/metal-key-probe" \
  /System/Library/Frameworks/Metal.framework/Versions/A/Metal > "$output/metal-key-runtime.log" 2>&1; then
  cat "$output/metal-key-runtime.log"
  exit 1
fi
cat "$output/metal-key-runtime.log"
grep -Fx METAL_DIAGNOSTIC_KEY_NSSTRING_OK_BACKEND_REEXPORTED "$output/metal-key-runtime.log"
bash scripts/apple/probe-flutter-engine.sh "$output"
