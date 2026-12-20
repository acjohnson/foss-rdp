#!/usr/bin/env bash
# libfoss_rdp_ffi.so compiles the bundled OpenH264 C++ sources through cc,
# which links the NDK's shared C++ runtime; that runtime is not a system
# library on any supported Android, so it must ship inside the APK next to
# the bridge or dlopen fails on the device. cargo-ndk publishes only the
# crates we build, so copy libc++_shared.so from the same NDK that linked
# the bridge (ABI map: cargo-ndk -> NDK unified sysroot triple).
set -euo pipefail
: "${ANDROID_NDK_HOME:?ANDROID_NDK_HOME must point at the Android NDK}"

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
jni_root="$root/flutter/android/app/src/main/jniLibs"

pair_count=0
for pair in arm64-v8a:aarch64-linux-android x86_64:x86_64-linux-android; do
  abi="${pair%%:*}"
  triple="${pair#*:}"
  source="$(ls "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/sysroot/usr/lib/"$triple"/libc++_shared.so 2>/dev/null | head -n1 || true)"
  if [ -z "$source" ] || [ ! -f "$source" ]; then
    echo "ANDROID_CXX_RUNTIME: FAIL: no libc++_shared.so for $triple under $ANDROID_NDK_HOME/toolchains/*/sysroot" >&2
    exit 1
  fi
  mkdir -p "$jni_root/$abi"
  cp -f -- "$source" "$jni_root/$abi/libc++_shared.so"
  echo "ANDROID_CXX_RUNTIME: packaged lib/$abi/libc++_shared.so <- $source"
  pair_count=$((pair_count + 1))
done

for abi in arm64-v8a x86_64; do
  test -s "$jni_root/$abi/libfoss_rdp_ffi.so" || {
    echo "ANDROID_CXX_RUNTIME: FAIL: cargo ndk did not produce lib/$abi/libfoss_rdp_ffi.so" >&2
    exit 1
  }
done
echo "ANDROID_CXX_RUNTIME: packaged $pair_count copies beside libfoss_rdp_ffi.so"
