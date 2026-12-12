#!/usr/bin/env bash
# Actual device-targeted Rust/OpenH264 static archive for final executable link.
set -euo pipefail
output="$(cd "${1:?output directory}" && pwd)"
export SDKROOT="$output/sdk/iPhoneOS16.5.sdk"
export IPHONEOS_DEPLOYMENT_TARGET=17.0
for language in cc cxx; do
  compiler=clang-18
  test "$language" != cxx || compiler=clang++-18
  cat > "$output/$language" <<EOF
#!/bin/sh
exec $compiler --target=arm64-apple-ios17.0 -isysroot "$SDKROOT" "\$@"
EOF
  chmod +x "$output/$language"
done
export CC_aarch64_apple_ios="$output/cc" CXX_aarch64_apple_ios="$output/cxx"
export AR_aarch64_apple_ios=/usr/lib/llvm-18/bin/llvm-ar
cargo rustc --locked --release --lib -p foss-rdp-ffi --target aarch64-apple-ios --crate-type staticlib
cp target/aarch64-apple-ios/release/libfoss_rdp_ffi.a "$output/"
python3 scripts/apple/audit-staticlib.py "$output/libfoss_rdp_ffi.a" --platform 2 > "$output/rust-object-audit.json"
