#!/usr/bin/env bash
set -euo pipefail
cargo build --locked --release -p foss-rdp-ffi
(cd flutter; flutter create --platforms=linux .)
python3 scripts/apply-app-icons.py linux
(cd flutter; flutter build linux --release "$(python3 ../scripts/flutter-build-version.py)")
architecture=$(uname -m)
case "$architecture" in x86_64) architecture=x64 ;; aarch64) architecture=arm64 ;; esac
bundle="flutter/build/linux/$architecture/release/bundle"
cp target/release/libfoss_rdp_ffi.so "$bundle/lib/"
executable=$(find "$bundle" -maxdepth 1 -type f -executable -print -quit)
test -n "$executable"
dart run flutter/tool/smoke_native_library.dart "$executable"
printf 'Linux Flutter bundle: %s\n' "$bundle"
