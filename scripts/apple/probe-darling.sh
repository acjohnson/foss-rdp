#!/usr/bin/env bash
# Compile a real x86_64 Mach-O executable against Darling's own libraries.
# No Apple SDK, downloaded Xcode, Linux ELF substitution, or fake foss-rdp dylib.
set -euo pipefail
output="${1:?usage: probe-darling.sh OUTPUT_DIRECTORY [ACTUAL_MACOS_DYLIB]}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
source_file="$(cd "$(dirname "$0")" && pwd)/darling-probe.c"
# CLI packages have used both prefixes; discover rather than assume one.
system_library="$(find /usr/libexec/darling /usr/local/libexec/darling -name libSystem.B.dylib -print -quit 2>/dev/null || true)"
if [ -z "$system_library" ]; then
  echo 'Darling libSystem.B.dylib not found' >&2
  exit 1
fi
sysroot="${system_library%/usr/lib/libSystem.B.dylib}"
file "$system_library"
timeout --kill-after=10 30 clang-18 -target x86_64-apple-macos10.15 -ffreestanding -fno-stack-protector \
  -Wall -Wextra -Werror -c "$source_file" -o "$output/darling-probe.o"
timeout --kill-after=10 30 /usr/lib/llvm-18/bin/ld64.lld -arch x86_64 -platform_version macos 10.15 10.15 \
  -syslibroot "$sysroot" -o "$output/darling-probe" "$output/darling-probe.o" "$system_library"
file "$output/darling-probe" | tee "$output/file.txt"
grep -q 'Mach-O 64-bit x86_64 executable' "$output/file.txt"
# Prefix initialization and each probe have independent, bounded timeouts.
if ! timeout --kill-after=10 60 darling shell /bin/echo DARLING_SHELL_OK > "$output/shell.log" 2>&1; then
  cat "$output/shell.log"
  echo 'Darling shell initialization failed or exceeded 60 seconds' >&2
  exit 1
fi
cat "$output/shell.log"
grep -Fx DARLING_SHELL_OK "$output/shell.log"
arguments=("/Volumes/SystemRoot$output/darling-probe")
if [ "$#" -gt 1 ]; then
  dylib="$(realpath "$2")"
  arguments+=("/Volumes/SystemRoot$dylib")
fi
if ! timeout --kill-after=10 60 darling shell "${arguments[@]}" > "$output/runtime.log" 2>&1; then
  cat "$output/runtime.log"
  echo 'Darling Mach-O execution failed or exceeded 60 seconds' >&2
  exit 1
fi
cat "$output/runtime.log"
grep -Fx DARLING_LIBC_OK "$output/runtime.log"
if [ "$#" -gt 1 ]; then
  grep -Fx FOSS_RDP_DYLIB_ABI_OK "$output/runtime.log"
fi
printf '%s\n' 'PASS: SDK-free x86_64 Mach-O libc probe under Darling; not Flutter/ARM/iOS validation.'
