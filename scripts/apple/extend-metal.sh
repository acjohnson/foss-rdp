#!/usr/bin/env bash
# Narrow API addition, isolated to the disposable experimental Darling root.
# Keep the entire genuine backend via a Mach-O re-export; do not fake GPU calls.
set -euo pipefail
output="${1:?output directory required}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
llvm_bin="${LLVM_BIN:?LLVM_BIN required}"
sysroot=/usr/libexec/darling
install_name=/System/Library/Frameworks/Metal.framework/Versions/A/Metal
metal="$sysroot$install_name"
backend="$(dirname "$metal")/MtlBk"
if [ -e "$backend" ]; then echo 'Metal experiment already installed; use a fresh container' >&2; exit 1; fi
test -f "$metal"
sha256sum "$metal" > "$output/metal-original.sha256"
"$llvm_bin/llvm-nm" --defined-only --extern-only "$metal" > "$output/metal-original-exports.txt"
if grep -Eq '[[:space:]]_MTLCommandBufferEncoderInfoErrorKey$' "$output/metal-original-exports.txt"; then
  echo 'Upstream already provides the key; refusing to replace its definition' >&2
  exit 1
fi
cp --preserve=mode "$metal" "$backend"
python3 scripts/apple/rename-macho-id.py "$backend" "$install_name" "${install_name%/Metal}/MtlBk"
"$llvm_bin/clang" -target x86_64-apple-macos11 -fno-objc-arc -fno-stack-protector \
  -Wall -Wextra -Werror -c scripts/apple/metal-diagnostic-key.m -o "$output/metal-key.o"
"$llvm_bin/ld64.lld" -dylib -arch x86_64 -platform_version macos 11.0 11.0 \
  -install_name "$install_name" -compatibility_version 1.0 -current_version 1.0 \
  -syslibroot "$sysroot" -F "$sysroot/System/Library/Frameworks" \
  -reexport_library "$backend" -framework Foundation -framework CoreFoundation -lSystem \
  -o "$output/Metal.extended" "$output/metal-key.o"
# Root installed runtime only; never copy this x86_64 experiment into releases.
install -m 755 "$output/Metal.extended" "$metal"
sha256sum "$metal" "$backend" > "$output/metal-experiment.sha256"
"$llvm_bin/llvm-objdump" --macho --dylibs-used "$metal" > "$output/metal-experiment-dependencies.txt"
"$llvm_bin/clang" -target x86_64-apple-macos11 -ffreestanding -fno-stack-protector \
  -Wall -Wextra -Werror -c scripts/apple/metal-key-probe.c -o "$output/metal-key-probe.o"
"$llvm_bin/ld64.lld" -arch x86_64 -platform_version macos 11.0 11.0 \
  -syslibroot "$sysroot" -o "$output/metal-key-probe" "$output/metal-key-probe.o" "$sysroot/usr/lib/libSystem.B.dylib"
