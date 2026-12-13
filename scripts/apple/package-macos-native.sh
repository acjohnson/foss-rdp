#!/usr/bin/env bash
set -euo pipefail
output="$(cd "${1:?output directory}" && pwd)"
mkdir -p "$output/package"
cp target/aarch64-apple-darwin/release/foss-rdp-{client,server} "$output/package/"
cp README.md LICENSE "$output/package/"
cat > "$output/package/BUILD-VALIDATION.md" <<EOF
# Native macOS ARM64 server/CLI build
Source: $(git rev-parse HEAD)
SDK: phracker/MacOSX-SDKs at $(cat "$output/sdk-revision.txt"), MacOSX11.3.sdk.
Apple-licensed SDK mirror dependency is build-only, not shipped; applicable SDK terms apply.
Actual ARM64 Mach-O executables, macOS 13+, including the native minifb CLI windowing stack.
Linker ad-hoc signatures/static code-page and dependency audits, not Developer ID/notarization.
The macOS server has a CoreGraphics display capture implementation requiring pre-granted
Screen Recording permission. CGEvent input requires pre-granted Accessibility;
ScreenCaptureKit capture is explicitly selectable and macOS 13+ system-output audio
is negotiated separately (no microphone). These implementations are NOT qualified
for granted native OS injection or positive ScreenCaptureKit/audio streaming by the
pinned Linux compatibility runtime. CoreGraphics desktop streaming/source-loss,
native event-object/denial controls and protocol lifecycle contracts are tested;
live Apple resize/TCC revocation and per-session compatibility-source teardown are
not claimed. This is not full macOS host parity or native macOS client playback.
Supplementary x86_64 macOS binaries/tests execute under Linux-hosted Darling as recorded
in CI, not as evidence that ARM64 code or Apple's actual runtime executed.
Publication requires real Darwin CLI/shared-session suites, network pings/H264 decode,
independent AppKit/Metal presentation controls, actual viewer pixels after server
restart, native Escape exit and retained capture/input reconnect acceptance.
The disposable runtime uses the documented real Metal diagnostic-key/MPS compute
extensions from scripts/apple; these x86_64 compatibility additions are not shipped.
See docs/apple-builds.md for current automated coverage and remaining execution gaps.
Actual Apple hardware testing is deferred; not a prerequisite for this build publication.
EOF
python3 scripts/apple/audit-macos-native.py "$output/package" "$output/binary-audit.json"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
archive="$output/foss-rdp-$version-macos-arm64.tar.gz"
tar czf "$archive" -C "$output/package" .
mkdir "$output/roundtrip"
tar xzf "$archive" -C "$output/roundtrip"
python3 scripts/apple/audit-macos-native.py "$output/roundtrip" "$output/archive-audit.json"
sha256sum "$archive" > "$output/archive.sha256"
