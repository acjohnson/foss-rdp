#!/usr/bin/env bash
# Deliberately test whether Darling alone supplies enough sysroot for the real
# project, with no Apple SDK. Failure is evidence, not a reason to use ELF/stubs.
set -euo pipefail
output="${1:?usage: cross-build-ffi.sh OUTPUT_DIRECTORY}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
system_library="$(find /usr/libexec/darling /usr/local/libexec/darling -name libSystem.B.dylib -print -quit 2>/dev/null || true)"
test -n "$system_library"
sysroot="${system_library%/usr/lib/libSystem.B.dylib}"
# Zig distributes open-source Darwin C headers; no proprietary SDK archive.
headers="$("${ZIG_PYTHON:?set ZIG_PYTHON to the pinned ziglang venv Python}" -c 'import pathlib,ziglang; print(pathlib.Path(ziglang.__file__).parent / "lib/libc/include/any-macos-any")')"
test -f "$headers/stdlib.h"
# Keep the real target triple throughout C/C++ and final Rust linking.
cat > "$output/darwin-cc" <<EOF
#!/bin/sh
exec clang-18 --target=x86_64-apple-macos10.15 -isysroot "$sysroot" -isystem "$headers" "\$@"
EOF
cat > "$output/darwin-cxx" <<EOF
#!/bin/sh
exec clang++-18 --target=x86_64-apple-macos10.15 -isysroot "$sysroot" -isystem "$headers" -stdlib=libc++ -isystem /usr/lib/llvm-18/include/c++/v1 "\$@"
EOF
cat > "$output/darwin-link" <<EOF
#!/bin/sh
"$output/darwin-cc" -fuse-ld=/usr/lib/llvm-18/bin/ld64.lld -Wl,-platform_version,macos,10.15,10.15 "\$@" > "$output/linker.log" 2>&1
result=\$?
cat "$output/linker.log"
exit \$result
EOF
chmod +x "$output/darwin-cc" "$output/darwin-cxx" "$output/darwin-link"
export CC_x86_64_apple_darwin="$output/darwin-cc"
export CXX_x86_64_apple_darwin="$output/darwin-cxx"
export AR_x86_64_apple_darwin=/usr/lib/llvm-18/bin/llvm-ar
export CARGO_TARGET_X86_64_APPLE_DARWIN_LINKER="$output/darwin-link"
export SDKROOT="$sysroot"
export CARGO_TERM_COLOR=never
export MACOSX_DEPLOYMENT_TARGET=10.15
# The CLI-only Darling sysroot has no AppKit. Probe the real shared ABI
# without the optional desktop clipboard backend; release builds keep it.
timeout --kill-after=15 600 cargo build --locked --release -p foss-rdp-ffi \
  --no-default-features --target x86_64-apple-darwin
library="$(pwd)/target/x86_64-apple-darwin/release/libfoss_rdp_ffi.dylib"
file "$library" | tee "$output/dylib-file.txt"
grep -q 'Mach-O 64-bit x86_64 dynamically linked shared library' "$output/dylib-file.txt"
bash scripts/apple/probe-darling.sh "$output" "$library"

# Compile the stream harness against the public header using the same Darwin C
# target. It dynamically loads the real project dylib, rather than linking ELF.
"$output/darwin-cc" -Wall -Wextra -Werror -I crates/ffi/include -c scripts/apple/stream-probe.c -o "$output/stream-probe.o"
"$output/darwin-link" "$output/stream-probe.o" -o "$output/stream-probe"
