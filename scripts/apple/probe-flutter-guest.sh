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
if ! timeout --kill-after=10 120 darling shell "/Volumes/SystemRoot$output/mps-resize-probe" > "$output/mps-resize-runtime.log" 2>&1; then
  cat "$output/mps-resize-runtime.log"
  exit 1
fi
cat "$output/mps-resize-runtime.log"
grep -Fx MPS_BILINEAR_REAL_PIXELS_48_CASES_SHARED_PRIVATE_OK_5_NEGATIVES_OK "$output/mps-resize-runtime.log"
bash scripts/apple/probe-flutter-engine.sh "$output"

# Explicit evidence in the GitHub check, also available when artifact redirects
# cannot be downloaded from a restricted development sandbox.
printf '::notice::Real MPS bilinear compute readback passed 48 shared/private texture cases and 5 rejection tests; official Flutter engine dlopen passed. No app launch/render claim.\n'

if [ "${FOSS_FLUTTER_APP_PROBE:-0}" = 1 ]; then
  bash scripts/apple/probe-flutter-app.sh "$output"
fi
