#!/usr/bin/env bash
# Real compute implementation of a limited MPS resize API; experimental only.
set -euo pipefail
output="${1:?output directory required}"
output="$(cd "$output" && pwd)"
llvm_bin="${LLVM_BIN:?LLVM_BIN required}"
sysroot=/usr/libexec/darling
name=/System/Library/Frameworks/MetalPerformanceShaders.framework/Versions/A/MetalPerformanceShaders
original="$sysroot$name"
backend="${original%s}B" # Same-length install ID; preserve unrelated Mach-O commands.
test -f "$original"
if test -e "$backend"; then echo 'Use a fresh disposable container' >&2; exit 1; fi
sha256sum "$original" > "$output/mps-original.sha256"
"$llvm_bin/llvm-nm" --defined-only --extern-only "$original" > "$output/mps-original-exports.txt"
if grep -Fq '_OBJC_CLASS_$_MPSImageBilinearScale' "$output/mps-original-exports.txt"; then
  echo 'Upstream already has MPSImageBilinearScale; refusing to replace it' >&2
  exit 1
fi
cp --preserve=mode "$original" "$backend"
python3 scripts/apple/rename-macho-id.py "$backend" "$name" "${name%s}B"
flags=(-target x86_64-apple-macos11 -fno-objc-arc -fobjc-exceptions -fexceptions
       -fno-stack-protector -Wall -Wextra -Werror)
"$llvm_bin/clang" "${flags[@]}" -c scripts/apple/mps-bilinear.m -o "$output/mps-bilinear.o"
"$llvm_bin/ld64.lld" -dylib -arch x86_64 -platform_version macos 11.0 11.0 \
  -install_name "$name" -compatibility_version 1.0 -current_version 122.5.6 \
  -syslibroot "$sysroot" -F "$sysroot/System/Library/Frameworks" \
  -reexport_library "$backend" -framework Metal -framework Foundation -framework CoreFoundation -lobjc -lSystem \
  -o "$output/MPS.extended" "$output/mps-bilinear.o"
install -m 755 "$output/MPS.extended" "$original"
sha256sum "$original" "$backend" > "$output/mps-experiment.sha256"
"$llvm_bin/llvm-objdump" --macho --dylibs-used "$original" > "$output/mps-experiment-dependencies.txt"
"$llvm_bin/clang" "${flags[@]}" -c scripts/apple/mps-resize-probe.m -o "$output/mps-resize-probe.o"
"$llvm_bin/ld64.lld" -arch x86_64 -platform_version macos 11.0 11.0 \
  -syslibroot "$sysroot" -F "$sysroot/System/Library/Frameworks" \
  -o "$output/mps-resize-probe" "$output/mps-resize-probe.o" \
  -framework MetalPerformanceShaders -framework Metal -framework Foundation -framework CoreFoundation -lobjc -lSystem
