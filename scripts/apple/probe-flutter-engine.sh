#!/usr/bin/env bash
# Fetch the official release framework matching the installed Flutter SDK.
# No xcodebuild spoofing: this separately measures the runtime loader boundary.
set -euo pipefail
output="${1:?output directory required}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
llvm_bin="${LLVM_BIN:-/usr/lib/llvm-18/bin}"
flutter --version --machine > "$output/flutter-version.json"
engine="$(tr -d '\r\n' < "${FLUTTER_ROOT:?Flutter SDK required}/bin/cache/engine.stamp")"
[[ "$engine" =~ ^[0-9a-f]{40}$ ]] || { echo 'invalid engine revision' >&2; exit 2; }
printf '%s\n' "$engine" > "$output/engine-revision.txt"
curl --fail --location --retry 2 --max-time 180 \
  "https://storage.googleapis.com/flutter_infra_release/flutter/$engine/darwin-x64-release/framework.zip" \
  --output "$output/framework.zip"
sha256sum "$output/framework.zip" > "$output/framework.sha256"
mkdir -p "$output/framework"
unzip -q -o "$output/framework.zip" -d "$output/framework"
framework="$(find "$output/framework" -type f -name FlutterMacOS -print -quit)"
test -n "$framework"
file "$framework" | tee "$output/framework-file.txt"
"$llvm_bin/llvm-objdump" --macho --dylibs-used "$framework" > "$output/framework-dependencies.txt"
cat "$output/framework-dependencies.txt"
system_library="$(find /usr/libexec/darling /usr/local/libexec/darling -name libSystem.B.dylib -print -quit 2>/dev/null || true)"
test -n "$system_library"
sysroot="${system_library%/usr/lib/libSystem.B.dylib}"
"$llvm_bin/clang" -target x86_64-apple-macos10.15 -ffreestanding -fno-stack-protector \
  -Wall -Wextra -Werror -c scripts/apple/load-flutter-engine.c -o "$output/load-engine.o"
"$llvm_bin/ld64.lld" -arch x86_64 -platform_version macos 10.15 10.15 \
  -rpath /usr/lib/swift -syslibroot "$sysroot" -o "$output/load-engine" "$output/load-engine.o" "$system_library"
if ! timeout --kill-after=10 90 darling shell "/Volumes/SystemRoot$output/load-engine" "/Volumes/SystemRoot$framework" > "$output/engine-load.log" 2>&1; then
  cat "$output/engine-load.log"
  echo 'Flutter macOS engine did not load under pinned Darling; see dependency/loader evidence.' >&2
  exit 1
fi
cat "$output/engine-load.log"
grep -Fx FLUTTER_MACOS_ENGINE_LOAD_OK_NOT_RENDERED "$output/engine-load.log"
