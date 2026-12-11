#!/usr/bin/env bash
# ARM64 object-only feasibility. No linker success or device-runtime claim.
set -euo pipefail
target="${1:?target required}"
output="${2:?output required}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
case "$target" in
  aarch64-apple-darwin) clang_target=arm64-apple-macos13.0; platform=1; export MACOSX_DEPLOYMENT_TARGET=13.0 ;;
  aarch64-apple-ios) clang_target=arm64-apple-ios17.0; platform=2; export IPHONEOS_DEPLOYMENT_TARGET=17.0 ;;
  *) echo 'unsupported target' >&2; exit 2 ;;
esac
headers="$("${ZIG_PYTHON:?pinned ziglang Python required}" -c 'import pathlib,ziglang; print(pathlib.Path(ziglang.__file__).parent / "lib/libc/include/any-macos-any")')"
mkdir -p "$output/empty-sysroot"
export SDKROOT="$output/empty-sysroot"
cat > "$output/cc" <<EOF
#!/bin/sh
exec clang-18 --target=$clang_target -isysroot "$SDKROOT" -isystem "$headers" "\$@"
EOF
cat > "$output/cxx" <<EOF
#!/bin/sh
exec clang++-18 --target=$clang_target -isysroot "$SDKROOT" -isystem "$headers" -stdlib=libc++ -isystem /usr/lib/llvm-18/include/c++/v1 "\$@"
EOF
chmod +x "$output/cc" "$output/cxx"
# cc-rs accepts target-suffixed variables with underscores.
key="${target//-/_}"
export "CC_$key=$output/cc" "CXX_$key=$output/cxx" "AR_$key=/usr/lib/llvm-18/bin/llvm-ar"
export CARGO_TERM_COLOR=never
# Override the manifest crate types for this isolated invocation: an executable
# link is explicitly NOT attempted. Do not package these as app releases.
timeout --kill-after=15 600 cargo rustc --locked --release --lib -p foss-rdp-ffi \
  --target "$target" --crate-type staticlib
python3 scripts/apple/audit-staticlib.py "target/$target/release/libfoss_rdp_ffi.a" --platform "$platform" | tee "$output/object-audit.json"
