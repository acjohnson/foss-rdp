#!/usr/bin/env bash
# Genuine native CLI (including minifb) and server; Linux-hosted macOS cross-link.
set -euo pipefail
output="${1:?output directory}"
mkdir -p "$output/sdk"
output="$(cd "$output" && pwd)"
revision=041600eda65c6a668f66cb7d56b7d1da3e8bcc93
# Apple-licensed build-only SDK from a pinned third-party mirror, not shipped.
git -C "$output/sdk" init -q
git -C "$output/sdk" remote add origin https://github.com/phracker/MacOSX-SDKs.git
git -C "$output/sdk" sparse-checkout init --cone
git -C "$output/sdk" sparse-checkout set MacOSX11.3.sdk
git -C "$output/sdk" fetch --depth=1 --filter=blob:none origin "$revision"
git -C "$output/sdk" checkout --detach FETCH_HEAD
test "$(git -C "$output/sdk" rev-parse HEAD)" = "$revision"
printf '%s\n' "$revision" > "$output/sdk-revision.txt"
export SDKROOT="$output/sdk/MacOSX11.3.sdk"
for architecture in aarch64 x86_64; do
  target="$architecture-apple-darwin"
  triple=arm64-apple-macos13.0
  minimum=13.0
  if [ "$architecture" = x86_64 ]; then triple=x86_64-apple-macos10.15; minimum=10.15; fi
  export MACOSX_DEPLOYMENT_TARGET="$minimum"
  for language in cc cxx; do
    compiler=clang-18
    test "$language" != cxx || compiler=clang++-18
    cat > "$output/$architecture-$language" <<EOF
#!/bin/sh
exec $compiler --target=$triple -isysroot "$SDKROOT" "\$@"
EOF
    chmod +x "$output/$architecture-$language"
  done
  cat > "$output/$architecture-link" <<EOF
#!/bin/sh
log="$output/$architecture-link-\$\$.log"
"$output/$architecture-cc" -fuse-ld=/usr/lib/llvm-18/bin/ld64.lld -Wl,-platform_version,macos,$minimum,11.3 "\$@" > "\$log" 2>&1
result=\$?
cat "\$log"
exit "\$result"
EOF
  chmod +x "$output/$architecture-link"
  key="${target//-/_}"
  export "CC_$key=$output/$architecture-cc" "CXX_$key=$output/$architecture-cxx" "AR_$key=/usr/lib/llvm-18/bin/llvm-ar"
  upper="${key^^}"
  export "CARGO_TARGET_${upper}_LINKER=$output/$architecture-link"
  cargo build --locked --release -p foss-rdp-client -p foss-rdp-server --target "$target"
  if [ "$architecture" = x86_64 ]; then
    cargo test --locked --release -p foss-rdp-client -p foss-rdp-core -p foss-rdp-server --features foss-rdp-core/macos-server --lib --bins --target "$target" --no-run --message-format=json > "$output/darwin-tests.jsonl"
  fi
done

# Store workspace-relative paths: the runtime container mounts this checkout at
# /workspace rather than the hosted runner's /home/runner/work/... path.
python3 - "$output" <<'PYTESTS'
import json, pathlib, sys
out=pathlib.Path(sys.argv[1])
root=pathlib.Path.cwd()
executables=set()
for line in (out/'darwin-tests.jsonl').read_text().splitlines():
    row=json.loads(line)
    if row.get('reason')=='compiler-artifact' and row.get('profile',{}).get('test') and row.get('executable'):
        path=pathlib.Path(row['executable']).resolve().relative_to(root)
        assert path.parts[:2] == ('target','x86_64-apple-darwin')
        executables.add(str(path))
assert len(executables)>=2
(out/'darwin-test-executables.json').write_text(json.dumps(sorted(executables)))
PYTESTS

# Independent native-window versus layer-compositor diagnostic, not a release asset.
"$output/x86_64-link" scripts/apple/appkit-presentation-probe.m \
  -framework Cocoa -framework QuartzCore -framework CoreGraphics -framework Metal -framework MetalKit \
  -o "$output/appkit-presentation-probe"
